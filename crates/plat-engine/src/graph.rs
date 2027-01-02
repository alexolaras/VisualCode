use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use plat_langs::is_continued_by;
use plat_lsp::{Joined, RelPath};
use plat_model::{
    CallFlavor, DescKind, Descriptor, LangId, Name, Node, NodeId, NodeKind, SymbolKey, TypeFlavor,
};
use plat_syntax::{Decl, SourceFile};

use crate::Folder;
use crate::packages::{Package, package_of, packages};

/// The workspace, and files that belong to no package, have no language. Their keys must name one
/// all the same, and always the same one.
const NO_LANGUAGE: LangId = LangId::TypeScript;

/// All blocks of a folder, nested the way the map shows them.
///
/// Packages contain folders and files, and files contain declarations. In C#, packages contain
/// namespaces, and those contain types. Which file a type is in makes no difference there.
#[derive(Debug)]
pub struct Graph {
    /// Containers come before their contents. The workspace is the first.
    nodes: Vec<Node>,
    children: Vec<Vec<NodeId>>,
    files: HashMap<RelPath, FileNodes>,
}

#[derive(Debug)]
struct FileNodes {
    /// `None` for C#.
    file: Option<NodeId>,
    /// The block of each declaration in the facts of the file. Some share one, and C# namespaces
    /// have none here: nothing refers to them.
    decls: Vec<Option<NodeId>>,
}

/// The code of one package.
#[derive(Default)]
struct Contents<'a> {
    /// By folder.
    files: Tree<&'a RelPath>,
    /// C# types by namespace.
    types: Tree<Type<'a>>,
}

/// A C# type that is not inside another one, or a part of such a type.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Type<'a> {
    name: Name,
    file: &'a RelPath,
    decl: u32,
}

/// Names within names: folders or namespaces.
struct Tree<T> {
    inner: BTreeMap<Name, Tree<T>>,
    items: Vec<T>,
}

/// Blocks of one container that get another block around them.
#[derive(Debug)]
pub(crate) struct Group {
    pub key: SymbolKey,
    pub name: Name,
    pub members: Vec<NodeId>,
}

/// What came last under each key, as a declaration, its block, and the number in its key.
type Latest<'a> = HashMap<SymbolKey, (&'a Decl, NodeId, u16)>;

impl Graph {
    pub fn new(folder: &Folder) -> Graph {
        let packages = packages(folder);
        let mut contents: Vec<Contents> = packages.iter().map(|_| Contents::default()).collect();
        // The order of a hash map is a new one each time. The map must not be.
        let sources = folder.sources.iter().map(|(file, source)| (file, &**source));
        let sources: BTreeMap<&RelPath, &SourceFile> = sources.collect();
        for (&file, source) in &sources {
            let lang = source.grammar.lang();
            let package = package_of(&packages, file, lang);
            if lang == LangId::CSharp {
                contents[package].add_types(file, source);
            } else {
                let path = &file.as_str()[packages[package].folder.len()..];
                let folders = path.rsplit_once('/').map(|(folders, _)| folders.split('/'));
                let folders = folders.into_iter().flatten().map(Name::from);
                contents[package].files.at(folders).items.push(file);
            }
        }

        let name: Name = folder.workspace.root().file_name().unwrap_or("workspace").into();
        let mut graph = Graph { nodes: Vec::new(), children: Vec::new(), files: HashMap::new() };
        // No package has an empty name.
        graph.add(None, NodeKind::Workspace, name, key(NO_LANGUAGE, Name::default()));
        let mut latest = Latest::new();
        for (package, mut contents) in packages.iter().zip(contents) {
            if !(contents.files.is_empty() && contents.types.is_empty()) {
                contents.types.sort();
                graph.add_package(package, contents, folder, &mut latest);
            }
        }
        for (file, source) in sources {
            if source.grammar.lang() == LangId::CSharp {
                graph.add_members(file, source, &mut latest);
            }
        }
        graph
    }

    /// The same blocks with groups in some of the containers, and the new ids of all blocks that
    /// there were. The groups of a container come right after it.
    pub(crate) fn grouped(self, groups: &BTreeMap<NodeId, Vec<Group>>) -> (Graph, Vec<NodeId>) {
        let mut moved = Vec::with_capacity(self.nodes.len());
        let mut group_of: HashMap<NodeId, NodeId> = HashMap::new();
        let mut next = 0;
        for id in self.ids() {
            moved.push(NodeId(next));
            next += 1;
            for group in groups.get(&id).into_iter().flatten() {
                group_of.extend(group.members.iter().map(|&member| (member, NodeId(next))));
                next += 1;
            }
        }

        let mut graph = Graph { nodes: Vec::new(), children: Vec::new(), files: HashMap::new() };
        let lines: Vec<u32> = self.nodes.iter().map(|node| node.lines).collect();
        for (old, Node { key, parent, kind, name, signature, .. }) in self.ids().zip(self.nodes) {
            let around = parent.map(|parent| moved[parent.index()]);
            let id = graph.add(group_of.get(&old).copied().or(around), kind, name, key);
            graph.nodes[id.index()].lines = lines[old.index()];
            graph.nodes[id.index()].signature = signature;
            for Group { key, name, members } in groups.get(&old).into_iter().flatten() {
                let group = graph.add(Some(id), NodeKind::Group, name.clone(), key.clone());
                let lines = members.iter().map(|member| lines[member.index()]);
                graph.nodes[group.index()].lines = lines.sum();
            }
        }
        let renew = |id: Option<NodeId>| id.map(|id| moved[id.index()]);
        for (file, FileNodes { file: id, decls }) in self.files {
            let decls = decls.into_iter().map(renew).collect();
            graph.files.insert(file, FileNodes { file: renew(id), decls });
        }
        (graph, moved)
    }

    /// Blocks that are nothing but nested, given the container of each one after the first.
    #[cfg(test)]
    pub(crate) fn with_parents(parents: impl Iterator<Item = usize>) -> Graph {
        let mut graph = Graph { nodes: Vec::new(), children: Vec::new(), files: HashMap::new() };
        for parent in std::iter::once(None).chain(parents.map(Some)) {
            let dup = graph.nodes.len() as u16;
            let key = SymbolKey { dup, ..key(NO_LANGUAGE, Name::default()) };
            let parent = parent.map(|parent| NodeId(parent as u32));
            graph.add(parent, NodeKind::Folder, Name::default(), key);
        }
        graph
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    /// The block around another one in the code. Groups are only on the map.
    pub fn container(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.node(id).parent?;
        match self.node(parent).kind {
            NodeKind::Group => self.node(parent).parent,
            _ => Some(parent),
        }
    }

    /// What people call a block of this kind, such as `method`.
    pub fn kind(&self, id: NodeId) -> &'static str {
        let Node { key, kind, .. } = self.node(id);
        let around = self.container(id).map(|id| self.node(id).kind);
        match (kind, key.lang) {
            (NodeKind::Workspace, _) => "workspace",
            (NodeKind::Package, LangId::CSharp) => "project",
            (NodeKind::Package, _) => "package",
            (NodeKind::Folder, _) => "folder",
            (NodeKind::Module, LangId::CSharp) => "namespace",
            (NodeKind::Module, _) if around == Some(NodeKind::Module) => "namespace",
            (NodeKind::Module, _) => "file",
            (NodeKind::Type(flavor), _) => match flavor {
                TypeFlavor::Struct => "struct",
                TypeFlavor::Enum => "enum",
                TypeFlavor::Union => "union",
                TypeFlavor::Trait => "trait",
                TypeFlavor::Class => "class",
                TypeFlavor::Interface => "interface",
                TypeFlavor::Alias => "type",
            },
            (NodeKind::Callable(CallFlavor::Function), _) => "function",
            (NodeKind::Callable(CallFlavor::Method), _) => "method",
            (NodeKind::Field, _) if around == Some(NodeKind::Type(TypeFlavor::Enum)) => "member",
            (NodeKind::Field, LangId::TypeScript) => "property",
            // It can also be a property or an event.
            (NodeKind::Field, LangId::CSharp) => "member",
            (NodeKind::Field, _) => "field",
            (NodeKind::Value, _) => "variable",
            (NodeKind::Macro, _) => "macro",
            (NodeKind::External, _) => "library",
            (NodeKind::Group, _) => "group",
        }
    }

    /// The contents of a block, in the order in which a list would show them.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.children[id.index()]
    }

    /// For each block, whether it is this one or somewhere inside it.
    pub(crate) fn is_inside(&self, id: NodeId) -> Vec<bool> {
        let mut is_inside: Vec<bool> = Vec::with_capacity(self.nodes.len());
        // Containers come before their contents.
        for (each, node) in self.ids().zip(&self.nodes) {
            is_inside.push(each == id || node.parent.is_some_and(|it| is_inside[it.index()]));
        }
        is_inside
    }

    pub fn ids(&self) -> impl Iterator<Item = NodeId> + use<> {
        (0..self.nodes.len() as u32).map(NodeId)
    }

    /// The block of a declaration, or of the file if there is none.
    pub fn block(&self, file: &RelPath, decl: Option<u32>) -> Option<NodeId> {
        let nodes = self.files.get(file)?;
        decl.map_or(nodes.file, |decl| nodes.decls[decl as usize])
    }

    /// Where the code of each block is: in which file, and as which declaration there, or `None` for
    /// all of the file. Some blocks have several such places. The files come in any order, but the
    /// declarations of each in that of the code.
    pub(crate) fn origins(&self) -> impl Iterator<Item = (NodeId, &RelPath, Option<u32>)> {
        self.files.iter().flat_map(|(file, FileNodes { file: whole, decls })| {
            let decls =
                (0..).zip(decls).filter_map(move |(decl, &id)| Some((id?, file, Some(decl))));
            whole.map(|id| (id, file, None)).into_iter().chain(decls)
        })
    }

    /// The block a reference leads to. `None` if it is not on the map.
    pub fn target(&self, target: &Joined) -> Option<NodeId> {
        match target {
            Joined::Decl(file, decl) => self.block(file, Some(*decl)),
            Joined::File(file) | Joined::Alias(file, _) => self.block(file, None),
            Joined::Outside(_) => None,
        }
    }

    fn add(
        &mut self,
        parent: Option<NodeId>,
        kind: NodeKind,
        name: Name,
        key: SymbolKey,
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        if let Some(parent) = parent {
            self.children[parent.index()].push(id);
        }
        self.nodes.push(Node { key, parent, kind, name, signature: Name::default(), lines: 0 });
        self.children.push(Vec::new());
        id
    }

    /// Counts lines of code for a block and everything around it.
    fn add_lines(&mut self, id: NodeId, lines: u32) {
        let mut around = Some(id);
        while let Some(id) = around {
            let node = &mut self.nodes[id.index()];
            node.lines += lines;
            around = node.parent;
        }
    }

    fn add_package<'a>(
        &mut self,
        package: &Package,
        Contents { mut types, files }: Contents,
        folder: &'a Folder,
        latest: &mut Latest<'a>,
    ) {
        let name = &package.name;
        let id = self.add(
            Some(NodeId::WORKSPACE),
            NodeKind::Package,
            package.title.clone(),
            key(package.lang.unwrap_or(NO_LANGUAGE), name.clone()),
        );
        // Most packages have all their code in `src`, or in a namespace that is called like the
        // package. A block for that would only be in the way.
        let mut around = key(LangId::CSharp, name.clone());
        let home = types.home(package.namespace.as_deref().unwrap_or_default());
        if let Some(types) = types.take(&home) {
            self.add_types(id, &SymbolKey { path: home, ..around.clone() }, &types, folder, latest);
        }
        self.add_types(id, &around, &types, folder, latest);
        around.lang = LangId::TypeScript;
        let files = files.descend(&mut around.path);
        self.add_files(id, &around, files, folder, latest);
    }

    /// Adds the folders and files of a folder.
    fn add_files<'a>(
        &mut self,
        parent: NodeId,
        around: &SymbolKey,
        tree: &Tree<&RelPath>,
        folder: &'a Folder,
        latest: &mut Latest<'a>,
    ) {
        for (name, tree) in &tree.inner {
            let mut key = inside(around, name);
            let tree = tree.descend(&mut key.path);
            let name = names(&key.path[around.path.len()..], "/");
            let id = self.add(Some(parent), NodeKind::Folder, name, key.clone());
            self.add_files(id, &key, tree, folder, latest);
        }
        for &file in &tree.items {
            let name = file.as_str().rsplit('/').next().unwrap_or_default().into();
            let source = &folder.sources[file];
            let key = inside(around, &name);
            let id = self.add(Some(parent), NodeKind::Module, name, key.clone());
            // A line break at the end of a file does not start another line.
            let lines = source.lines.line_count() - u32::from(source.text.ends_with('\n'));
            self.add_lines(id, lines);

            let mut decls: Vec<Option<NodeId>> = Vec::with_capacity(source.facts.decls.len());
            for index in 0..source.facts.decls.len() as u32 {
                let around = source.facts.decls[index as usize].parent;
                let parent = around.and_then(|around| decls[around as usize]).unwrap_or(id);
                decls.push(Some(self.add_decl(parent, &key, source, index, latest)));
            }
            self.files.insert(file.clone(), FileNodes { file: Some(id), decls });
        }
    }

    /// Adds the namespaces and types of a C# namespace. The members of those types follow once
    /// all types are there, because a type can have members in several files.
    fn add_types<'a>(
        &mut self,
        parent: NodeId,
        around: &SymbolKey,
        tree: &Tree<Type>,
        folder: &'a Folder,
        latest: &mut Latest<'a>,
    ) {
        for (name, tree) in &tree.inner {
            let mut key = inside(around, name);
            let tree = tree.descend(&mut key.path);
            let name = names(&key.path[around.path.len()..], ".");
            let id = self.add(Some(parent), NodeKind::Module, name, key.clone());
            self.add_types(id, &key, tree, folder, latest);
        }
        let package = key(around.lang, around.package.clone());
        for Type { file, decl, .. } in &tree.items {
            let source = &folder.sources[*file];
            let id = self.add_decl(parent, &package, source, *decl, latest);
            self.add_lines(parent, lines(source, &source.facts.decls[*decl as usize]));
            let empty = || FileNodes { file: None, decls: vec![None; source.facts.decls.len()] };
            let nodes = self.files.entry((*file).clone()).or_insert_with(empty);
            nodes.decls[*decl as usize] = Some(id);
        }
    }

    /// Adds what is inside the types of a C# file.
    fn add_members<'a>(&mut self, file: &RelPath, source: &'a SourceFile, latest: &mut Latest<'a>) {
        // Without any types, there are no members either.
        let Some(mut nodes) = self.files.remove(file) else { return };
        for (index, decl) in source.facts.decls.iter().enumerate() {
            let Some(parent) = decl.parent.and_then(|parent| nodes.decls[parent as usize]) else {
                continue;
            };
            let mut package = self.node(parent).key.clone();
            package.path.clear();
            package.dup = 0;
            let id = self.add_decl(parent, &package, source, index as u32, latest);
            nodes.decls[index] = Some(id);
        }
        self.files.insert(file.clone(), nodes);
    }

    /// Adds a block for a declaration, unless it is the rest of one that has a block already.
    ///
    /// `around` is the key of whatever the paths in the file start from.
    fn add_decl<'a>(
        &mut self,
        parent: NodeId,
        around: &SymbolKey,
        source: &'a SourceFile,
        index: u32,
        latest: &mut Latest<'a>,
    ) -> NodeId {
        let decl = &source.facts.decls[index as usize];
        let mut key = around.clone();
        key.path.extend(source.facts.local_path(index));
        let name = match key.path.last() {
            // It tells `Result<>` from `Result`.
            Some(last) if decl.arity > 0 => last.name.clone(),
            _ => decl.name.clone(),
        };
        let next = NodeId(self.nodes.len() as u32);
        let (id, dup) = match latest.entry(key.clone()) {
            Entry::Vacant(entry) => (entry.insert((decl, next, 0)).1, 0),
            Entry::Occupied(mut entry) => {
                let (earlier, id, dup) = entry.get_mut();
                if !is_continued_by(key.lang, earlier, decl) {
                    (*id, *dup) = (next, *dup + 1);
                }
                *earlier = decl;
                (*id, *dup)
            }
        };
        if id == next {
            self.add(Some(parent), decl.kind, name, SymbolKey { dup, ..key });
        }
        // Its container is in the same file, and has counted these lines already.
        let node = &mut self.nodes[id.index()];
        node.lines += lines(source, decl);
        // Of several overloads or parts, the first one that says something speaks for all.
        if node.signature.is_empty() {
            node.signature = decl.signature.clone();
        }
        id
    }
}

impl<'a> Contents<'a> {
    fn add_types(&mut self, file: &'a RelPath, source: &SourceFile) {
        let facts = &source.facts;
        // Whether a declaration is only in namespaces, or is one itself that is.
        let mut is_outer: Vec<bool> = Vec::with_capacity(facts.decls.len());
        for (index, decl) in facts.decls.iter().enumerate() {
            let is_namespace = |decl: &Decl| decl.kind == NodeKind::Module;
            is_outer.push(decl.parent.is_none_or(|parent| {
                is_outer[parent as usize] && is_namespace(&facts.decls[parent as usize])
            }));
            if is_outer[index] && !is_namespace(decl) {
                let mut path = facts.local_path(index as u32);
                let name = path.pop().map(|last| last.name).unwrap_or_default();
                let namespace = self.types.at(path.into_iter().map(|part| part.name));
                namespace.items.push(Type { name, file, decl: index as u32 });
            }
        }
    }
}

impl Tree<Type<'_>> {
    /// The namespace that stands for the whole package: the one it should have, or else the only
    /// one there is. Empty if there is no such namespace.
    ///
    /// Types outside of it do not matter. Many projects have a `Program` without a namespace, or
    /// a type in `Microsoft.Extensions.DependencyInjection`.
    fn home(&self, expected: &str) -> Vec<Descriptor> {
        let mut path = Vec::new();
        let mut tree = expected.split('.').try_fold(self, |tree, name| tree.inner.get(name));
        if tree.is_some() {
            path.extend(expected.split('.').map(|name| module(name.into())));
        } else if let (1, Some((name, only))) = (self.inner.len(), self.inner.first_key_value()) {
            path.push(module(name.clone()));
            tree = Some(only);
        }
        if let Some(tree) = tree {
            tree.descend(&mut path);
        }
        path
    }
}

impl<T> Tree<T> {
    /// The place for things under these names.
    fn at(&mut self, path: impl Iterator<Item = Name>) -> &mut Tree<T> {
        path.fold(self, |tree, name| tree.inner.entry(name).or_default())
    }

    /// Takes out what is under a path.
    fn take(&mut self, path: &[Descriptor]) -> Option<Tree<T>> {
        let (first, rest) = path.split_first()?;
        if rest.is_empty() {
            return self.inner.remove(&first.name);
        }
        let inner = self.inner.get_mut(&first.name)?;
        let taken = inner.take(rest);
        if inner.is_empty() {
            self.inner.remove(&first.name);
        }
        taken
    }

    fn is_empty(&self) -> bool {
        self.inner.is_empty() && self.items.is_empty()
    }

    fn sort(&mut self)
    where
        T: Ord,
    {
        self.items.sort_unstable();
        self.inner.values_mut().for_each(Tree::sort);
    }

    /// Goes down for as long as there is only one way, and adds the names on the way to a path.
    fn descend(&self, path: &mut Vec<Descriptor>) -> &Tree<T> {
        let mut tree = self;
        while let (true, 1, Some((name, only))) =
            (tree.items.is_empty(), tree.inner.len(), tree.inner.first_key_value())
        {
            path.push(module(name.clone()));
            tree = only;
        }
        tree
    }
}

impl<T> Default for Tree<T> {
    fn default() -> Tree<T> {
        Tree { inner: BTreeMap::new(), items: Vec::new() }
    }
}

/// The key of a package.
fn key(lang: LangId, package: Name) -> SymbolKey {
    SymbolKey { lang, package, path: vec![], dup: 0 }
}

/// The key of a folder, file or namespace.
fn inside(around: &SymbolKey, name: &Name) -> SymbolKey {
    let mut key = around.clone();
    key.path.push(module(name.clone()));
    key
}

fn module(name: Name) -> Descriptor {
    Descriptor { kind: DescKind::Module, name }
}

fn names(path: &[Descriptor], separator: &str) -> Name {
    path.iter().map(|part| part.name.as_str()).collect::<Vec<_>>().join(separator).into()
}

/// How many lines a declaration takes up, together with its attributes and comments.
fn lines(source: &SourceFile, decl: &Decl) -> u32 {
    let line = |offset| source.lines.utf8(offset).line;
    line(decl.extent.end) - line(decl.extent.start) + 1
}

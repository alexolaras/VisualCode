use std::collections::{BTreeMap, HashMap};

use plat_langs::merges_with_next;
use plat_lsp::{Joined, RelPath};
use plat_model::{DescKind, Descriptor, LangId, Name, Node, NodeId, NodeKind, SymbolKey};
use plat_syntax::SourceFile;

use crate::Folder;
use crate::packages::{Package, package_of, packages};

/// All blocks of a folder, nested the way the map shows them.
///
/// Packages contain folders and files, and files contain declarations.
#[derive(Debug)]
pub struct Graph {
    /// Containers come before their contents. The workspace is the first.
    nodes: Vec<Node>,
    children: Vec<Vec<NodeId>>,
    files: HashMap<RelPath, FileNodes>,
}

#[derive(Debug)]
struct FileNodes {
    file: NodeId,
    /// The block of each declaration in the facts of the file. Some share one.
    decls: Vec<NodeId>,
}

/// The files of a package by folder.
#[derive(Default)]
struct Tree<'a> {
    folders: BTreeMap<&'a str, Tree<'a>>,
    files: BTreeMap<&'a str, &'a RelPath>,
}

impl Graph {
    pub fn new(folder: &Folder) -> Graph {
        let packages = packages(folder);
        let mut trees: Vec<Tree> = packages.iter().map(|_| Tree::default()).collect();
        for file in folder.sources.keys() {
            let package = package_of(&packages, file);
            let path = &file.as_str()[packages[package].folder.len()..];
            trees[package].insert(path, file);
        }

        let name: Name = folder.workspace.root().file_name().unwrap_or("workspace").into();
        let mut graph = Graph { nodes: Vec::new(), children: Vec::new(), files: HashMap::new() };
        graph.add(Node {
            // No package has an empty name.
            key: SymbolKey {
                lang: LangId::TypeScript,
                package: Name::default(),
                path: vec![],
                dup: 0,
            },
            parent: None,
            kind: NodeKind::Workspace,
            name,
            extent: None,
            lines: 0,
        });
        for (package, tree) in packages.iter().zip(&trees) {
            if !tree.is_empty() {
                graph.add_package(package, tree, folder);
            }
        }
        // Contents come after their containers, so going backwards adds everything up.
        for index in (1..graph.nodes.len()).rev() {
            // The lines of a declaration are among those of its file already.
            if let Node { parent: Some(parent), extent: None, lines, .. } = graph.nodes[index] {
                graph.nodes[parent.index()].lines += lines;
            }
        }
        graph
    }

    /// Blocks that are nothing but nested, given the container of each one after the first.
    #[cfg(test)]
    pub(crate) fn with_parents(parents: impl Iterator<Item = usize>) -> Graph {
        let mut graph = Graph { nodes: Vec::new(), children: Vec::new(), files: HashMap::new() };
        for parent in std::iter::once(None).chain(parents.map(Some)) {
            graph.add(Node {
                key: SymbolKey {
                    lang: LangId::TypeScript,
                    package: Name::default(),
                    path: vec![],
                    dup: graph.nodes.len() as u16,
                },
                parent: parent.map(|parent| NodeId(parent as u32)),
                kind: NodeKind::Folder,
                name: Name::default(),
                extent: None,
                lines: 0,
            });
        }
        graph
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    /// The contents of a block, in the order in which a list would show them.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.children[id.index()]
    }

    pub fn ids(&self) -> impl Iterator<Item = NodeId> + use<> {
        (0..self.nodes.len() as u32).map(NodeId)
    }

    /// The block that stands for a file.
    pub fn file(&self, file: &RelPath) -> Option<NodeId> {
        Some(self.files.get(file)?.file)
    }

    /// The block of a declaration, or of the file if there is none.
    pub fn block(&self, file: &RelPath, decl: Option<u32>) -> Option<NodeId> {
        let nodes = self.files.get(file)?;
        Some(decl.map_or(nodes.file, |decl| nodes.decls[decl as usize]))
    }

    /// The block a reference leads to. `None` if it is not on the map.
    pub fn target(&self, target: &Joined) -> Option<NodeId> {
        match target {
            Joined::Decl(file, decl) => self.block(file, Some(*decl)),
            Joined::File(file) | Joined::Alias(file, _) => self.file(file),
            Joined::Outside(_) => None,
        }
    }

    fn add(&mut self, node: Node) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        if let Some(parent) = node.parent {
            self.children[parent.index()].push(id);
        }
        self.nodes.push(node);
        self.children.push(Vec::new());
        id
    }

    fn add_package(&mut self, package: &Package, tree: &Tree, folder: &Folder) {
        let key = SymbolKey {
            lang: LangId::TypeScript,
            package: package.name.clone(),
            path: vec![],
            dup: 0,
        };
        let id = self.add(Node {
            key: key.clone(),
            parent: Some(NodeId::WORKSPACE),
            kind: NodeKind::Package,
            name: package.name.clone(),
            extent: None,
            lines: 0,
        });
        // Most packages have all their code in `src`. A block for that would only be in the way.
        let (_, path, tree) = tree.descend(key.path);
        self.add_contents(id, &SymbolKey { path, ..key }, tree, folder);
    }

    fn add_contents(&mut self, parent: NodeId, around: &SymbolKey, tree: &Tree, folder: &Folder) {
        let key_of = |name: &str| {
            let mut key = around.clone();
            key.path.push(Descriptor { kind: DescKind::Module, name: name.into() });
            key
        };
        for (name, tree) in &tree.folders {
            let (below, path, tree) = tree.descend(key_of(name).path);
            let key = SymbolKey { path, ..around.clone() };
            let id = self.add(Node {
                key: key.clone(),
                parent: Some(parent),
                kind: NodeKind::Folder,
                name: format!("{name}{below}").into(),
                extent: None,
                lines: 0,
            });
            self.add_contents(id, &key, tree, folder);
        }
        for (name, file) in &tree.files {
            self.add_file(parent, key_of(name), name, file, &folder.sources[*file]);
        }
    }

    fn add_file(
        &mut self,
        parent: NodeId,
        key: SymbolKey,
        name: &str,
        file: &RelPath,
        source: &SourceFile,
    ) {
        let module = self.add(Node {
            key: key.clone(),
            parent: Some(parent),
            kind: NodeKind::Module,
            name: name.into(),
            extent: None,
            // A line break at the end of a file does not start another line.
            lines: source.lines.line_count() - u32::from(source.text.ends_with('\n')),
        });
        let mut decls: Vec<NodeId> = Vec::with_capacity(source.facts.decls.len());
        let mut dups: HashMap<Vec<Descriptor>, u16> = HashMap::new();
        // The last declaration in each scope, if the next one may belong to it.
        let mut open: HashMap<Option<u32>, u32> = HashMap::new();
        for (index, decl) in source.facts.decls.iter().enumerate() {
            let index = index as u32;
            let lines = |span: plat_model::Span| {
                let line = |offset| source.lines.utf8(offset).line;
                line(span.end) - line(span.start) + 1
            };
            let earlier = open.remove(&decl.parent).filter(|&earlier| {
                let earlier = &source.facts.decls[earlier as usize];
                earlier.name == decl.name && earlier.kind == decl.kind
            });
            if merges_with_next(key.lang, decl) {
                open.insert(decl.parent, index);
            }
            if let Some(earlier) = earlier {
                let id = decls[earlier as usize];
                let node = &mut self.nodes[id.index()];
                node.lines += lines(decl.extent);
                node.extent = Some(decl.extent);
                decls.push(id);
                continue;
            }
            let mut path = key.path.clone();
            path.extend(source.facts.local_path(index));
            let dup = dups.entry(path.clone()).and_modify(|dup| *dup += 1).or_default();
            decls.push(self.add(Node {
                key: SymbolKey { path, dup: *dup, ..key.clone() },
                parent: Some(decl.parent.map_or(module, |parent| decls[parent as usize])),
                kind: decl.kind,
                name: decl.name.clone(),
                extent: Some(decl.extent),
                lines: lines(decl.extent),
            }));
        }
        self.files.insert(file.clone(), FileNodes { file: module, decls });
    }
}

impl<'a> Tree<'a> {
    fn insert(&mut self, path: &'a str, file: &'a RelPath) {
        match path.split_once('/') {
            Some((folder, rest)) => self.folders.entry(folder).or_default().insert(rest, file),
            None => drop(self.files.insert(path, file)),
        }
    }

    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.files.is_empty()
    }

    /// Goes down for as long as there is only one way. Returns the names on the way, with a
    /// slash before each, and the longer path.
    fn descend(&self, mut path: Vec<Descriptor>) -> (String, Vec<Descriptor>, &Tree<'a>) {
        let (mut tree, mut names) = (self, String::new());
        while let (true, Some((name, only))) =
            (tree.files.is_empty(), tree.folders.first_key_value())
            && tree.folders.len() == 1
        {
            names = format!("{names}/{name}");
            path.push(Descriptor { kind: DescKind::Module, name: (*name).into() });
            tree = only;
        }
        (names, path, tree)
    }
}

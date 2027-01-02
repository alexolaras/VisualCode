use std::collections::{BTreeSet, HashMap, HashSet};

use plat_lsp::RelPath;
use plat_model::{NodeId, NodeKind};
use plat_syntax::{Decl, NumberedPath, SourceFile};

use crate::links::means_the_same;
use crate::{Folder, Graph, Links};

/// More files than this are not worth hurrying for. They wait until all others are looked up, too.
const MOST_USERS: usize = 200;

/// Files with references that may lead somewhere else, because the code has changed.
///
/// These are only the ones that come to mind. If a function now returns something else, that can
/// reach any other file through any number of steps. So all files have to be looked up in the end.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Doubts {
    /// Those that have changed, or are new.
    pub(crate) changed: BTreeSet<RelPath>,
    /// Those that refer to something that has changed, or that has a name which is new.
    pub(crate) users: BTreeSet<RelPath>,
}

impl Doubts {
    /// `graph` and `links` are about the folder as it was before.
    pub(crate) fn new(before: &Folder, graph: &Graph, links: &Links, now: &Folder) -> Doubts {
        let mut doubts = Doubts::default();
        let mut news = News::default();
        for (file, old) in &before.sources {
            match now.sources.get(file) {
                Some(new) if means_the_same(old, new) => continue,
                Some(new) => news.add_change(graph, file, old, new),
                None => news.add_loss(graph, file, old),
            }
        }
        for (file, new) in
            now.sources.iter().filter(|(file, _)| !before.sources.contains_key(*file))
        {
            news.add_file(new);
            doubts.changed.insert(file.clone());
        }
        doubts.changed.extend(news.changed.iter().map(|&file| file.clone()));

        let targets: HashMap<&RelPath, &[(u32, NodeId)]> = links.iter().collect();
        let users = now.sources.iter().filter(|(file, source)| {
            let targets = targets.get(file).copied().unwrap_or_default();
            !doubts.changed.contains(*file) && news.concern(source, targets)
        });
        let users: BTreeSet<RelPath> = users.map(|(file, _)| file.clone()).collect();
        if users.len() <= MOST_USERS {
            doubts.users = users;
        }
        doubts
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.users.is_empty()
    }

    /// Takes out files that have been looked up.
    pub(crate) fn remove(&mut self, files: &BTreeSet<RelPath>) {
        self.changed.retain(|file| !files.contains(file));
        self.users.retain(|file| !files.contains(file));
    }

    /// Adds others, which came up later.
    pub(crate) fn extend(&mut self, other: Doubts) {
        self.changed.extend(other.changed);
        self.users.extend(other.users);
        self.users.retain(|file| !self.changed.contains(file));
    }
}

/// What references elsewhere can have to do with.
#[derive(Default)]
struct News<'a> {
    changed: Vec<&'a RelPath>,
    /// Blocks that are different now, or gone.
    touched: HashSet<NodeId>,
    /// Blocks in files that have something new.
    extended: HashSet<NodeId>,
    /// The names of everything that is new, except for members.
    names: HashSet<&'a str>,
    /// Many members have names like `id`, so they only count for those who use something in the
    /// same file.
    members: HashSet<&'a str>,
}

impl<'a> News<'a> {
    fn add_change(
        &mut self,
        graph: &Graph,
        file: &'a RelPath,
        old: &'a SourceFile,
        new: &'a SourceFile,
    ) {
        self.changed.push(file);
        let (old_decls, new_decls) = (decls(old), decls(new));
        for (path, (index, decl)) in &old_decls {
            let hashes = |decl: &Decl| (decl.hashes.signature, decl.hashes.body);
            let is_same = |(_, new): &(u32, &Decl)| hashes(new) == hashes(decl);
            if !new_decls.get(path).is_some_and(is_same) {
                self.touched.extend(graph.block(file, Some(*index)));
            }
        }
        let fresh = new_decls.iter().filter(|(path, _)| !old_decls.contains_key(*path));
        let fresh: Vec<&Decl> = fresh.map(|(_, (_, decl))| *decl).collect();
        if !fresh.is_empty() {
            self.extended.extend(blocks(graph, file, old));
        }
        fresh.into_iter().for_each(|decl| self.add_name(new, decl));
    }

    fn add_loss(&mut self, graph: &Graph, file: &RelPath, old: &SourceFile) {
        self.touched.extend(blocks(graph, file, old));
    }

    fn add_file(&mut self, new: &'a SourceFile) {
        new.facts.decls.iter().for_each(|decl| self.add_name(new, decl));
    }

    fn add_name(&mut self, source: &SourceFile, decl: &'a Decl) {
        let around = decl.parent.map(|parent| source.facts.decls[parent as usize].kind);
        let is_member = matches!(around, Some(NodeKind::Type(_)));
        if is_member { &mut self.members } else { &mut self.names }.insert(decl.name.as_str());
    }

    /// Whether any of this matters to a file whose references lead to these blocks.
    fn concern(&self, source: &SourceFile, targets: &[(u32, NodeId)]) -> bool {
        let leads_to = |blocks: &HashSet<NodeId>| {
            !blocks.is_empty() && targets.iter().any(|(_, target)| blocks.contains(target))
        };
        let has_any = |names: &HashSet<&str>| {
            let mut sites = source.facts.sites.iter();
            !names.is_empty() && sites.any(|site| names.contains(site.span.of(&source.text)))
        };
        leads_to(&self.touched)
            || has_any(&self.names)
            || leads_to(&self.extended) && has_any(&self.members)
    }
}

/// The blocks of a file and of everything in it.
fn blocks(graph: &Graph, file: &RelPath, source: &SourceFile) -> impl Iterator<Item = NodeId> {
    let all = (0..source.facts.decls.len() as u32).map(Some).chain([None]);
    all.filter_map(|decl| graph.block(file, decl))
}

/// The declarations of a file by their path in it, each with its position.
fn decls(source: &SourceFile) -> HashMap<NumberedPath, (u32, &Decl)> {
    source.facts.numbered_paths().into_iter().zip((0..).zip(&source.facts.decls)).collect()
}

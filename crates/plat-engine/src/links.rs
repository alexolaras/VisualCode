use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use plat_lsp::{Answer, RelPath};
use plat_model::{H128, Hasher128, LangId, Node, NodeId, NodeKind, RefKind, TypeFlavor};
use plat_store::{Saved, SavedFile, SavedSearch};
use plat_syntax::{Grammar, NumberedPath, SourceFile};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::imports::{Gap, Why, gaps};
use crate::{Answers, Folder, Graph};

/// Where the references in the code lead, as far as servers have said so.
#[derive(Clone, Debug, Default)]
pub struct Links {
    /// Only for files that are still what the server has seen.
    files: BTreeMap<RelPath, FileLinks>,
    /// The last search in each language that had an end.
    searches: BTreeMap<LangId, Search>,
    /// Why there was no such end the last time.
    failures: BTreeMap<LangId, String>,
}

#[derive(Clone, Debug)]
struct FileLinks {
    /// References that are known to lead somewhere, on the map or outside.
    resolved: u32,
    /// References that the server did not manage to look up.
    failed: u32,
    /// The blocks that references lead to, by the position of the site in the facts of the file.
    targets: Vec<(u32, NodeId)>,
}

#[derive(Clone, Debug)]
struct Search {
    /// See [`crate::setup::setup`]. `None` if a part of the results is of no use any more.
    setup: Option<H128>,
    problems: Vec<String>,
    gaps: Gaps,
}

/// What kept a server from finding everything, besides the problems that it has reported.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Gaps {
    pub(crate) imports: Vec<Gap>,
    /// Some links are from an earlier search, when less was missing.
    pub(crate) has_earlier: bool,
}

impl Search {
    /// Whether the links that are known from an earlier search can fill gaps in this one.
    ///
    /// Code does not change its meaning because somebody deletes the packages that it needs. But the
    /// server cannot follow it any more.
    fn lacks_more_than(&self, earlier: &Search) -> bool {
        let missing = |search: &Search| -> BTreeSet<String> {
            let gaps = search.gaps.imports.iter();
            let gaps = gaps.filter(|gap| matches!(gap.why, Why::NotInstalled { .. }));
            gaps.map(|gap| gap.module.clone()).chain(search.problems.iter().cloned()).collect()
        };
        let missing_now = missing(self);
        !missing_now.is_empty()
            && (earlier.gaps.has_earlier || !missing_now.is_subset(&missing(earlier)))
    }

    /// Ours are the only ones that are in JSON.
    fn saved_problems(&self) -> Vec<String> {
        let gaps = Some(&self.gaps).filter(|&gaps| *gaps != Gaps::default());
        let gaps = gaps.and_then(|gaps| serde_json::to_string(gaps).ok());
        self.problems.iter().cloned().chain(gaps).collect()
    }

    fn recall(setup: H128, saved: &[String]) -> Search {
        let mut search = Search { setup: Some(setup), problems: vec![], gaps: Gaps::default() };
        for problem in saved {
            match serde_json::from_str(problem) {
                Ok(gaps) => search.gaps = gaps,
                Err(_) => search.problems.push(problem.clone()),
            }
        }
        search
    }
}

impl Links {
    pub fn new(folder: &Folder, graph: &Graph, answers: &Answers) -> Links {
        Links::default().renewed(folder, graph, answers, &BTreeMap::new())
    }

    /// Puts new answers in place of all that was known about their languages. Where a server has
    /// failed, everything stays as it was.
    pub(crate) fn renewed(
        &self,
        folder: &Folder,
        graph: &Graph,
        answers: &Answers,
        setups: &BTreeMap<LangId, H128>,
    ) -> Links {
        let mut links = self.clone();
        // Languages that the links from before can say more about.
        let mut lacking: BTreeSet<LangId> = BTreeSet::new();
        for (lang, problems) in &answers.problems {
            links.files.retain(|file, _| lang_of(file) != Some(*lang));
            let setup = setups.get(lang).copied();
            let is_typescript = *lang == LangId::TypeScript;
            let imports = if is_typescript { gaps(folder, answers) } else { vec![] };
            let gaps = Gaps { imports, has_earlier: false };
            let search = Search { setup, problems: problems.clone(), gaps };
            if self.searches.get(lang).is_some_and(|earlier| search.lacks_more_than(earlier)) {
                lacking.insert(*lang);
            }
            links.searches.insert(*lang, search);
            links.failures.remove(lang);
        }
        for (lang, error) in &answers.failures {
            links.failures.insert(*lang, error.to_string());
        }
        let files: Vec<_> = answers.by_file().collect();
        let files = files.into_par_iter().map(|(file, given)| {
            let lang = lang_of(file).filter(|lang| lacking.contains(lang));
            let earlier = self.files.get(file).filter(|_| lang.is_some());
            let (links, has_earlier) = FileLinks::new(folder, graph, answers, file, given, earlier);
            (file.clone(), links, lang.filter(|_| has_earlier))
        });
        for (file, file_links, has_earlier) in files.collect::<Vec<_>>() {
            links.files.insert(file, file_links);
            if let Some(search) = has_earlier.and_then(|lang| links.searches.get_mut(&lang)) {
                search.gaps.has_earlier = true;
            }
        }
        links
    }

    /// Takes over what was saved about files that have not changed since. `nodes` has the block
    /// for each one that was saved, if it is still there.
    pub(crate) fn recall(saved: &Saved, folder: &Folder, nodes: &[Option<NodeId>]) -> Links {
        let mut links = Links::default();
        for SavedSearch { lang, setup, problems } in &saved.searches {
            links.searches.insert(*lang, Search::recall(*setup, problems));
        }
        let mut outdated = |file: &RelPath| {
            let search = lang_of(file).and_then(|lang| links.searches.get_mut(&lang));
            if let Some(search) = search {
                search.setup = None;
            }
        };
        for SavedFile { path, fingerprint: seen, resolved, failed, links: saved } in &saved.files {
            let file = RelPath::new(path.as_str());
            if folder.sources.get(&file).is_none_or(|source| fingerprint(source) != *seen) {
                // References in other files may have led here.
                outdated(&file);
                continue;
            }
            let targets = saved.iter().filter_map(|&(site, to)| Some((site, nodes[to as usize]?)));
            let targets: Vec<_> = targets.collect();
            if targets.len() < saved.len() {
                outdated(&file);
            }
            links.files.insert(file, FileLinks { resolved: *resolved, failed: *failed, targets });
        }
        links
    }

    /// Puts answers about some files in place of what was known about them.
    pub(crate) fn amended(&self, folder: &Folder, graph: &Graph, answers: &Answers) -> Links {
        let mut links = self.clone();
        for (lang, error) in &answers.failures {
            links.failures.insert(*lang, error.to_string());
        }
        for (file, given) in answers.by_file() {
            let search = lang_of(file).and_then(|lang| self.searches.get(&lang));
            // As in the last search, packages can be missing that were there before.
            let has_earlier = search.is_some_and(|search| search.gaps.has_earlier);
            let earlier = self.files.get(file).filter(|_| has_earlier);
            let (file_links, _) = FileLinks::new(folder, graph, answers, file, given, earlier);
            links.files.insert(file.clone(), file_links);
        }
        links
    }

    /// The same links after the code has changed. `nodes` has the new block for each one from
    /// before, if it is still there.
    ///
    /// Files that have changed keep the links that most likely still hold, until someone asks a
    /// server.
    pub(crate) fn followed(
        &self,
        before: &Folder,
        now: &Folder,
        nodes: &[Option<NodeId>],
    ) -> Links {
        let mut links = Links { files: BTreeMap::new(), ..self.clone() };
        let mut outdated = |file: &RelPath| {
            let search = lang_of(file).and_then(|lang| links.searches.get_mut(&lang));
            if let Some(search) = search {
                search.setup = None;
            }
        };
        for (file, known) in &self.files {
            let Some(source) = now.sources.get(file) else {
                outdated(file);
                continue;
            };
            let old = &before.sources[file];
            let target = |to: NodeId| nodes[to.index()];
            let targets: Vec<(u32, NodeId)> = if means_the_same(old, source) {
                let targets = known.targets.iter();
                targets.filter_map(|&(site, to)| Some((site, target(to)?))).collect()
            } else {
                outdated(file);
                let sites = same_sites(old, source);
                let targets = known.targets.iter();
                targets.filter_map(|&(it, to)| Some((sites[it as usize]?, target(to)?))).collect()
            };
            if targets.len() < known.targets.len() {
                outdated(file);
            }
            let mentions = source.facts.sites.iter().filter(|site| site.is_mention()).count();
            let resolved = known.resolved.min(mentions as u32);
            links.files.insert(file.clone(), FileLinks { resolved, targets, ..*known });
        }
        now.sources.keys().filter(|file| !before.sources.contains_key(*file)).for_each(outdated);
        links
    }

    /// Whether a language has been searched at least once.
    pub(crate) fn is_known(&self, lang: LangId) -> bool {
        self.searches.contains_key(&lang)
    }

    /// Whether someone has at least tried to do that.
    pub(crate) fn was_searched(&self, lang: LangId) -> bool {
        self.is_known(lang) || self.failures.contains_key(&lang)
    }

    /// Whether anything at all is known about a file.
    pub(crate) fn has_file(&self, file: &RelPath) -> bool {
        self.files.contains_key(file)
    }

    /// The blocks that the site of a file leads to.
    pub(crate) fn targets(&self, file: &RelPath, site: u32) -> &[(u32, NodeId)] {
        self.files.get(file).map_or(&[], |links| links.targets_of(site))
    }

    /// The same with the failures of other links, which are not saved.
    pub(crate) fn with_failures_of(self, other: &Links) -> Links {
        Links { failures: other.failures.clone(), ..self }
    }

    /// Whether a new search in a language could only repeat what is known.
    pub(crate) fn is_complete(&self, folder: &Folder, lang: LangId, setup: H128) -> bool {
        self.searches.get(&lang).is_some_and(|search| search.setup == Some(setup))
            && folder.sources.iter().all(|(file, source)| {
                source.grammar.lang() != lang || self.files.contains_key(file)
            })
    }

    /// Whether some references in a language could not be looked up, which may go better next time.
    pub(crate) fn has_gaps(&self, lang: LangId) -> bool {
        self.files.iter().any(|(file, links)| links.failed > 0 && lang_of(file) == Some(lang))
    }

    /// For the store.
    pub(crate) fn saved(&self, folder: &Folder) -> (Vec<SavedFile>, Vec<SavedSearch>) {
        let files = self.files.iter().filter_map(|(file, links)| {
            let targets = links.targets.iter();
            Some(SavedFile {
                path: file.as_str().to_owned(),
                fingerprint: fingerprint(folder.sources.get(file)?),
                resolved: links.resolved,
                failed: links.failed,
                links: targets.map(|&(site, to)| (site, to.0)).collect(),
            })
        });
        let searches = self.searches.iter().map(|(lang, search)| SavedSearch {
            lang: *lang,
            setup: search.setup.unwrap_or(H128::ZERO),
            problems: search.saved_problems(),
        });
        (files.collect(), searches.collect())
    }

    /// The references in each file that lead to a block: the position of the site there, and the
    /// block. In that order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&RelPath, &[(u32, NodeId)])> {
        self.files.iter().map(|(file, links)| (file, links.targets.as_slice()))
    }

    /// How many references are known to lead somewhere, and how many could not be looked up.
    pub(crate) fn counts(&self) -> (usize, usize) {
        let sum = |count: fn(&FileLinks) -> u32| {
            self.files.values().map(|links| count(links) as usize).sum()
        };
        (sum(|links| links.resolved), sum(|links| links.failed))
    }

    /// What servers said was wrong, by language.
    pub(crate) fn problems(&self) -> impl Iterator<Item = (LangId, &[String])> {
        self.searches.iter().map(|(lang, search)| (*lang, search.problems.as_slice()))
    }

    /// What imports did not lead to, by language.
    pub(crate) fn gaps(&self) -> impl Iterator<Item = (LangId, &Gaps)> {
        self.searches.iter().map(|(lang, search)| (*lang, &search.gaps))
    }

    /// Why a language could not be searched the last time, and whether an earlier search has left
    /// something.
    pub(crate) fn failures(&self) -> impl Iterator<Item = (LangId, &str, bool)> {
        let has_earlier = |lang| self.searches.contains_key(lang);
        self.failures.iter().map(move |(lang, error)| (*lang, error.as_str(), has_earlier(lang)))
    }
}

impl FileLinks {
    /// Where the answers say nothing, `earlier` may still know. Also returns whether it did.
    fn new(
        folder: &Folder,
        graph: &Graph,
        answers: &Answers,
        file: &RelPath,
        given: &[Option<Answer>],
        earlier: Option<&FileLinks>,
    ) -> (FileLinks, bool) {
        let mut targets = Vec::new();
        let mut has_earlier = false;
        let (mut resolved, mut failed) = (0, 0);
        let source = &folder.sources[file];
        for (site, facts) in source.facts.sites.iter().enumerate() {
            let joined = answers.wired_targets(file, site, &folder.sources);
            let is_import = facts.kind == RefKind::Import;
            let is_lost =
                (joined.is_empty() || is_import) && answers.is_lost(file, site, &folder.sources);
            let is_open = || {
                // A member can also implement nothing. The server does not tell the difference.
                let is_alone = facts.kind == RefKind::Override && joined.is_empty();
                is_lost || is_alone || answers.leads_to_itself(file, site, source)
            };
            let known = earlier.map(|links| links.targets_of(site as u32));
            if let Some(known @ [_, ..]) = known
                && is_open()
            {
                has_earlier = true;
                targets.extend_from_slice(known);
                resolved += u32::from(facts.is_mention());
                continue;
            }
            match &given[site] {
                Some(Answer::Failed(_)) => failed += 1,
                None | Some(Answer::Found(_)) if !is_lost => {
                    resolved += u32::from(facts.is_mention());
                }
                _ => {}
            }
            let blocks = joined.iter().filter_map(|target| graph.target(target));
            let mut blocks: Vec<NodeId> = blocks.collect();
            if blocks.len() < joined.len() {
                blocks.retain(|&block| !can_add(graph, block));
            }
            // A name can stand for several things. Overloads of one function are a single block.
            blocks.sort_unstable();
            blocks.dedup();
            targets.extend(blocks.into_iter().map(|block| (site as u32, block)));
        }
        (FileLinks { resolved, failed, targets }, has_earlier)
    }

    fn targets_of(&self, site: u32) -> &[(u32, NodeId)] {
        let start = self.targets.partition_point(|(other, _)| *other < site);
        let rest = &self.targets[start..];
        &rest[..rest.partition_point(|(other, _)| *other == site)]
    }
}

/// Whether a declaration can add to one that is somewhere else.
///
/// With `interface Window`, code extends the one that browsers have. The name still stands for
/// that, and not for the addition. But `const abs = Math.abs` is a thing of its own, even though
/// the server also names the function outside that a call of it ends up in.
///
/// Only in TypeScript. In C#, the other parts of a type are the same type.
fn can_add(graph: &Graph, id: NodeId) -> bool {
    let Node { key, kind, .. } = graph.node(id);
    let is_inside_file = |container| graph.node(container).kind == NodeKind::Module;
    key.lang == LangId::TypeScript
        && match kind {
            NodeKind::Type(TypeFlavor::Interface) => true,
            // A namespace, as opposed to a file.
            NodeKind::Module => graph.container(id).is_some_and(is_inside_file),
            _ => false,
        }
}

fn lang_of(file: &RelPath) -> Option<LangId> {
    Grammar::for_path(file.as_str()).map(Grammar::lang)
}

/// Whether nothing but formatting differs between two versions of a file, so that references lead
/// where they did.
pub(crate) fn means_the_same(before: &Arc<SourceFile>, now: &Arc<SourceFile>) -> bool {
    Arc::ptr_eq(before, now)
        || before.facts.code == now.facts.code && before.facts.sites.len() == now.facts.sites.len()
}

/// What tells the sites of a declaration apart: what each of them does, and with which name.
type Mark<'a> = (RefKind, &'a str);

/// The positions of some sites and what they are, in the order of the code.
type Marks<'a> = Vec<(u32, Mark<'a>)>;

/// The sites in each declaration of a file. Those outside of any have no path.
fn sites_by_owner(source: &SourceFile) -> BTreeMap<NumberedPath, Marks<'_>> {
    let SourceFile { facts, text, .. } = source;
    let owners = facts.numbered_paths();
    let mut sites: BTreeMap<NumberedPath, Marks> = BTreeMap::new();
    for (index, site) in (0..).zip(&facts.sites) {
        let owner = site.owner.map(|owner| owners[owner as usize].clone());
        let mark = (site.kind, site.span.of(text));
        sites.entry(owner.unwrap_or_default()).or_default().push((index, mark));
    }
    sites
}

/// The new position of each site of a file that is most likely still the same after a change: those
/// before and after the place where something has changed, in each declaration.
fn same_sites(before: &SourceFile, now: &SourceFile) -> Vec<Option<u32>> {
    let mut same = vec![None; before.facts.sites.len()];
    let now = sites_by_owner(now);
    for (owner, old) in sites_by_owner(before) {
        let Some(new) = now.get(&owner) else { continue };
        let is_same = |(old, new): &(&(u32, Mark), &(u32, Mark))| old.1 == new.1;
        let first = old.iter().zip(new).take_while(is_same).count();
        let rest = old[first..].iter().rev().zip(new[first..].iter().rev()).take_while(is_same);
        for ((old, _), (new, _)) in old.iter().zip(new).take(first).chain(rest) {
            same[*old as usize] = Some(*new);
        }
    }
    same
}

/// Tells whether saved links still fit a file. They do if it has the same text, and we still find
/// the same references in that.
fn fingerprint(source: &SourceFile) -> H128 {
    let mut hash = Hasher128::default();
    hash.write(source.content.as_bytes());
    for site in &source.facts.sites {
        hash.write(&[site.kind as u8]);
        hash.write(&site.span.start.to_le_bytes());
    }
    hash.finish()
}

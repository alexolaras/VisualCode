use std::collections::BTreeMap;

use plat_lsp::{Answer, RelPath};
use plat_model::{H128, Hasher128, LangId, Node, NodeId, NodeKind, TypeFlavor};
use plat_store::{Saved, SavedFile, SavedSearch};
use plat_syntax::{Grammar, Site, SourceFile};
use rayon::prelude::*;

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
        for (lang, problems) in &answers.problems {
            links.files.retain(|file, _| lang_of(file) != Some(*lang));
            let setup = setups.get(lang).copied();
            links.searches.insert(*lang, Search { setup, problems: problems.clone() });
            links.failures.remove(lang);
        }
        for (lang, error) in &answers.failures {
            links.failures.insert(*lang, error.to_string());
        }
        let files: Vec<_> = answers.by_file().collect();
        let files = files.into_par_iter().map(|(file, given)| {
            (file.clone(), FileLinks::new(folder, graph, answers, file, given))
        });
        links.files.extend(files.collect::<Vec<_>>());
        links
    }

    /// Takes over what was saved about files that have not changed since. `nodes` has the block
    /// for each one that was saved, if it is still there.
    pub(crate) fn recall(saved: &Saved, folder: &Folder, nodes: &[Option<NodeId>]) -> Links {
        let mut links = Links::default();
        for SavedSearch { lang, setup, problems } in &saved.searches {
            let search = Search { setup: Some(*setup), problems: problems.clone() };
            links.searches.insert(*lang, search);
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
            problems: search.problems.clone(),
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

    /// Why a language could not be searched the last time, and whether an earlier search has left
    /// something.
    pub(crate) fn failures(&self) -> impl Iterator<Item = (LangId, &str, bool)> {
        let has_earlier = |lang| self.searches.contains_key(lang);
        self.failures.iter().map(move |(lang, error)| (*lang, error.as_str(), has_earlier(lang)))
    }
}

impl FileLinks {
    fn new(
        folder: &Folder,
        graph: &Graph,
        answers: &Answers,
        file: &RelPath,
        given: &[Option<Answer>],
    ) -> FileLinks {
        let mut targets = Vec::new();
        for site in 0..given.len() {
            let joined = answers.wired_targets(file, site, &folder.sources);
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
        let sites = folder.sources[file].facts.sites.iter().zip(given);
        let is_resolved = |(site, answer): &(&Site, &Option<Answer>)| {
            site.is_mention() && matches!(answer, None | Some(Answer::Found(_)))
        };
        FileLinks {
            resolved: sites.filter(is_resolved).count() as u32,
            failed: given.iter().filter(|it| matches!(it, Some(Answer::Failed(_)))).count() as u32,
            targets,
        }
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

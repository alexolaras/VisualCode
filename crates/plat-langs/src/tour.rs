use std::collections::{BTreeSet, HashSet, VecDeque};
use std::iter;

use camino::Utf8Path;
use futures_util::future::try_join_all;
use plat_lsp::{Change, Client, Event, Failure, RelPath, Sources};
use plat_model::LangId;
use serde::Deserialize;
use serde_json::json;

use crate::{TSCONFIGS, csharp, language_id};

/// Files that TypeScript's server has open at the same time to be asked about. Each time one is
/// opened, it goes through all that are.
const OPEN_FILES: usize = 32;

/// TypeScript projects that stay loaded after the files in them. One further up often covers some
/// files that the closest one leaves out, so it comes up again and again, and can be large.
const LOADED_PROJECTS: usize = 16;

/// Shows a server the files of its workspace, in portions that it can handle.
///
/// Most servers get to know everything at once. TypeScript's server has to be led through one
/// project after the other. It looks for the `tsconfig.json` of a file only when the file is opened.
/// For any other, it takes some project that happens to be loaded and to contain it, and there,
/// `@/store` can be unknown or something else. But with many open files, it gets slower and slower.
///
/// A guide lives as long as the server and leads it through as many [`Tour`]s as needed. Any of them
/// can be given up halfway.
pub struct Guide {
    client: Client,
    lang: LangId,
    /// The files of the last portion. They stay open until there is another one.
    open: Vec<RelPath>,
    /// One open file for each of the last projects, by its `tsconfig.json`. The server forgets
    /// projects without any. The latest are at the end.
    anchors: Vec<(String, RelPath)>,
    /// Files that no `tsconfig.json` covers, from all tours so far. The server makes up a project for
    /// those that are open, and their code can refer to each other without any import. So it has to
    /// see all of them together, even if it is only asked about one.
    strays: BTreeSet<RelPath>,
}

/// Files that a server will be asked about, and has not seen yet.
pub struct Tour {
    portions: VecDeque<Vec<RelPath>>,
    /// Those that no `tsconfig.json` covers. They come last, all at once.
    strays: Vec<RelPath>,
}

impl Tour {
    /// The files that come next, if they are those that no `tsconfig.json` covers. The server still
    /// takes changes to `package.json` files into account for them.
    pub fn strays(&self) -> &[RelPath] {
        if self.portions.is_empty() { &self.strays } else { &[] }
    }
}

impl Guide {
    /// Tells a server which files there are. `projects` are those that say how C# files belong
    /// together.
    pub async fn new(
        client: Client,
        lang: LangId,
        sources: &Sources,
        projects: impl IntoIterator<Item = &RelPath>,
    ) -> Guide {
        let guide = Guide { client, lang, open: vec![], anchors: vec![], strays: BTreeSet::new() };
        let ours = sources.keys().filter(|file| guide.is_ours(sources, file));
        guide.client.sync(ours.map(|file| guide.show(sources, file)).collect::<Vec<_>>()).await;
        if lang == LangId::CSharp {
            csharp::open_projects(&guide.client, projects);
        }
        guide
    }

    /// Plans to go through some files. `configs` are all `tsconfig.json` files.
    pub fn plan<'a>(
        &self,
        files: impl IntoIterator<Item = &'a RelPath>,
        configs: impl IntoIterator<Item = &'a RelPath>,
    ) -> Tour {
        let files: Vec<&RelPath> = files.into_iter().collect();
        let to_own = |files: &[&RelPath]| files.iter().map(|&file| file.clone()).collect();
        if self.lang != LangId::TypeScript {
            return Tour { portions: VecDeque::from([to_own(&files)]), strays: vec![] };
        }
        let is_covered = self.client.workspace().root().ancestors().skip(1).any(has_config);
        let (covered, strays) = by_project(files, configs, is_covered);
        Tour { portions: covered.chunks(OPEN_FILES).map(to_own).collect(), strays: to_own(&strays) }
    }

    /// Shows the next files, which the server can be asked about until the next call. `None` after
    /// the last ones.
    pub async fn next(
        &mut self,
        tour: &mut Tour,
        sources: &Sources,
    ) -> Result<Option<Vec<RelPath>>, Failure> {
        let Some(files) = tour.portions.pop_front() else {
            let strays = std::mem::take(&mut tour.strays);
            if strays.is_empty() {
                return Ok(None);
            }
            self.strays.extend(strays.iter().cloned());
            self.open(self.strays.iter().cloned().collect(), sources).await;
            return Ok(Some(strays));
        };
        if self.lang != LangId::TypeScript {
            return Ok(Some(files));
        }
        self.open(files.clone(), sources).await;
        let configs = files.iter().map(|file| config_of(&self.client, file));
        let configs = try_join_all(configs).await?;
        let mut covered = Vec::new();
        for (file, config) in files.into_iter().zip(configs) {
            if let Some(config) = config {
                self.strays.remove(&file);
                self.anchors.retain(|(known, _)| *known != config);
                self.anchors.push((config, file.clone()));
                covered.push(file);
            } else {
                tour.strays.push(file);
            }
        }
        Ok(Some(covered))
    }

    /// Tells the server about changes on the disk. `sources` are what is there now.
    pub async fn follow(&mut self, changes: &[(RelPath, Event)], sources: &Sources) {
        // The C# server only listens to those who watch the folder for it.
        let listens = self.lang != LangId::CSharp;
        if listens {
            self.client.notice(changes.iter().map(|(file, event)| (file, *event))).await;
        }
        let is_there = |file: &RelPath| sources.contains_key(file);
        let show = |(file, _): &(RelPath, Event)| match is_there(file) {
            true if self.is_open(file) || !listens => as_text(sources, file),
            true => self.show(sources, file),
            false => Change::Gone { file: file.clone() },
        };
        self.client.sync(changes.iter().map(show).collect::<Vec<_>>()).await;
        self.open.retain(is_there);
        self.anchors.retain(|(_, file)| is_there(file));
        self.strays.retain(is_there);
    }

    /// Opens files, and then closes the last ones. In this order, the projects of both stay loaded.
    async fn open(&mut self, files: Vec<RelPath>, sources: &Sources) {
        let oldest = self.anchors.len().saturating_sub(LOADED_PROJECTS);
        let needed = files.iter().chain(self.anchors[oldest..].iter().map(|(_, file)| file));
        let needed: HashSet<&RelPath> = needed.collect();
        let done = self.open.iter().chain(self.anchors[..oldest].iter().map(|(_, file)| file));
        let done = done.filter(|file| !needed.contains(file)).map(|file| on_disk(sources, file));
        let changes: Vec<Change> =
            files.iter().map(|file| as_text(sources, file)).chain(done).collect();
        // Nothing can come in between. So whoever gives up leaves no file open that we forget about.
        self.client.sync(changes).await;
        self.anchors.drain(..oldest);
        self.open = files;
    }

    fn is_open(&self, file: &RelPath) -> bool {
        self.open.contains(file) || self.anchors.iter().any(|(_, anchor)| anchor == file)
    }

    fn is_ours(&self, sources: &Sources, file: &RelPath) -> bool {
        sources[file].grammar.lang() == self.lang
    }

    /// How a server has to know about a file before it is asked.
    fn show(&self, sources: &Sources, file: &RelPath) -> Change {
        match self.lang {
            // It answers only about files it was sent.
            LangId::Python => as_text(sources, file),
            _ => on_disk(sources, file),
        }
    }
}

fn as_text(sources: &Sources, file: &RelPath) -> Change {
    let language = language_id(file.as_str());
    Change::Text { file: file.clone(), language, text: sources[file].text.clone() }
}

fn on_disk(sources: &Sources, file: &RelPath) -> Change {
    Change::Disk { file: file.clone(), text: sources[file].text.clone() }
}

/// Puts files next to each other that have the same `tsconfig.json` above them, and returns those
/// that have none separately.
///
/// This is not always the one that counts, because it can leave out files. The server knows better.
fn by_project<'a>(
    files: Vec<&'a RelPath>,
    configs: impl IntoIterator<Item = &'a RelPath>,
    is_covered: bool,
) -> (Vec<&'a RelPath>, Vec<&'a RelPath>) {
    let split = |file: &'a str| file.rsplit_once('/').unwrap_or(("", file));
    let configs = configs.into_iter().map(|config| split(config.as_str()));
    let folders: HashSet<&str> =
        configs.filter(|(_, name)| TSCONFIGS.contains(name)).map(|(folder, _)| folder).collect();
    let closest = |file: &'a RelPath| {
        let mut above = iter::successors(Some(split(file.as_str()).0), |folder| {
            (!folder.is_empty()).then(|| split(folder).0)
        });
        above.find(|folder| folders.contains(folder)).or(is_covered.then_some(""))
    };
    let files = files.into_iter().map(|file| (closest(file), file));
    let (mut covered, strays): (Vec<_>, Vec<_>) = files.partition(|(folder, _)| folder.is_some());
    covered.sort_unstable();
    let files = |found: Vec<(_, &'a RelPath)>| found.into_iter().map(|(_, file)| file).collect();
    (files(covered), files(strays))
}

fn has_config(folder: &Utf8Path) -> bool {
    TSCONFIGS.iter().any(|name| folder.join(name).exists())
}

/// The `tsconfig.json` that covers an open file.
async fn config_of(client: &Client, file: &RelPath) -> Result<Option<String>, Failure> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProjectInfo {
        config_file_path: String,
    }
    let document = json!({ "textDocument": { "uri": client.workspace().uri(file) } });
    match client.ask("custom/projectInfo", document).await {
        Ok(ProjectInfo { config_file_path: config }) => {
            Ok(Some(config).filter(|it| !it.is_empty()))
        }
        // It cannot make sense of this file. That is no reason to give up on the others.
        Err(Failure::Refused { .. }) => Ok(None),
        Err(failure) => Err(failure),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_same_project_come_together() {
        let paths = |names: &[&str]| names.iter().map(|&name| RelPath::new(name)).collect();
        let files: Vec<RelPath> = paths(&["z.ts", "a/b/deep/x.ts", "b/x.ts", "a/x.ts", "a/b/y.ts"]);
        let sorted = |configs: &[&str], is_covered| {
            let configs: Vec<RelPath> = paths(configs);
            let files = files.iter().collect();
            let (covered, strays) = by_project(files, &configs, is_covered);
            [covered, strays]
                .map(|files| files.iter().map(|file| file.as_str()).collect::<Vec<_>>().join(" "))
        };
        let configs = ["a/tsconfig.json", "a/b/jsconfig.json", "b/tsconfig.build.json"];
        let expected = ["a/x.ts a/b/deep/x.ts a/b/y.ts", "z.ts b/x.ts"];
        assert_eq!(sorted(&configs, false), expected);
        // There is one above the folder.
        let expected = ["b/x.ts z.ts a/x.ts a/b/deep/x.ts a/b/y.ts", ""];
        assert_eq!(sorted(&configs, true), expected);
        assert_eq!(sorted(&[], false)[0], "");
        let expected = ["a/b/deep/x.ts a/b/y.ts a/x.ts b/x.ts z.ts", ""];
        assert_eq!(sorted(&["tsconfig.json"], false), expected);
    }
}

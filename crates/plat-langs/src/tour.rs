use std::collections::{HashSet, VecDeque};
use std::{iter, mem};

use camino::Utf8Path;
use futures_util::future::try_join_all;
use plat_lsp::{Change, Client, Failure, RelPath};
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

type File<'a> = (&'a RelPath, &'a str);

/// Shows a server the files of its workspace, as they are on disk, in portions that it can handle.
///
/// Later versions of a file are up to the caller, as [`Change::Text`].
///
/// Most servers get to know everything at once. TypeScript's server has to be led through one
/// project after the other. It looks for the `tsconfig.json` of a file only when the file is opened.
/// For any other, it takes some project that happens to be loaded and to contain it, and there,
/// `@/store` can be unknown or something else. But with many open files, it gets slower and slower.
pub struct Tour<'a> {
    client: &'a Client,
    lang: LangId,
    /// Still to be shown.
    portions: VecDeque<Vec<File<'a>>>,
    /// The files of the last portion.
    open: Vec<File<'a>>,
    /// One open file for each of the last projects, by its `tsconfig.json`. The server forgets
    /// projects without any. The latest are at the end.
    anchors: Vec<(String, File<'a>)>,
    /// Files that no `tsconfig.json` covers. The server makes up a project for those that are open,
    /// so it has to see all of them together.
    strays: Vec<File<'a>>,
}

impl<'a> Tour<'a> {
    /// `configs` are the `tsconfig.json` files, and `projects` those that say how C# files belong
    /// together.
    pub async fn new(
        client: &'a Client,
        lang: LangId,
        files: Vec<File<'a>>,
        configs: impl IntoIterator<Item = &'a RelPath>,
        projects: &[&RelPath],
    ) -> Self {
        let show = |file: &File| match lang {
            // It answers only about files it was sent.
            LangId::Python => as_text(file),
            _ => on_disk(file),
        };
        client.sync(files.iter().map(show).collect::<Vec<_>>()).await;
        if lang == LangId::CSharp {
            csharp::open_projects(client, projects);
        }
        let (portions, strays) = if lang == LangId::TypeScript {
            let is_covered = client.workspace().root().ancestors().skip(1).any(has_config);
            let (covered, strays) = by_project(files, configs, is_covered);
            (covered.chunks(OPEN_FILES).map(<[_]>::to_vec).collect(), strays)
        } else {
            (VecDeque::from([files]), vec![])
        };
        Tour { client, lang, portions, open: vec![], anchors: vec![], strays }
    }

    /// The files that come next, if they are those that no `tsconfig.json` covers. The server still
    /// takes changes to `package.json` files into account for them.
    pub fn strays(&self) -> impl Iterator<Item = &'a RelPath> {
        let strays = self.strays.iter().filter(|_| self.portions.is_empty());
        strays.map(|(file, _)| *file)
    }

    /// The next files, which the server can be asked about until the next call. `None` after the
    /// last ones.
    pub async fn next(&mut self) -> Result<Option<Vec<&'a RelPath>>, Failure> {
        let names = |files: &[File<'a>]| files.iter().map(|(file, _)| *file).collect::<Vec<_>>();
        let Some(files) = self.portions.pop_front() else {
            let strays = mem::take(&mut self.strays);
            let names = names(&strays);
            self.open(strays).await;
            return Ok((!names.is_empty()).then_some(names));
        };
        if self.lang != LangId::TypeScript {
            return Ok(Some(names(&files)));
        }
        self.open(files.clone()).await;
        let configs = files.iter().map(|(file, _)| config_of(self.client, file));
        let configs = try_join_all(configs).await?;
        let mut covered = Vec::new();
        for (file, config) in files.into_iter().zip(configs) {
            if let Some(config) = config {
                self.anchors.retain(|(known, _)| *known != config);
                self.anchors.push((config, file));
                covered.push(file.0);
            } else {
                self.strays.push(file);
            }
        }
        Ok(Some(covered))
    }

    /// Opens files, and then closes the last ones. In this order, the projects of both stay loaded.
    async fn open(&mut self, files: Vec<File<'a>>) {
        self.client.sync(files.iter().map(as_text).collect::<Vec<_>>()).await;
        let mut done = mem::replace(&mut self.open, files);
        let oldest = self.anchors.len().saturating_sub(LOADED_PROJECTS);
        done.extend(self.anchors.drain(..oldest).map(|(_, file)| file));
        let needed = self.open.iter().chain(self.anchors.iter().map(|(_, file)| file));
        let needed: HashSet<&RelPath> = needed.map(|(file, _)| *file).collect();
        let done = done.iter().filter(|(file, _)| !needed.contains(file)).map(on_disk);
        self.client.sync(done.collect::<Vec<_>>()).await;
    }
}

fn as_text((file, text): &File) -> Change {
    let language = language_id(file.as_str());
    Change::Text { file: (*file).clone(), language, text: (*text).to_owned() }
}

fn on_disk((file, text): &File) -> Change {
    Change::Disk { file: (*file).clone(), text: (*text).to_owned() }
}

/// Puts files next to each other that have the same `tsconfig.json` above them, and returns those
/// that have none separately.
///
/// This is not always the one that counts, because it can leave out files. The server knows better.
fn by_project<'a>(
    files: Vec<File<'a>>,
    configs: impl IntoIterator<Item = &'a RelPath>,
    is_covered: bool,
) -> (Vec<File<'a>>, Vec<File<'a>>) {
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
    let files = files.into_iter().map(|file| (closest(file.0), file));
    let (mut covered, strays): (Vec<_>, Vec<_>) = files.partition(|(folder, _)| folder.is_some());
    covered.sort_unstable();
    let files = |found: Vec<(_, File<'a>)>| found.into_iter().map(|(_, file)| file).collect();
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
            let files = files.iter().map(|file| (file, "")).collect();
            let (covered, strays) = by_project(files, &configs, is_covered);
            [covered, strays].map(|files| {
                files.iter().map(|(file, _)| file.as_str()).collect::<Vec<_>>().join(" ")
            })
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

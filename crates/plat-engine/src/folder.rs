use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fmt, fs, io};

use ignore::{DirEntry, WalkBuilder};
use plat_langs::is_tsconfig;
use plat_lsp::{RelPath, Workspace};
use plat_model::LangId;
use plat_syntax::{Grammar, SourceFile};
use rayon::prelude::*;

/// Larger files are data that happens to be stored as code.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A folder with source code, as it was when it was read.
pub struct Folder {
    pub workspace: Workspace,
    pub sources: HashMap<RelPath, SourceFile>,
    /// The `package.json` files.
    pub manifests: BTreeMap<RelPath, String>,
    /// The `tsconfig.json` files and their like.
    pub configs: BTreeMap<RelPath, String>,
    /// The `.csproj` files.
    pub projects: BTreeMap<RelPath, String>,
    /// Other files that say how C# projects are built.
    pub builds: BTreeMap<RelPath, String>,
    /// Source files that are not in `sources`.
    pub omitted: BTreeMap<RelPath, Omission>,
}

/// Why a source file was left out.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Omission {
    /// We can read this language, but were not asked to.
    Language(LangId),
    /// C# mixed with HTML, in `.razor` and `.cshtml` files. We cannot read that yet.
    Razor,
    TooLarge,
    /// Not UTF-8, or we may not read it.
    Unreadable,
}

impl fmt::Display for Omission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Omission::Language(lang) => write!(f, "{} is not supported yet", lang.title()),
            Omission::Razor => f.write_str("Razor is not supported yet"),
            Omission::TooLarge => write!(f, "larger than {} MB", MAX_BYTES >> 20),
            Omission::Unreadable => f.write_str("not readable as UTF-8 text"),
        }
    }
}

enum Content {
    Source(SourceFile),
    Manifest(String),
    Config(String),
    Project(String),
    Build(String),
    Omitted(Omission),
}

impl Folder {
    /// Reads every source file in the given languages, except what Git ignores.
    pub fn read(root: &Path, langs: &[LangId]) -> io::Result<Folder> {
        let workspace = Workspace::new(root)?;
        let mut paths = walk(workspace.root().as_std_path())?;
        remove_builds(&mut paths);
        let contents: Vec<_> = paths
            .into_par_iter()
            .filter_map(|(file, path)| Some((read(&file, &path, langs)?, file)))
            .collect();

        let mut folder = Folder {
            workspace,
            sources: HashMap::new(),
            manifests: BTreeMap::new(),
            configs: BTreeMap::new(),
            projects: BTreeMap::new(),
            builds: BTreeMap::new(),
            omitted: BTreeMap::new(),
        };
        for (content, file) in contents {
            match content {
                Content::Source(source) => drop(folder.sources.insert(file, source)),
                Content::Manifest(text) => drop(folder.manifests.insert(file, text)),
                Content::Config(text) => drop(folder.configs.insert(file, text)),
                Content::Project(text) => drop(folder.projects.insert(file, text)),
                Content::Build(text) => drop(folder.builds.insert(file, text)),
                Content::Omitted(why) => drop(folder.omitted.insert(file, why)),
            }
        }
        Ok(folder)
    }
}

/// The text of a file, without the mark that some editors put at the start. Servers do not count it.
fn text(path: &Path) -> io::Result<String> {
    let mut text = fs::read_to_string(path)?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

/// `None` for files that say nothing about code.
fn read(file: &RelPath, path: &Path, langs: &[LangId]) -> Option<Content> {
    let name = file.as_str().rsplit('/').next().unwrap_or_default();
    if name == "package.json" {
        return text(path).ok().map(Content::Manifest);
    }
    if is_tsconfig(name) {
        return text(path).ok().map(Content::Config);
    }
    if langs.contains(&LangId::CSharp) && plat_langs::is_build_file(name) {
        return text(path).ok().map(Content::Build);
    }
    match name.rsplit_once('.')? {
        // One that cannot be read is a project all the same. Its language server will complain.
        (_, "csproj") => {
            return Some(Content::Project(text(path).unwrap_or_default()));
        }
        (_, "razor" | "cshtml") if langs.contains(&LangId::CSharp) => {
            return Some(Content::Omitted(Omission::Razor));
        }
        _ => {}
    }
    let grammar = Grammar::for_path(name)?;
    if !langs.contains(&grammar.lang()) {
        return Some(Content::Omitted(Omission::Language(grammar.lang())));
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_BYTES) {
        return Some(Content::Omitted(Omission::TooLarge));
    }
    Some(match text(path) {
        Ok(text) => Content::Source(SourceFile::parse(grammar, text)),
        Err(_) => Content::Omitted(Omission::Unreadable),
    })
}

/// Leaves out what building C# projects has produced, even if nobody told Git to ignore it.
fn remove_builds(files: &mut Vec<(RelPath, PathBuf)>) {
    let split = |path: &str| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        (folder.to_owned(), name.to_owned())
    };
    let projects = files.iter().filter(|(file, _)| file.as_str().ends_with(".csproj"));
    let projects: HashSet<String> = projects.map(|(file, _)| split(file.as_str()).0).collect();
    files.retain(|(file, _)| {
        let file = file.as_str();
        !file.match_indices('/').any(|(end, _)| {
            let (folder, name) = split(&file[..end]);
            matches!(name.as_str(), "bin" | "obj") && projects.contains(&folder)
        })
    });
}

/// Every file that Git does not ignore.
fn walk(root: &Path) -> io::Result<Vec<(RelPath, PathBuf)>> {
    // Installed packages are not part of the folder, even if nobody told Git so.
    let ours = |entry: &DirEntry| entry.file_name() != "node_modules";
    let mut files = Vec::new();
    // The rules in `.gitignore` make sense without a repository too.
    for entry in WalkBuilder::new(root).require_git(false).filter_entry(ours).build() {
        let entry = match entry {
            Ok(entry) => entry,
            // The folder itself. Without it there is nothing to show.
            Err(error) if files.is_empty() && !root.is_dir() => {
                return Err(io::Error::other(error));
            }
            // Some folder in it that we may not enter.
            Err(_) => continue,
        };
        if entry.file_type().is_some_and(|kind| kind.is_file())
            && let Ok(relative) = entry.path().strip_prefix(root)
            && let Some(relative) = relative.to_str()
        {
            files.push((RelPath::new(relative.replace('\\', "/")), entry.into_path()));
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_build_produces_is_not_source_code() {
        let paths = |files: &[&str]| -> Vec<(RelPath, PathBuf)> {
            files.iter().map(|file| (RelPath::new(*file), PathBuf::new())).collect()
        };
        let ours =
            ["Core/Core.csproj", "Core/Order.cs", "Core/Cabin/bin/Shelf.cs", "tools/bin/run.js"];
        let built = ["Core/obj/Debug/Core.AssemblyInfo.cs", "Core/bin/Debug/net10.0/x.js"];
        let mut files = paths(&[&ours[..], &built].concat());
        remove_builds(&mut files);
        assert_eq!(files, paths(&ours));

        let mut files = paths(&["App.csproj", "Program.cs", "obj/App.cs"]);
        remove_builds(&mut files);
        assert_eq!(files, paths(&["App.csproj", "Program.cs"]));
    }
}

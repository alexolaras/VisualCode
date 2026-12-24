use std::collections::{BTreeMap, HashMap};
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
    /// Source files that are not in `sources`.
    pub omitted: BTreeMap<RelPath, Omission>,
}

/// Why a source file was left out.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Omission {
    /// We can read this language, but were not asked to.
    Language(LangId),
    TooLarge,
    /// Not UTF-8, or we may not read it.
    Unreadable,
}

impl fmt::Display for Omission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Omission::Language(lang) => write!(f, "{} is not supported yet", lang.title()),
            Omission::TooLarge => write!(f, "larger than {} MB", MAX_BYTES >> 20),
            Omission::Unreadable => f.write_str("not readable as UTF-8 text"),
        }
    }
}

enum Content {
    Source(SourceFile),
    Manifest(String),
    Config(String),
    Omitted(Omission),
}

impl Folder {
    /// Reads every source file in the given languages, except what Git ignores.
    pub fn read(root: &Path, langs: &[LangId]) -> io::Result<Folder> {
        let workspace = Workspace::new(root)?;
        let paths = walk(workspace.root().as_std_path())?;
        let contents: Vec<_> = paths
            .into_par_iter()
            .filter_map(|(file, path)| Some((read(&file, &path, langs)?, file)))
            .collect();

        let mut folder = Folder {
            workspace,
            sources: HashMap::new(),
            manifests: BTreeMap::new(),
            configs: BTreeMap::new(),
            omitted: BTreeMap::new(),
        };
        for (content, file) in contents {
            match content {
                Content::Source(source) => drop(folder.sources.insert(file, source)),
                Content::Manifest(text) => drop(folder.manifests.insert(file, text)),
                Content::Config(text) => drop(folder.configs.insert(file, text)),
                Content::Omitted(why) => drop(folder.omitted.insert(file, why)),
            }
        }
        Ok(folder)
    }
}

/// `None` for files that say nothing about code.
fn read(file: &RelPath, path: &Path, langs: &[LangId]) -> Option<Content> {
    let name = file.as_str().rsplit('/').next().unwrap_or_default();
    if name == "package.json" {
        return fs::read_to_string(path).ok().map(Content::Manifest);
    }
    if is_tsconfig(name) {
        return fs::read_to_string(path).ok().map(Content::Config);
    }
    let grammar = Grammar::for_path(name)?;
    if !langs.contains(&grammar.lang()) {
        return Some(Content::Omitted(Omission::Language(grammar.lang())));
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_BYTES) {
        return Some(Content::Omitted(Omission::TooLarge));
    }
    Some(match fs::read_to_string(path) {
        Ok(text) => Content::Source(SourceFile::parse(grammar, text)),
        Err(_) => Content::Omitted(Omission::Unreadable),
    })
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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use std::{fmt, fs, io};

use ignore::{DirEntry, WalkBuilder};
use plat_langs::is_tsconfig;
use plat_lsp::{RelPath, Sources, Workspace};
use plat_model::LangId;
use plat_syntax::{Grammar, SourceFile};
use rayon::prelude::*;

/// Larger files are data that happens to be stored as code.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Some disks write down the time of a change no more exactly than this. If a file was written just
/// before we read it, it can change again and still look the same.
const TICK: Duration = Duration::from_millis(50);

/// A folder with source code, as it was when it was read.
pub struct Folder {
    pub workspace: Workspace,
    pub sources: Sources,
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
    langs: Vec<LangId>,
    /// Tells whether one of the sources is still what was read.
    stamps: HashMap<RelPath, Stamp>,
}

/// What the disk says about a file besides its contents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stamp {
    modified: SystemTime,
    bytes: u64,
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
    Source(Arc<SourceFile>, Option<Stamp>),
    Manifest(String),
    Config(String),
    Project(String),
    Build(String),
    Omitted(Omission),
}

impl Folder {
    /// Reads every source file in the given languages, except what Git ignores.
    pub fn read(root: &Path, langs: &[LangId]) -> io::Result<Folder> {
        Folder::read_since(Workspace::new(root)?, langs, None)
    }

    /// Reads the folder as it is now. That takes much less time than before, because only source
    /// files that have changed are read again.
    pub fn read_again(&self) -> io::Result<Folder> {
        Folder::read_since(self.workspace.clone(), &self.langs, Some(self))
    }

    /// Reads all of the folder once more, for the case that [`Folder::read_again`] has missed
    /// something.
    pub(crate) fn read_afresh(&self) -> io::Result<Folder> {
        Folder::read_since(self.workspace.clone(), &self.langs, None)
    }

    /// Whether nothing differs that the map depends on.
    pub(crate) fn has_same_files(&self, other: &Folder) -> bool {
        let is_same = |(file, source): (&RelPath, &Arc<SourceFile>)| {
            other.sources.get(file).is_some_and(|other| Arc::ptr_eq(source, other))
        };
        self.sources.len() == other.sources.len()
            && self.sources.iter().all(is_same)
            && self.manifests == other.manifests
            && self.configs == other.configs
            && self.projects == other.projects
            && self.builds == other.builds
            && self.omitted == other.omitted
    }

    /// The files in one language.
    pub fn sources_in(&self, lang: LangId) -> impl Iterator<Item = (&RelPath, &SourceFile)> {
        let sources = self.sources.iter().map(|(file, source)| (file, &**source));
        sources.filter(move |(_, source)| source.grammar.lang() == lang)
    }

    fn read_since(
        workspace: Workspace,
        langs: &[LangId],
        before: Option<&Folder>,
    ) -> io::Result<Folder> {
        let mut paths = walk(workspace.root().as_std_path())?;
        remove_builds(&mut paths);
        let contents: Vec<_> = paths
            .into_par_iter()
            .filter_map(|(file, path)| Some((read(&file, &path, langs, before)?, file)))
            .collect();

        let mut folder = Folder {
            workspace,
            langs: langs.to_vec(),
            stamps: HashMap::new(),
            sources: HashMap::new(),
            manifests: BTreeMap::new(),
            configs: BTreeMap::new(),
            projects: BTreeMap::new(),
            builds: BTreeMap::new(),
            omitted: BTreeMap::new(),
        };
        for (content, file) in contents {
            match content {
                Content::Source(source, stamp) => {
                    folder.stamps.extend(stamp.map(|stamp| (file.clone(), stamp)));
                    folder.sources.insert(file, source);
                }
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

/// Whether a file with this name can have a say in what the map shows. Git may still ignore it.
pub(crate) fn is_about_code(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    Grammar::for_path(name).is_some()
        || name == "package.json"
        || is_tsconfig(name)
        || plat_langs::is_build_file(name)
        || matches!(ending, "csproj" | "razor" | "cshtml")
        // What Git is told to ignore.
        || matches!(name, ".gitignore" | ".ignore")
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
fn read(file: &RelPath, path: &Path, langs: &[LangId], before: Option<&Folder>) -> Option<Content> {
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
    let stamp = fs::metadata(path).ok().and_then(|metadata| {
        Some(Stamp { modified: metadata.modified().ok()?, bytes: metadata.len() })
    });
    if stamp.is_some_and(|stamp| stamp.bytes > MAX_BYTES) {
        return Some(Content::Omitted(Omission::TooLarge));
    }
    let known = before.and_then(|folder| folder.sources.get(file));
    if let Some(known) = known
        && stamp.is_some()
        && before.and_then(|folder| folder.stamps.get(file)) == stamp.as_ref()
    {
        return Some(Content::Source(known.clone(), stamp));
    }
    let is_settled = |stamp: &Stamp| {
        SystemTime::now().duration_since(stamp.modified).is_ok_and(|passed| passed > TICK)
    };
    let stamp = stamp.filter(is_settled);
    Some(match text(path) {
        Ok(text) => {
            let known = known.filter(|known| known.text == text).cloned();
            let source = known.unwrap_or_else(|| Arc::new(SourceFile::parse(grammar, text)));
            Content::Source(source, stamp)
        }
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
    fn only_what_has_changed_is_read_again() {
        let root = std::env::temp_dir().join(format!("plat-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a new folder");
        // The time tells when the file was written, whatever the clock says.
        let write = |file: &str, text: &str, time: SystemTime| {
            let path = root.join(file);
            fs::write(&path, text).expect("a file");
            let file = fs::File::options().write(true).open(path).expect("the same file");
            file.set_modified(time).expect("another time");
        };
        let (now, earlier) = (SystemTime::now(), SystemTime::now() - Duration::from_secs(60));
        write("old.ts", "let a = 1;", earlier);
        write("new.ts", "let a = 1;", now);
        write("same.ts", "let a = 1;", now);
        let first = Folder::read(&root, &[LangId::TypeScript]).expect("a folder");
        write("old.ts", "let b = 2;", earlier);
        write("new.ts", "let b = 2;", now);
        write("same.ts", "let a = 1;", now + Duration::from_secs(1));
        let again = first.read_again().expect("the same folder");
        let text = |folder: &Folder, file: &str| folder.sources[file].text.clone();
        // Nothing but the time tells whether someone has written a file.
        assert_eq!(text(&again, "old.ts"), "let a = 1;");
        // But if that was just now, it can happen again at what looks like the same time.
        assert_eq!(text(&again, "new.ts"), "let b = 2;");
        assert!(Arc::ptr_eq(&again.sources["same.ts"], &first.sources["same.ts"]));
        assert_eq!(text(&first.read_afresh().expect("the same folder"), "old.ts"), "let b = 2;");
        fs::remove_dir_all(&root).expect("nobody else needs it");
    }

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

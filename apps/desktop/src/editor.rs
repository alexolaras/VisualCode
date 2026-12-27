//! Opens places in the code in the user's own editor.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;
use std::{env, fs, thread};

use plat_model::LangId;
use serde::{Deserialize, Serialize};
use tauri::State;
use ts_rs::TS;

use crate::project::Current;
use crate::settings;

/// An editor that we know how to start.
#[derive(Debug)]
struct Known {
    name: &'static str,
    family: Family,
    /// Its name among the apps of macOS, where a version can follow.
    app: &'static str,
    /// Its program on Windows, in the folder where it is installed.
    program: &'static str,
    /// What to type to start it on Linux.
    commands: &'static [&'static str],
}

/// Editors that are started the same way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Family {
    /// Visual Studio Code, and what others have made of it.
    Code,
    /// Those of JetBrains.
    Idea,
    /// Also from JetBrains, but it wants a solution instead of a folder.
    Rider,
}

/// Those for TypeScript come first. See [`Editors::best_first`].
const KNOWN: [Known; 6] = [
    Known {
        name: "Visual Studio Code",
        family: Family::Code,
        app: "Visual Studio Code",
        program: "Code.exe",
        commands: &["code"],
    },
    Known {
        name: "Cursor",
        family: Family::Code,
        app: "Cursor",
        program: "Cursor.exe",
        commands: &["cursor"],
    },
    Known {
        name: "VSCodium",
        family: Family::Code,
        app: "VSCodium",
        program: "VSCodium.exe",
        commands: &["codium"],
    },
    Known {
        name: "WebStorm",
        family: Family::Idea,
        app: "WebStorm",
        program: r"bin\webstorm64.exe",
        commands: &["webstorm"],
    },
    Known {
        name: "IntelliJ IDEA",
        family: Family::Idea,
        app: "IntelliJ IDEA",
        program: r"bin\idea64.exe",
        commands: &["idea", "intellij-idea-ultimate", "intellij-idea-community"],
    },
    Known {
        name: "Rider",
        family: Family::Rider,
        app: "Rider",
        program: r"bin\rider64.exe",
        commands: &["rider"],
    },
];

/// The editors on this computer, and which of them the user likes.
pub(crate) struct Editors {
    /// Looking for them once is enough.
    installed: OnceLock<Vec<Installed>>,
    /// The name of the one that was used last, by language.
    last: Mutex<BTreeMap<String, String>>,
    /// Where that is kept.
    file: PathBuf,
}

#[derive(Debug)]
struct Installed {
    known: &'static Known,
    /// The app on macOS, and the program everywhere else.
    program: PathBuf,
}

/// A place in a file, counted from 1.
#[derive(Serialize, Deserialize, TS)]
#[ts(export)]
pub(crate) struct Position {
    file: String,
    line: u32,
    column: u32,
}

impl From<plat_engine::Position> for Position {
    fn from(plat_engine::Position { file, line, column }: plat_engine::Position) -> Position {
        Position { file: file.to_string(), line, column }
    }
}

/// Opens the user's editor at a place in the code. Without a name, that is the first one of
/// [`Editors::names`].
#[tauri::command(async)]
pub(crate) fn open_in_editor(
    position: Position,
    editor: Option<String>,
    current: State<'_, Current>,
    editors: State<'_, Editors>,
) -> Result<(), String> {
    let map = current.map()?;
    let folder = map.folder();
    // Nothing else is ever opened, whatever the window asks for.
    let (file, source) = folder
        .sources
        .get_key_value(position.file.as_str())
        .ok_or_else(|| format!("{} is not on the map", position.file))?;
    // This also makes all separators the same on Windows.
    let path: PathBuf = folder.workspace.path(file).as_std_path().components().collect();
    if !path.is_file() {
        return Err(format!("{file} is not there any more. Refresh the map to see what is"));
    }
    let lang = source.grammar.lang();
    let mut found = editors.best_first(lang).into_iter();
    let found = match editor {
        Some(name) => found.find(|it| it.known.name == name),
        None => found.next(),
    };
    let found = found.ok_or_else(|| {
        let names = KNOWN.map(|known| known.name).join(", ");
        format!("none of the editors that this program can open was found: {names}")
    })?;
    let root = folder.workspace.root().as_std_path();
    found.open(root, &path, position.line, position.column)?;
    editors.remember(lang, found);
    Ok(())
}

impl Editors {
    pub(crate) fn load(file: PathBuf) -> Editors {
        let last = Mutex::new(settings::load(&file));
        Editors { installed: OnceLock::new(), last, file }
    }

    /// The names of the editors on this computer, the best one for a language first.
    pub(crate) fn names(&self, lang: LangId) -> Vec<&'static str> {
        self.best_first(lang).into_iter().map(|it| it.known.name).collect()
    }

    fn best_first(&self, lang: LangId) -> Vec<&Installed> {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let last = last.get(lang.as_str());
        let mut found: Vec<&Installed> = self.installed.get_or_init(installed).iter().collect();
        found.sort_by_key(|Installed { known, .. }| {
            let is_last = last.is_some_and(|last| last == known.name);
            (!is_last, lang == LangId::CSharp && known.family != Family::Rider)
        });
        found
    }

    fn remember(&self, lang: LangId, editor: &Installed) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let name = editor.known.name.to_owned();
        if last.insert(lang.as_str().to_owned(), name.clone()) != Some(name) {
            // The editor is open, and that is what counts. If this fails, the order is another one
            // the next time.
            let _ = settings::save(&self.file, &*last);
        }
    }
}

impl Installed {
    /// Opens a file, and also the folder that it belongs to, unless that is open already.
    fn open(&self, root: &Path, file: &Path, line: u32, column: u32) -> Result<(), String> {
        let arguments = self.known.family.arguments(root, file, line, column);
        let mut command = if cfg!(target_os = "macos") {
            // Without `-n`, an app that is already running would not get the arguments. It starts
            // another one, which hands them over and ends.
            let mut command = Command::new("open");
            command.arg("-na").arg(&self.program).arg("--args");
            command
        } else {
            Command::new(&self.program)
        };
        start(command.args(arguments), Duration::from_secs(2))
            .map_err(|error| format!("{} did not start: {error}", self.known.name))
    }
}

impl Family {
    fn arguments(self, root: &Path, file: &Path, line: u32, column: u32) -> Vec<OsString> {
        if self == Family::Code {
            let mut place = file.as_os_str().to_owned();
            place.push(format!(":{line}:{column}"));
            return vec![root.into(), "--goto".into(), place];
        }
        let project = if self == Family::Rider { solution(root, file) } else { root.into() };
        // Its lines count from 1 and its columns from 0.
        let (line, column) = (line.to_string(), column.saturating_sub(1).to_string());
        // The numbers are for the path that comes next.
        let place = ["--line".into(), line.into(), "--column".into(), column.into(), file.into()];
        [project.into()].into_iter().chain(place).collect()
    }
}

/// What Rider has to open for a file: the solution in the closest folder around it that has one. If
/// there are several, it gets that folder, and asks which one unless one of them is open.
fn solution(root: &Path, file: &Path) -> PathBuf {
    for folder in file.ancestors().skip(1).take_while(|folder| folder.starts_with(root)) {
        let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
        let is_solution = |file: &PathBuf| {
            file.extension().is_some_and(|extension| extension == "sln" || extension == "slnx")
        };
        let mut solutions = files.filter(is_solution);
        match (solutions.next(), solutions.next()) {
            (Some(only), None) => return only,
            (Some(_), Some(_)) => return folder.into(),
            (None, _) => {}
        }
    }
    root.into()
}

/// Starts a program that may go on running for longer than this one, and waits a moment to see if
/// it can.
fn start(command: &mut Command, moment: Duration) -> Result<(), String> {
    let command = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut program = command.spawn().map_err(|error| error.to_string())?;
    let (ended, end) = mpsc::channel();
    thread::spawn(move || ended.send(program.wait()));
    match end.recv_timeout(moment) {
        Ok(Ok(status)) if !status.success() => Err(status.to_string()),
        _ => Ok(()),
    }
}

/// Looks for all editors where the system usually has them.
fn installed() -> Vec<Installed> {
    let home = env::home_dir().unwrap_or_default();
    let find = |known: &Known| {
        if cfg!(target_os = "macos") {
            find_app(&["/Applications".into(), home.join("Applications")], known)
        } else if cfg!(windows) {
            let folder = |name| env::var_os(name).map(PathBuf::from).unwrap_or_default();
            let programs = folder("ProgramFiles");
            let own = folder("LOCALAPPDATA").join("Programs");
            find_program(&[own, programs.join("JetBrains"), programs], known)
        } else {
            let path = env::var_os("PATH").unwrap_or_default();
            let mut folders: Vec<PathBuf> = env::split_paths(&path).collect();
            // JetBrains has an app that installs its editors, and puts their commands here.
            folders.push(home.join(".local/share/JetBrains/Toolbox/scripts"));
            find_command(&folders, known)
        }
    };
    let found = |known| Some(Installed { known, program: find(known)? });
    KNOWN.iter().filter_map(found).collect()
}

/// Finds `Rider.app` or `Rider 2026.1.app`.
fn find_app(folders: &[PathBuf], known: &Known) -> Option<PathBuf> {
    let is_it = |name: &str| {
        let name = name.strip_suffix(".app").and_then(|name| name.strip_prefix(known.app));
        name.is_some_and(|version| version.is_empty() || version.starts_with(' '))
    };
    newest(folders, |folder| folder.file_name()?.to_str().is_some_and(is_it).then(|| folder.into()))
}

/// Finds `Code.exe` in a folder with any name, because that name can contain a version.
fn find_program(folders: &[PathBuf], known: &Known) -> Option<PathBuf> {
    newest(folders, |folder| Some(folder.join(known.program)).filter(|program| program.is_file()))
}

fn find_command(folders: &[PathBuf], known: &Known) -> Option<PathBuf> {
    let programs =
        folders.iter().flat_map(|folder| known.commands.iter().map(|it| folder.join(it)));
    programs.into_iter().find(|program| program.is_file())
}

/// What there is in the first of these folders that has any, in the last one if they are in the
/// order of their names.
fn newest(folders: &[PathBuf], find: impl Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    folders.iter().find_map(|folder| {
        let entries = fs::read_dir(folder).ok()?.flatten();
        entries.filter_map(|entry| find(&entry.path())).max()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with some empty files, which is gone after the test.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str, files: &[&str]) -> Home {
            let home = env::temp_dir().join(format!("plat-editor-{name}-{}", std::process::id()));
            for file in files.iter().map(|file| home.join(file)) {
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "").unwrap();
            }
            Home(home)
        }

        /// The path of a file in there, with `/` between its parts.
        fn name(&self, file: &Path) -> String {
            file.strip_prefix(&self.0).unwrap().to_str().unwrap().replace('\\', "/")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn known(name: &str) -> &'static Known {
        KNOWN.iter().find(|known| known.name == name).unwrap()
    }

    #[test]
    fn editors_are_found_with_or_without_a_version() {
        let home = Home::new(
            "find",
            &[
                "Applications/Rider 2025.3.app/Contents/Info.plist",
                "Applications/Rider 2026.1.app/Contents/Info.plist",
                "Applications/Visual Studio Code.app/Contents/Info.plist",
                "Applications/Cursory.app/Contents/Info.plist",
                "Programs/Microsoft VS Code/Code.exe",
                "JetBrains/JetBrains Rider 2025.3/bin/rider64.exe",
                "JetBrains/JetBrains Rider 2026.1/bin/rider64.exe",
                "JetBrains/Leftovers/log.txt",
                "bin/code",
                "snap/code",
                "snap/intellij-idea-community",
            ],
        );
        let folder = |name| home.0.join(name);
        let show = |program: Option<PathBuf>| program.map(|program| home.name(&program));

        let apps = [folder("missing"), folder("Applications")];
        let app = |name| show(find_app(&apps, known(name)));
        assert_eq!(app("Rider").as_deref(), Some("Applications/Rider 2026.1.app"));
        assert_eq!(
            app("Visual Studio Code").as_deref(),
            Some("Applications/Visual Studio Code.app")
        );
        assert_eq!(app("Cursor"), None);

        let commands = [folder("bin"), folder("snap")];
        let command = |name| show(find_command(&commands, known(name)));
        assert_eq!(command("Visual Studio Code").as_deref(), Some("bin/code"));
        assert_eq!(command("IntelliJ IDEA").as_deref(), Some("snap/intellij-idea-community"));
        assert_eq!(command("Rider"), None);

        // Only Windows can find a program whose path has a backslash in it.
        let programs = [folder("Programs"), folder("JetBrains")];
        let program = |name| show(find_program(&programs, known(name)));
        assert_eq!(
            program("Visual Studio Code").as_deref(),
            Some("Programs/Microsoft VS Code/Code.exe")
        );
        assert_eq!(program("WebStorm"), None);
        if cfg!(windows) {
            let rider = "JetBrains/JetBrains Rider 2026.1/bin/rider64.exe";
            assert_eq!(program("Rider").as_deref(), Some(rider));
        }
    }

    #[test]
    fn editors_get_the_place_the_way_they_count() {
        let home = Home::new(
            "arguments",
            &[
                "web/src/a.ts",
                "back/Shop.sln",
                "back/Api/Order.cs",
                "tools/Old.sln",
                "tools/New.slnx",
                "tools/Run.cs",
            ],
        );
        let arguments = |family: Family, file: &str| -> Vec<String> {
            let arguments = family.arguments(&home.0, &home.0.join(file), 12, 5);
            let show = |argument: OsString| {
                let argument = argument.into_string().unwrap();
                if argument.starts_with(home.0.to_str().unwrap()) {
                    home.name(Path::new(&argument))
                } else {
                    argument
                }
            };
            arguments.into_iter().map(show).collect()
        };
        assert_eq!(
            arguments(Family::Code, "back/Api/Order.cs"),
            ["", "--goto", "back/Api/Order.cs:12:5"]
        );
        let at = |project, file| [project, "--line", "12", "--column", "4", file];
        assert_eq!(arguments(Family::Idea, "back/Api/Order.cs"), at("", "back/Api/Order.cs"));
        assert_eq!(
            arguments(Family::Rider, "back/Api/Order.cs"),
            at("back/Shop.sln", "back/Api/Order.cs")
        );
        assert_eq!(arguments(Family::Rider, "tools/Run.cs"), at("tools", "tools/Run.cs"));
        assert_eq!(arguments(Family::Rider, "web/src/a.ts"), at("", "web/src/a.ts"));
    }

    #[test]
    fn each_language_keeps_the_editor_that_was_used_last() {
        let home = Home::new("last", &["settings/other.json"]);
        let file = home.0.join("settings/editors.json");
        let load = || {
            let editors = Editors::load(file.clone());
            let all = ["Visual Studio Code", "WebStorm", "Rider"].map(known);
            let installed = all.map(|known| Installed { known, program: PathBuf::new() });
            editors.installed.set(installed.into()).unwrap();
            editors
        };
        let editors = load();
        let names =
            |editors: &Editors| [LangId::TypeScript, LangId::CSharp].map(|it| editors.names(it));
        assert_eq!(
            names(&editors),
            [
                ["Visual Studio Code", "WebStorm", "Rider"],
                ["Rider", "Visual Studio Code", "WebStorm"]
            ]
        );
        editors.remember(LangId::TypeScript, editors.best_first(LangId::TypeScript)[1]);
        for editors in [editors, load()] {
            assert_eq!(
                names(&editors),
                [
                    ["WebStorm", "Visual Studio Code", "Rider"],
                    ["Rider", "Visual Studio Code", "WebStorm"]
                ]
            );
        }
    }

    #[test]
    fn programs_that_cannot_start_are_reported() {
        let start = |command: &mut Command| start(command, Duration::from_secs(60));
        assert!(start(&mut Command::new("plat-has-no-such-program")).is_err());
        let git = |argument| start(Command::new("git").arg(argument));
        assert!(git("--version").is_ok());
        assert!(git("no-such-command").unwrap_err().contains('1'));
    }
}

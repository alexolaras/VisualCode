//! The folder on the map.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use camino::{Utf8Path, Utf8PathBuf};
use plat_engine::{Folder, Health, LanguageServer, Live, Map, Wish};
use plat_langs::{VueMapper, roslyn_program, typescript_program};
use plat_model::{LangId, Tile};
use plat_store::{Saved, Store, StoreError};
use plat_syntax::Grammar;
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager as _, State};
use tokio::sync::mpsc;
use ts_rs::TS;

use crate::trust::Trust;

/// The languages the map can show so far. Vue belongs to TypeScript.
const LANGUAGES: [LangId; 2] = [LangId::TypeScript, LangId::CSharp];

/// Messages this large are quick to send, and leave the view time to draw in between.
const MESSAGE: usize = 256 * 1024;

/// The view asks about the map that it shows. By then, there can be a newer one or two.
const KEPT: usize = 4;

/// The folder with the saved maps.
pub(crate) struct Maps(pub(crate) PathBuf);

#[derive(Default)]
pub(crate) struct Current {
    /// Goes up each time a folder is opened.
    opened: AtomicU32,
    project: Mutex<Option<Project>>,
}

/// The work for a folder ends when this is dropped, because nobody can have a wish any more.
struct Project {
    shown: Arc<Mutex<Shown>>,
    wishes: mpsc::UnboundedSender<Wish>,
    root: PathBuf,
}

/// What the view knows about a folder.
#[derive(Default)]
struct Shown {
    /// The last maps, by their version. The newest is at the end.
    maps: VecDeque<(u32, Arc<Map>)>,
    /// How that one is. Finding out takes a moment, and while servers are at work, the view hears
    /// from them many times a second.
    health: Health,
}

/// What can be told about a folder at once.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Opened {
    name: String,
    /// Whether language servers may look at it.
    trusted: bool,
}

/// How things are, sent each time something has changed.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct News {
    /// Goes up with each new map. All of its scopes have been sent before this. The same id can be
    /// another block in the next one.
    version: u32,
    files: usize,
    /// Whether language servers have looked at everything since the last change.
    settled: bool,
    /// Files that they look at first, because of a change.
    doubts: usize,
    /// Only while they look at everything.
    search: Option<Search>,
    /// References in the code, and how many of them lead somewhere we know.
    references: usize,
    resolved: usize,
    /// Why many wires are missing, if they are.
    missing: Vec<String>,
    warnings: Vec<String>,
    /// How many parts of the map have become hard to read.
    untidy: usize,
    /// Whether tidying up can be undone.
    tidied: bool,
}

#[derive(Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Search {
    done: usize,
    of: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Current {
    /// A version of the map, or the newest one without a number. That is also what there is if the
    /// view asks about one that is long gone. It is about to get a newer one, and asks again.
    pub(crate) fn map(&self, version: Option<u32>) -> Result<Arc<Map>, String> {
        let project = lock(&self.project);
        let project = project.as_ref().ok_or("no folder is open")?;
        let Shown { maps, .. } = &*lock(&project.shown);
        let map = maps.iter().find(|(it, _)| Some(*it) == version).or(maps.back());
        map.map(|(_, map)| map.clone()).ok_or_else(|| "there is no map yet".into())
    }

    fn wish(&self, wish: Wish) -> Result<(), String> {
        let project = lock(&self.project);
        let project = project.as_ref().ok_or("no folder is open")?;
        project.wishes.send(wish).map_err(|_| "nobody looks after the map any more".into())
    }
}

/// Loads in the background what reading a folder needs, while the window opens.
pub(crate) fn prepare() {
    for grammar in Grammar::ALL {
        if LANGUAGES.contains(&grammar.lang()) {
            thread::spawn(move || grammar.prepare());
        }
    }
}

/// Reads a folder and shows its blocks, with the wires that are known from the last time. From then
/// on, `on_news` gets every new version of the map, until another folder is opened.
///
/// This runs nothing from the folder unless the user has agreed to that.
#[tauri::command(async)]
pub(crate) fn open_folder(
    path: PathBuf,
    on_news: Channel<InvokeResponseBody>,
    app: AppHandle,
    current: State<'_, Current>,
    maps: State<'_, Maps>,
    trust: State<'_, Trust>,
) -> Result<Opened, String> {
    let opened = current.opened.fetch_add(1, Ordering::SeqCst) + 1;
    // Ends the work for the folder before.
    *lock(&current.project) = None;
    let folder = Folder::read(&path, &LANGUAGES)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let root = folder.workspace.root().to_owned();
    let store = Store::new(&maps.0, root.as_std_path());
    let (saved, store, not_loaded) = match store.load() {
        Ok(saved) => (saved, Some(store), None),
        Err(error) => {
            // Only a damaged file is out of the way.
            let store = matches!(error, StoreError::Damaged(_)).then_some(store);
            let what = format!("The saved map cannot be used, so this is a new one: {error}.");
            (Saved::default(), store, Some(what))
        }
    };
    let resources = app.path().resource_dir().map_err(|error| error.to_string())?;
    let installed = without_prefix(&resources).join("servers");
    let servers = Arc::new(move |folder: &Folder| servers(&installed, folder));
    let wanted = servers(&folder);
    let map = Map::new(folder, wanted, &saved);
    let is_trusted = trust.includes(root.as_std_path());

    let (wishes, granted) = mpsc::unbounded_channel();
    let shown: Arc<Mutex<Shown>> = Arc::default();
    let mut project = lock(&current.project);
    // Reading a large folder takes a moment, and the user may have picked another one since.
    if current.opened.load(Ordering::SeqCst) != opened {
        return Err("another folder was opened".into());
    }
    let root_path = root.as_std_path().to_owned();
    *project = Some(Project { shown: shown.clone(), wishes, root: root_path });
    drop(project);
    let live = Live { map, servers, store, is_trusted };
    tauri::async_runtime::spawn(live.run(granted, move |map, state| {
        let mut shown = lock(&shown);
        if let Some(map) = map {
            shown.add(map.clone());
        }
        let Shown { maps, health } = &*shown;
        let (version, newest) = maps.back().cloned().expect("a map comes first");
        let Health { references, resolved, missing, warnings, .. } = health.clone();
        drop(shown);
        // If the view is gone, nobody needs to know.
        let _ = map.map_or(Ok(()), |map| send(map.tiles(), &on_news));
        let warnings = not_loaded.iter().chain(&state.troubles).cloned().chain(warnings);
        let news = News {
            version,
            files: newest.folder().sources.len(),
            settled: state.is_settled,
            doubts: state.doubts,
            search: state.search.map(|(done, of)| Search { done, of }),
            references,
            resolved,
            missing,
            warnings: warnings.collect(),
            untidy: state.untidy,
            tidied: state.is_tidied,
        };
        if let Ok(news) = serde_json::to_string(&news) {
            let _ = on_news.send(InvokeResponseBody::Json(news));
        }
    }));
    Ok(Opened { name: root.file_name().unwrap_or(root.as_str()).to_owned(), trusted: is_trusted })
}

/// Lets language servers look at the open folder, now and later.
#[tauri::command]
pub(crate) fn trust_folder(
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<(), String> {
    let root = lock(&current.project).as_ref().map(|project| project.root.clone());
    let root = root.ok_or("no folder is open")?;
    trust.add(&root).map_err(|error| format!("cannot remember this: {error}"))?;
    current.wish(Wish::Trust)
}

/// Reads the open folder again and looks up everything, for changes that nobody has noticed.
#[tauri::command]
pub(crate) fn refresh(current: State<'_, Current>) -> Result<(), String> {
    current.wish(Wish::Refresh)
}

/// Arranges the parts of the map anew that have become hard to read.
#[tauri::command]
pub(crate) fn tidy_up(current: State<'_, Current>) -> Result<(), String> {
    current.wish(Wish::TidyUp)
}

/// Puts everything back to where it was before that.
#[tauri::command]
pub(crate) fn undo_tidy_up(current: State<'_, Current>) -> Result<(), String> {
    current.wish(Wish::UndoTidyUp)
}

impl Shown {
    fn add(&mut self, map: Arc<Map>) {
        self.health = map.health();
        let version = self.maps.back().map_or(0, |(version, _)| *version) + 1;
        self.maps.push_back((version, map));
        if self.maps.len() > KEPT {
            self.maps.pop_front();
        }
    }
}

/// The language servers for what is in a folder. They came with the program, and are in the folder
/// `installed`.
fn servers(installed: &Utf8Path, folder: &Folder) -> Vec<LanguageServer> {
    let packages = installed.join("node_modules");
    let has_components = folder.sources.values().any(|source| source.grammar == Grammar::Vue);
    let server = |&lang: &LangId| {
        folder.sources_in(lang).next()?;
        let (program, mapper) = match lang {
            LangId::CSharp => (roslyn_program(&installed.join("roslyn")), None),
            _ => {
                let mapper = has_components.then(|| VueMapper::new(packages.clone()));
                (typescript_program(&packages), mapper)
            }
        };
        let spec = plat_langs::server(lang, program.into());
        Some(LanguageServer { lang, spec, mapper })
    };
    LANGUAGES.iter().filter_map(server).collect()
}

/// Windows marks some paths with `\\?\`. Node.js, which runs one of the servers, cannot use those.
fn without_prefix(path: &Path) -> Utf8PathBuf {
    let path = path.to_string_lossy();
    Utf8Path::new(path.strip_prefix(r"\\?\").unwrap_or(&path)).to_owned()
}

/// Sends a scene in packed form, containers before their contents.
fn send(tiles: &[Tile], on_news: &Channel<InvokeResponseBody>) -> tauri::Result<()> {
    let send = |message: Vec<u8>| on_news.send(InvokeResponseBody::Raw(message));
    let mut message = Vec::with_capacity(MESSAGE);
    for tile in tiles {
        tile.encode(&mut message);
        if message.len() >= MESSAGE {
            send(std::mem::replace(&mut message, Vec::with_capacity(MESSAGE)))?;
        }
    }
    if !message.is_empty() {
        send(message)?;
    }
    Ok(())
}

//! The folder on the map.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use camino::{Utf8Path, Utf8PathBuf};
use plat_engine::{Folder, Health, LanguageServer, Map, Progress};
use plat_langs::{VueMapper, roslyn_program, typescript_program};
use plat_model::{LangId, Tile};
use plat_store::{Saved, Store, StoreError};
use plat_syntax::Grammar;
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager as _, State};
use tokio::sync::watch;
use ts_rs::TS;

use crate::trust::Trust;

/// The languages the map can show so far. Vue belongs to TypeScript.
const LANGUAGES: [LangId; 2] = [LangId::TypeScript, LangId::CSharp];

/// Messages this large are quick to send, and leave the view time to draw in between.
const MESSAGE: usize = 256 * 1024;

/// The folder with the saved maps.
pub(crate) struct Maps(pub(crate) PathBuf);

#[derive(Default)]
pub(crate) struct Current {
    project: Mutex<Option<Project>>,
    /// Goes up when there is no more use for the work that is going on.
    round: watch::Sender<u32>,
}

#[derive(Clone)]
struct Project {
    map: Arc<Map>,
    /// The map before it was tidied up, as long as that was the last thing that happened.
    untidy: Option<Arc<Map>>,
    /// `None` if there is a saved map that could not be loaded. It must not be replaced.
    store: Option<Store>,
    /// Why the map could not be loaded or saved, in whole sentences.
    not_loaded: Option<String>,
    not_saved: Option<String>,
}

/// What can be told about a folder without starting anything.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Opened {
    name: String,
    files: usize,
    /// Whether language servers may look at it.
    trusted: bool,
    missing: Vec<String>,
    warnings: Vec<String>,
    /// `None` if there is something that language servers have not seen yet. Until they have, the
    /// map shows the wires that are known from the last time.
    settled: Option<Settled>,
}

/// How the search for wires is going.
#[derive(Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Search {
    done: usize,
    of: usize,
}

/// What the language servers found out, now or the last time.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Settled {
    /// References in the code, and how many of them lead somewhere we know.
    references: usize,
    resolved: usize,
    /// Why many wires are missing, if they are.
    missing: Vec<String>,
    warnings: Vec<String>,
}

impl Current {
    fn lock(&self) -> MutexGuard<'_, Option<Project>> {
        self.project.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn project(&self) -> Result<Project, String> {
        self.lock().clone().ok_or_else(|| "no folder is open".into())
    }

    pub(crate) fn map(&self) -> Result<Arc<Map>, String> {
        Ok(self.project()?.map)
    }

    /// Ends the work for whatever was shown before.
    fn start_round(&self) -> watch::Receiver<u32> {
        self.round.send_modify(|round| *round += 1);
        self.round.subscribe()
    }
}

impl Project {
    fn settled(&self) -> Settled {
        let Health { references, resolved, missing, mut warnings, .. } = self.map.health();
        warnings.splice(0..0, self.not_loaded.iter().chain(&self.not_saved).cloned());
        Settled { references, resolved, missing, warnings }
    }

    fn save(&mut self) {
        let trouble = self.store.as_ref().and_then(|store| store.save(&self.map.saved()).err());
        self.not_saved = trouble.map(|error| {
            format!("The map could not be saved, so it may look different next time: {error}.")
        });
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

/// Reads a folder and shows its blocks, with the wires that are known from the last time. This
/// runs nothing from the folder.
#[tauri::command(async)]
pub(crate) fn open_folder(
    path: PathBuf,
    on_tiles: Channel<InvokeResponseBody>,
    app: AppHandle,
    current: State<'_, Current>,
    maps: State<'_, Maps>,
    trust: State<'_, Trust>,
) -> Result<Opened, String> {
    let round = current.start_round();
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
    let servers = servers(&app, &folder)?;
    let map = Arc::new(Map::new(folder, servers, &saved));
    send(map.tiles(), &on_tiles)?;
    let project = Project { map: map.clone(), untidy: None, store, not_loaded, not_saved: None };
    let known = project.settled();
    let mut shown = current.lock();
    // Reading a large folder takes a moment, and the user may have picked another one since.
    if !round.has_changed().unwrap_or(true) {
        *shown = Some(project);
    }
    drop(shown);
    Ok(Opened {
        name: root.file_name().unwrap_or(root.as_str()).to_owned(),
        files: map.folder().sources.len(),
        trusted: trust.includes(root.as_std_path()),
        missing: known.missing.clone(),
        warnings: known.warnings.clone(),
        settled: map.outdated().is_empty().then_some(known),
    })
}

/// Remembers that language servers may look at the open folder.
#[tauri::command]
pub(crate) fn trust_folder(
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<(), String> {
    let project = current.project()?;
    let root = project.map.folder().workspace.root().as_std_path();
    trust.add(root).map_err(|error| format!("cannot remember this: {error}"))
}

/// Asks language servers where references lead, and shows the map again with those wires. Only
/// about languages in which something has changed, unless `everything` is set.
///
/// `None` if another folder was opened in the meantime.
#[tauri::command]
pub(crate) async fn draw_wires(
    everything: bool,
    on_progress: Channel<Search>,
    on_tiles: Channel<InvokeResponseBody>,
    app: AppHandle,
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<Option<Settled>, String> {
    let map = current.project()?.map;
    // The view asks the user, but this is the place that counts.
    if !trust.includes(map.folder().workspace.root().as_std_path()) {
        return Err("the folder is not trusted".into());
    }
    let mut round = current.start_round();
    let progress = |progress| {
        if let Progress::Resolved { done, of } = progress {
            // If the view is gone, nobody needs to know.
            let _ = on_progress.send(Search { done, of });
        }
    };
    let langs = if everything { map.langs() } else { map.outdated() };
    let answers = tokio::select! {
        answers = map.search(&langs, progress) => answers,
        // Dropping the search also ends the servers.
        _ = round.changed() => return Ok(None),
    };
    let draw = move || {
        let current = app.state::<Current>();
        let mut project = current.project()?;
        project.map = Arc::new(map.with_answers(&answers));
        project.untidy = None;
        // Checked while nobody else can open a folder, so that this never replaces another one.
        let mut shown = current.lock();
        if round.has_changed().unwrap_or(true) {
            return Ok(None);
        }
        project.save();
        *shown = Some(project.clone());
        drop(shown);
        send(project.map.tiles(), &on_tiles)?;
        Ok(Some(project.settled()))
    };
    tauri::async_runtime::spawn_blocking(draw).await.map_err(|error| error.to_string())?
}

/// How many parts of the map have become hard to read.
#[tauri::command(async)]
pub(crate) fn count_untidy(current: State<'_, Current>) -> Result<usize, String> {
    Ok(current.project()?.map.untidy().len())
}

/// Arranges those parts anew.
#[tauri::command(async)]
pub(crate) fn tidy_up(
    on_tiles: Channel<InvokeResponseBody>,
    current: State<'_, Current>,
) -> Result<(), String> {
    change(&on_tiles, &current, |project| {
        let before = project.map.clone();
        project.map = Arc::new(before.tidied(&before.untidy()));
        project.untidy = Some(before);
    })
}

/// Puts everything back to where it was before that.
#[tauri::command(async)]
pub(crate) fn undo_tidy_up(
    on_tiles: Channel<InvokeResponseBody>,
    current: State<'_, Current>,
) -> Result<(), String> {
    change(&on_tiles, &current, |project| {
        if let Some(before) = project.untidy.take() {
            project.map = before;
        }
    })
}

/// Changes the map of the open folder, saves it and shows it again.
fn change(
    on_tiles: &Channel<InvokeResponseBody>,
    current: &Current,
    change: impl FnOnce(&mut Project),
) -> Result<(), String> {
    let map = {
        let mut project = current.lock();
        let project = project.as_mut().ok_or("no folder is open")?;
        change(project);
        project.save();
        project.map.clone()
    };
    send(map.tiles(), on_tiles)
}

/// The language servers for what is in a folder. They came with the program.
fn servers(app: &AppHandle, folder: &Folder) -> Result<Vec<LanguageServer>, String> {
    let resources = app.path().resource_dir().map_err(|error| error.to_string())?;
    let installed = without_prefix(&resources).join("servers");
    let packages = installed.join("node_modules");
    let mut sources = folder.sources.values();
    let has_components = sources.any(|source| source.grammar == Grammar::Vue);
    let server = |&lang: &LangId| {
        let is_used = folder.sources.values().any(|source| source.grammar.lang() == lang);
        let (program, mapper) = match lang {
            LangId::CSharp => (roslyn_program(&installed.join("roslyn")), None),
            _ => {
                let mapper = has_components.then(|| VueMapper::new(packages.clone()));
                (typescript_program(&packages), mapper)
            }
        };
        let spec = plat_langs::server(lang, program.into());
        is_used.then_some(LanguageServer { lang, spec, mapper })
    };
    Ok(LANGUAGES.iter().filter_map(server).collect())
}

/// Windows marks some paths with `\\?\`. Node.js, which runs one of the servers, cannot use those.
fn without_prefix(path: &Path) -> Utf8PathBuf {
    let path = path.to_string_lossy();
    Utf8Path::new(path.strip_prefix(r"\\?\").unwrap_or(&path)).to_owned()
}

/// Sends a scene in packed form, containers before their contents. An empty message marks the
/// end.
fn send(tiles: &[Tile], on_tiles: &Channel<InvokeResponseBody>) -> Result<(), String> {
    let send = |message: Vec<u8>| {
        on_tiles.send(InvokeResponseBody::Raw(message)).map_err(|error| error.to_string())
    };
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
    send(Vec::new())
}

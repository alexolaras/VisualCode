//! The folder on the map.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use camino::{Utf8Path, Utf8PathBuf};
use plat_engine::{Folder, Graph, Health, LanguageServer, Progress, Wires};
use plat_langs::{VueMapper, roslyn_program, typescript_program};
use plat_model::{LangId, Tile};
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

#[derive(Default)]
pub(crate) struct Current {
    project: Mutex<Option<Arc<Project>>>,
    /// Goes up when there is no more use for the work that is going on.
    round: watch::Sender<u32>,
}

struct Project {
    folder: Folder,
    graph: Graph,
}

/// What can be told about a folder from its files alone.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Opened {
    name: String,
    files: usize,
    /// Whether language servers may look at it.
    trusted: bool,
    warnings: Vec<String>,
}

/// How the search for wires is going.
#[derive(Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Search {
    done: usize,
    of: usize,
}

/// What the language servers found out.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Settled {
    /// References in the code, and how many of them lead somewhere we know.
    references: usize,
    resolved: usize,
    warnings: Vec<String>,
}

impl Current {
    fn project(&self) -> Result<Arc<Project>, String> {
        let project = self.project.lock().unwrap_or_else(PoisonError::into_inner);
        project.clone().ok_or_else(|| "no folder is open".into())
    }

    /// Ends the work for whatever was shown before.
    fn start_round(&self) -> watch::Receiver<u32> {
        self.round.send_modify(|round| *round += 1);
        self.round.subscribe()
    }
}

/// Reads a folder and shows its blocks. This runs nothing from the folder.
#[tauri::command(async)]
pub(crate) fn open_folder(
    path: PathBuf,
    on_tiles: Channel<InvokeResponseBody>,
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<Opened, String> {
    current.start_round();
    let folder = Folder::read(&path, &LANGUAGES)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let graph = Graph::new(&folder);
    let root = folder.workspace.root();
    let opened = Opened {
        name: root.file_name().unwrap_or(root.as_str()).to_owned(),
        files: folder.sources.len(),
        trusted: trust.includes(root.as_std_path()),
        warnings: Health::check(&folder, None).warnings,
    };
    send(plat_engine::scene(&graph, &Wires::new()), &on_tiles)?;
    let mut project = current.project.lock().unwrap_or_else(PoisonError::into_inner);
    *project = Some(Arc::new(Project { folder, graph }));
    Ok(opened)
}

/// Remembers that language servers may look at the open folder.
#[tauri::command]
pub(crate) fn trust_folder(
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<(), String> {
    let project = current.project()?;
    let root = project.folder.workspace.root().as_std_path();
    trust.add(root).map_err(|error| format!("cannot remember this: {error}"))
}

/// Asks language servers where all references lead, and shows the map again with wires.
/// `None` if another folder was opened in the meantime.
#[tauri::command]
pub(crate) async fn draw_wires(
    on_progress: Channel<Search>,
    on_tiles: Channel<InvokeResponseBody>,
    app: AppHandle,
    current: State<'_, Current>,
    trust: State<'_, Trust>,
) -> Result<Option<Settled>, String> {
    let project = current.project()?;
    // The view asks the user, but this is the place that counts.
    if !trust.includes(project.folder.workspace.root().as_std_path()) {
        return Err("the folder is not trusted".into());
    }
    let mut round = current.start_round();
    let servers = servers(&app, &project.folder)?;
    let progress = |progress| {
        if let Progress::Resolved { done, of } = progress {
            // If the view is gone, nobody needs to know.
            let _ = on_progress.send(Search { done, of });
        }
    };
    let answers = tokio::select! {
        answers = plat_engine::resolve(&project.folder, &servers, progress) => answers,
        // Dropping the search also ends the servers.
        _ = round.changed() => return Ok(None),
    };
    let draw = move || {
        let Project { folder, graph } = &*project;
        let references = plat_engine::references(folder, graph, &answers);
        send(plat_engine::scene(graph, &plat_engine::wires(graph, &references)), &on_tiles)?;
        let Health { references, resolved, warnings, .. } = Health::check(folder, Some(&answers));
        Ok(Some(Settled { references, resolved, warnings }))
    };
    tauri::async_runtime::spawn_blocking(draw).await.map_err(|error| error.to_string())?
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
fn send(tiles: Vec<Tile>, on_tiles: &Channel<InvokeResponseBody>) -> Result<(), String> {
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

//! The desktop window. It is thin on purpose: it shows what the engine finds out.

// Without this, Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod editor;
mod frame_check;
mod lookup;
mod project;
mod settings;
mod trust;

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_dialog::DialogExt as _;
use ts_rs::TS;

use crate::editor::Editors;
use crate::project::{Current, Maps};
use crate::trust::Trust;

/// How the program was started.
#[derive(Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
struct Launch {
    /// The folder to open first.
    folder: Option<String>,
    /// Measure frame times, report them and quit.
    check_frames: bool,
    /// Trust the folder, but only this time.
    #[serde(skip)]
    trust: bool,
    /// Keep maps and settings here instead of in the user's own folders.
    #[serde(skip)]
    data: Option<PathBuf>,
}

impl Launch {
    fn new(mut arguments: impl Iterator<Item = String>) -> Launch {
        let mut launch = Launch::default();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--check-frames" => launch.check_frames = true,
                "--trust" => launch.trust = true,
                "--data" => launch.data = arguments.next().map(PathBuf::from),
                _ => launch.folder = Some(argument),
            }
        }
        launch
    }
}

#[tauri::command]
fn launch(launch: State<'_, Launch>) -> Launch {
    launch.inner().clone()
}

/// Lets the user pick a folder. `None` if they changed their mind.
#[tauri::command(async)]
fn choose_folder(app: AppHandle) -> Option<PathBuf> {
    app.dialog().file().blocking_pick_folder()?.into_path().ok()
}

fn main() {
    let started = Launch::new(std::env::args().skip(1));
    project::prepare();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let (settings, data) = match &started.data {
                Some(folder) => (folder.clone(), folder.clone()),
                None => (app.path().app_config_dir()?, app.path().app_local_data_dir()?),
            };
            let trusted = settings.join("trusted-folders.json");
            let this_time = started.folder.as_ref().filter(|_| started.trust);
            app.manage(Trust::load(trusted, this_time.map(PathBuf::from)));
            app.manage(Editors::load(settings.join("editors.json")));
            app.manage(Maps(data.join("maps")));
            app.manage(Current::default());
            if started.check_frames
                && let Some(window) = app.get_webview_window("main")
            {
                // macOS does not draw windows that nobody can see.
                window.set_always_on_top(true)?;
                window.set_focus()?;
            }
            app.manage(started);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            launch,
            choose_folder,
            project::open_folder,
            project::trust_folder,
            project::draw_wires,
            project::count_untidy,
            project::tidy_up,
            project::undo_tidy_up,
            lookup::find_blocks,
            lookup::look_at,
            lookup::trace,
            lookup::read_code,
            editor::open_in_editor,
            frame_check::finish_frame_check,
        ])
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}

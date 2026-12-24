//! The desktop window. It is thin on purpose: it shows what the engine finds out.

// Without this, Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod frame_check;
mod project;
mod trust;

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_dialog::DialogExt as _;
use ts_rs::TS;

use crate::project::Current;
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
}

impl Launch {
    fn new(arguments: impl Iterator<Item = String>) -> Launch {
        let mut launch = Launch::default();
        for argument in arguments {
            match argument.as_str() {
                "--check-frames" => launch.check_frames = true,
                "--trust" => launch.trust = true,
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
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let trusted = app.path().app_config_dir()?.join("trusted-folders.json");
            let this_time = started.folder.as_ref().filter(|_| started.trust);
            app.manage(Trust::load(trusted, this_time.map(PathBuf::from)));
            app.manage(Current::default());
            app.manage(started);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            launch,
            choose_folder,
            project::open_folder,
            project::trust_folder,
            project::draw_wires,
            frame_check::finish_frame_check,
        ])
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}

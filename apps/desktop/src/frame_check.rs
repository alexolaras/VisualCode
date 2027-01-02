//! Reports how evenly the window draws, for `cargo xtask frames`.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use ts_rs::TS;

/// What the frame check measured. Times are in milliseconds.
#[derive(Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct FrameReport {
    blocks: u32,
    wires: u32,
    /// From opening the folder until its blocks were on the screen.
    blocks_ms: f64,
    /// The same for its wires.
    wires_ms: f64,
    views: Vec<ViewReport>,
    renderer: String,
    canvas: String,
}

/// Frame times while the camera moves over one part of the map.
#[derive(Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
struct ViewReport {
    name: String,
    frames: u32,
    /// The time between two frames, for the median and the slowest frames.
    median_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    worst_ms: f64,
    /// The part of it that our own code needs.
    work_p95_ms: f64,
}

#[tauri::command]
#[allow(clippy::print_stdout)]
pub(crate) fn finish_frame_check(app: AppHandle, report: FrameReport) -> Result<(), String> {
    println!("{}", serde_json::to_string(&report).map_err(|error| error.to_string())?);
    app.exit(0);
    Ok(())
}

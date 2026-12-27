//! Opens the real window and measures how evenly it draws, and how fast it opens a folder again.

use std::fs;
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use serde_json::Value;

use crate::corpus::REPOS;
use crate::tools::{npm, run as run_program, servers};

/// A frame that takes longer came too late for a display with sixty frames a second.
///
/// They should take 16.7 ms, but the clock of macOS's web view only has whole milliseconds, so
/// frames that are on time can seem to take 18. One that was left out takes 25 or more.
const LATE_MS: f64 = 20.0;

/// How long it may take until a map that was saved is there again, with its wires.
const REOPEN_MS: f64 = 1000.0;

/// The repository to look at.
const ON_THE_MAP: &str = "excalidraw";

pub fn run() -> Result<()> {
    let repo = REPOS.iter().find(|repo| repo.name == ON_THE_MAP).context("no such repository")?;
    ensure!(repo.path().exists(), "run `cargo xtask corpus` first");
    servers()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    println!("building the window");
    run_program(npm().current_dir(root.join("ui")).args(["run", "build"]))?;
    // The feature puts the built UI into the program instead of asking the development server.
    let build =
        ["build", "--release", "--package", "plat-desktop", "--features", "tauri/custom-protocol"];
    run_program(Command::new("cargo").current_dir(&root).args(build))?;

    println!("measuring, please leave the window open");
    let program =
        root.join("target/release/plat-desktop").with_extension(std::env::consts::EXE_EXTENSION);
    // Apart from the maps of whoever runs this, and empty, so that the first one is a new map.
    let data = root.join("target/frames");
    if data.exists() {
        fs::remove_dir_all(&data)?;
    }
    let report = measure(&program, &repo.path(), &data)?;

    let number = |value: &Value, name: &str| {
        value[name].as_f64().with_context(|| format!("no {name} in the report"))
    };
    println!(
        "{ON_THE_MAP}: {} blocks after {:.1} s, {} wires after {:.1} s",
        report["blocks"],
        number(&report, "blocksMs")? / 1000.0,
        report["wires"],
        number(&report, "wiresMs")? / 1000.0,
    );
    println!(
        "{} at {}",
        report["renderer"].as_str().unwrap_or("?"),
        report["canvas"].as_str().unwrap_or("?")
    );
    println!(
        "{:<12}{:>8}{:>10}{:>10}{:>10}{:>10}{:>12}",
        "", "frames", "median", "95%", "99%", "worst", "own work"
    );
    let mut slow = Vec::new();
    for view in report["views"].as_array().context("no views in the report")? {
        let name = view["name"].as_str().unwrap_or("?");
        let p95 = number(view, "p95Ms")?;
        println!(
            "{name:<12}{:>8}{:>10.1}{p95:>10.1}{:>10.1}{:>10.1}{:>12.1}",
            view["frames"],
            number(view, "medianMs")?,
            number(view, "p99Ms")?,
            number(view, "worstMs")?,
            number(view, "workP95Ms")?,
        );
        if p95 > LATE_MS {
            slow.push(name);
        }
    }
    ensure!(slow.is_empty(), "more than 5% of frames came late: {}", slow.join(", "));
    let again = measure(&program, &repo.path(), &data)?;
    let reopened = number(&again, "wiresMs")?;
    println!("opened again, with {} wires after {:.2} s", again["wires"], reopened / 1000.0);
    ensure!(again["wires"] == report["wires"], "some wires were lost");
    ensure!(reopened <= REOPEN_MS, "this should take at most {:.0} s", REOPEN_MS / 1000.0);
    println!("pass");
    Ok(())
}

fn measure(program: &Path, folder: &Path, data: &Path) -> Result<Value> {
    let mut window = Command::new(program)
        .args(["--check-frames", "--trust", "--data"])
        .args([data, folder])
        // Chromium slows down windows that are covered by others.
        .env(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "--disable-features=CalculateNativeWinOcclusion --disable-renderer-backgrounding",
        )
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot run {}", program.display()))?;
    let deadline = Instant::now() + Duration::from_secs(120);
    while window.try_wait()?.is_none() {
        if Instant::now() > deadline {
            window.kill()?;
            anyhow::bail!(
                "the window did not report within two minutes. It only draws while it can be seen, \
                 so no other app may be in full screen"
            );
        }
        sleep(Duration::from_millis(100));
    }
    let mut output = String::new();
    window.stdout.take().context("the output is piped")?.read_to_string(&mut output)?;
    serde_json::from_str(&output).with_context(|| format!("not a report: {output:?}"))
}

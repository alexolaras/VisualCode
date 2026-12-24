//! The programs we use and compare with, at fixed versions, under `.corpus/tools`.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use camino::Utf8PathBuf;

pub const SCIP_TYPESCRIPT: &str = "@sourcegraph/scip-typescript@0.6.2";
/// The latest that Vue has released. It needs an older TypeScript.
pub const VUE_TOOLS: [&str; 2] = ["@vue/typescript-plugin@3.4.4", "typescript@6.0.3"];
pub const ROSLYN: &str = "roslyn-language-server@5.13.0-1.26514.10";
pub const SCIP_DOTNET: &str = "scip-dotnet@0.2.16";

pub fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name(".corpus")
}

/// Splits `name@version`, where the name may start with an `@` of its own.
pub fn name_and_version(package: &str) -> (&str, &str) {
    package.rsplit_once('@').unwrap_or((package, ""))
}

/// Where a package is installed, separate for each version.
fn folder(package: &str) -> PathBuf {
    corpus().join("tools").join(package.replace('/', "+"))
}

pub fn node_modules(package: &str) -> PathBuf {
    folder(package).join("node_modules")
}

/// On Windows, npm is a script and has to be called by its full name.
pub fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

/// Installs packages side by side, in a folder named after the first.
pub fn install_npm(packages: &[&str]) -> Result<()> {
    if node_modules(packages[0]).exists() {
        return Ok(());
    }
    println!("installing {}", packages.join(" and "));
    let into = folder(packages[0]);
    fs::create_dir_all(&into)?;
    let options = ["--ignore-scripts", "--no-audit", "--no-fund", "--loglevel=error"];
    run(npm().current_dir(into).arg("install").args(packages).args(options))
}

/// Keeps its packages here instead of in the user's own cache.
pub fn dotnet() -> Command {
    let mut command = Command::new("dotnet");
    command.env("NUGET_PACKAGES", corpus().join("nuget"));
    command.envs([("DOTNET_CLI_TELEMETRY_OPTOUT", "1"), ("DOTNET_NOLOGO", "1")]);
    command
}

pub fn dotnet_tool(package: &str) -> PathBuf {
    let name = name_and_version(package).0;
    // Tools that are not .NET code themselves get a script on Windows.
    let script = folder(package).join(name).with_extension("cmd");
    if script.exists() {
        return script;
    }
    folder(package).join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

pub fn install_dotnet_tool(package: &str) -> Result<()> {
    if dotnet_tool(package).exists() {
        return Ok(());
    }
    println!("installing {package}");
    let (name, version) = name_and_version(package);
    let mut command = dotnet();
    command.args(["tool", "install", name, "--version", version, "--tool-path"]);
    run(command.arg(folder(package)))
}

/// The one that belongs to the pinned toolchain.
pub fn rust_analyzer() -> Result<PathBuf> {
    let output = Command::new("rustup")
        .args(["which", "rust-analyzer"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .context("cannot run rustup")?;
    ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    Ok(String::from_utf8(output.stdout)?.trim().into())
}

/// The packages with the language servers that the window brings along. We check those, not some
/// other version.
pub fn servers() -> Result<Utf8PathBuf> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("servers");
    let packages = folder.join("node_modules");
    if !packages.exists() {
        println!("installing the language servers");
        run(npm().current_dir(folder).args(["ci", "--ignore-scripts", "--loglevel=error"]))?;
    }
    Ok(packages.try_into()?)
}

/// Runs a program and shows what it printed only if it fails.
pub fn run(command: &mut Command) -> Result<()> {
    let program =
        Path::new(command.get_program()).file_name().map(OsStr::to_owned).unwrap_or_default();
    let output = command.output().with_context(|| format!("cannot run {}", program.display()))?;
    ensure!(
        output.status.success(),
        "{} failed with {}\n{}{}",
        program.display(),
        output.status,
        // .NET reports errors on stdout.
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    Ok(())
}

//! The programs we use and compare with, at fixed versions, under `.corpus/tools`.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use plat_langs::roslyn_program;

pub const SCIP_TYPESCRIPT: &str = "@sourcegraph/scip-typescript@0.6.2";
/// The latest that Vue has released. It needs an older TypeScript.
pub const VUE_TOOLS: [&str; 2] = ["@vue/typescript-plugin@3.4.4", "typescript@6.0.3"];
const ROSLYN: &str = "roslyn-language-server@5.13.0-1.26514.10";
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

/// The folder with the language servers that the window brings along. We check those, not some
/// other version. Installs what is missing or out of date.
pub fn servers() -> Result<Utf8PathBuf> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("servers");
    let wanted = fs::metadata(folder.join("package-lock.json"))?.modified()?;
    let installed = fs::metadata(folder.join("node_modules/.package-lock.json"));
    if !installed.and_then(|installed| installed.modified()).is_ok_and(|at| at >= wanted) {
        println!("installing the servers for TypeScript and Vue");
        run(npm().current_dir(&folder).args(["ci", "--ignore-scripts", "--loglevel=error"]))?;
    }
    let roslyn = folder.join("roslyn");
    if fs::read_to_string(roslyn.join(VERSION)).ok().as_deref() != Some(ROSLYN) {
        println!("installing the server for C#");
        unpack_roslyn(&roslyn).context("cannot install the server for C#, see README.md")?;
        fs::copy(folder.join("roslyn-license.txt"), roslyn.join("LICENSE.txt"))?;
        // Last, so that nobody takes half of it for the whole.
        fs::write(roslyn.join(VERSION), ROSLYN)?;
    }
    Ok(folder.try_into()?)
}

/// Says which version of a server is in its folder.
const VERSION: &str = "version.txt";

/// Puts the files of the C# server directly into a folder.
///
/// `dotnet tool` hides them so deep that Windows cannot start the part for .NET Framework projects:
/// its path has more than 260 characters.
fn unpack_roslyn(into: &Path) -> Result<()> {
    install_dotnet_tool(ROSLYN)?;
    let store = folder(ROSLYN).join(".store");
    let program = roslyn_program(Utf8Path::new(""));
    let from = find(&store, program.as_str())?.context("the package has no server in it")?;
    if into.exists() {
        fs::remove_dir_all(into)?;
    }
    copy(&from, into)?;
    let notices = find(&store, NOTICES)?.context("the package has no notices in it")?;
    fs::copy(notices.join(NOTICES), into.join(NOTICES))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(into.join(program), fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

const NOTICES: &str = "ThirdPartyNotices.rtf";

/// The folder that directly holds a file with this name.
fn find(folder: &Path, name: &str) -> Result<Option<PathBuf>> {
    if folder.join(name).is_file() {
        return Ok(Some(folder.to_owned()));
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(found) = find(&entry.path(), name)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Copies a folder, except for translations. We recognise problems by their English text, so the
/// server must not speak another language.
fn copy(from: &Path, into: &Path) -> Result<()> {
    fs::create_dir_all(into)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = into.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            // The server makes this one itself when it runs.
            if entry.file_name() != "cache" {
                copy(&entry.path(), &target)?;
            }
        } else if !entry.file_name().to_string_lossy().ends_with(".resources.dll") {
            fs::copy(entry.path(), target)?;
        }
    }
    // Fails if there is something in it, and that is fine.
    let _ = fs::remove_dir(into);
    Ok(())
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

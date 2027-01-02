//! C# through Roslyn's language server.

use std::collections::{BTreeMap, HashSet};
use std::env::consts::EXE_SUFFIX;
use std::path::PathBuf;
use std::{env, fs};

use camino::{Utf8Path, Utf8PathBuf};
use plat_lsp::{Client, Readiness, RelPath, Settings};
use plat_model::RefKind;
use serde_json::json;

const FAILED: &str = "Error while loading ";
const LACKING: &str = " has unresolved dependencies";

pub(crate) fn settings() -> Settings {
    Settings {
        configuration: json!({
            // Looking at code must not download packages. What is missing then is reported as a
            // problem.
            "projects.dotnet_enable_automatic_restore": false,
            // For anything outside the workspace, its name is enough.
            "navigation.dotnet_navigate_to_decompiled_sources": false,
            "navigation.dotnet_navigate_to_source_link_and_embedded_sources": false,
            "csharp|background_analysis.dotnet_compiler_diagnostics_scope": "none",
            "csharp|background_analysis.dotnet_analyzer_diagnostics_scope": "none",
        }),
        readiness: Readiness::WhenNotified {
            method: "workspace/projectInitializationComplete",
            problems: &[FAILED, LACKING],
        },
        ..Settings::default()
    }
}

/// The server in a folder that holds its files.
///
/// Its package also has a program with a shorter name, but that one only starts this one and
/// passes everything on.
pub fn roslyn_program(folder: &Utf8Path) -> Utf8PathBuf {
    folder.join(format!("Microsoft.CodeAnalysis.LanguageServer{EXE_SUFFIX}"))
}

/// Files that apply to all projects in the folder they are in, however deep inside.
pub const BUILD_FILES: [&str; 5] = [
    "Directory.Build.props",
    "Directory.Build.targets",
    "Directory.Packages.props",
    "global.json",
    "nuget.config",
];

/// Whether a file has a say in how C# projects are built, without being one itself.
pub fn is_build_file(name: &str) -> bool {
    BUILD_FILES.iter().chain(&["packages.config"]).any(|other| name.eq_ignore_ascii_case(other))
        || name.ends_with(".props")
        || name.ends_with(".targets")
}

/// The versions of the .NET SDK on this computer. Without the right one, projects do not load.
pub(crate) fn sdks() -> Vec<String> {
    let path = env::var_os("PATH").unwrap_or_default();
    // On Linux, the one on the path is often a link to the real one.
    let real = |folder: PathBuf| fs::canonicalize(folder.join(format!("dotnet{EXE_SUFFIX}"))).ok();
    let on_path = env::split_paths(&path).find_map(real);
    let on_path = on_path.and_then(|program| Some(program.parent()?.to_owned()));
    let homes = env::var_os("DOTNET_ROOT").map(PathBuf::from).into_iter().chain(on_path);
    let inside = homes.filter_map(|home| fs::read_dir(home.join("sdk")).ok()).flatten().flatten();
    let mut sdks: Vec<String> =
        inside.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    sdks.sort_unstable();
    sdks.dedup();
    sdks
}

/// Has the server load these projects.
///
/// It can also look for them itself, but then it stops at the solution in the workspace if there
/// is one, and says nothing about projects that are not part of it.
pub(crate) fn open_projects<'a>(client: &Client, projects: impl IntoIterator<Item = &'a RelPath>) {
    let projects: Vec<String> =
        projects.into_iter().map(|project| client.workspace().uri(project)).collect();
    client.tell("project/open", json!({ "projects": projects }));
}

pub(crate) fn may_lead_inside(kind: RefKind, token: &str, names: &HashSet<&str>) -> bool {
    // These stand for a name that is not written there.
    matches!(token, "new" | "base" | "this")
        || names.contains(token)
        // `[Table]` is short for `[TableAttribute]`.
        || kind == RefKind::Decorate && names.contains(format!("{token}Attribute").as_str())
}

/// Sums up what the server has said about each project.
pub(crate) fn explain(problems: &[String]) -> Vec<String> {
    let mut failed: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut lacking = Vec::new();
    for problem in problems {
        if let Some(project) = problem.strip_suffix(LACKING) {
            lacking.push(name(project));
        } else if let Some((project, details)) =
            problem.strip_prefix(FAILED).and_then(|rest| rest.split_once(".csproj: "))
        {
            failed.entry(reason(details)).or_default().push(name(project));
        }
    }
    // The server loads several at once, so the order in which it reports them varies.
    lacking.sort_unstable();
    failed.values_mut().for_each(|projects| projects.sort_unstable());
    let failed = failed.iter().map(|(reason, projects)| {
        format!("{} could not be loaded, so wires are missing: {reason}.", all(projects))
    });
    let lacking = (!lacking.is_empty()).then(|| {
        let projects = all(&lacking);
        format!(
            "Packages of {projects} are not installed, so wires may be missing. Run `dotnet restore`."
        )
    });
    failed.chain(lacking).collect()
}

/// `C:\Shop\Core\Core.csproj` becomes `Core`.
fn name(project: &str) -> &str {
    let file = project.rsplit(['/', '\\']).next().unwrap_or(project);
    file.strip_suffix(".csproj").unwrap_or(file)
}

fn all(projects: &[&str]) -> String {
    match projects {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, _] => format!("{first} and one other project"),
        [first, others @ ..] => format!("{first} and {} other projects", others.len()),
    }
}

/// The part of an error that helps the user.
fn reason(details: &str) -> String {
    if details.contains("No .NET SDKs were found") {
        return "there is no .NET SDK on this computer".into();
    }
    if details.contains("A compatible .NET SDK was not found")
        && let Some((_, version)) = details.split_once("Requested SDK version: ")
        && let Some(version) = version.split_whitespace().next()
    {
        return format!("`global.json` asks for the .NET SDK {version}, which is not installed");
    }
    let line = details.lines().next().unwrap_or_default();
    line.trim_start_matches("Exception thrown: ").trim_end_matches(['.', ' ']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the server really says, shortened.
    #[test]
    fn problems_become_sentences_that_say_what_to_do() {
        let sdk = "Exception thrown: Microsoft.CodeAnalysis.MSBuild.RemoteInvocationException: An \
                   exception was thrown: Error code: -2147450725\nDetailed error: A compatible \
                   .NET SDK was not found.\n\nRequested SDK version: 8.0.100\nglobal.json file: \
                   C:\\Shop\\global.json\n";
        let none = "Exception thrown: Detailed error: No .NET SDKs were found.\n\nDownload a .NET";
        let broken = "The project file could not be loaded. The start tag does not match.";
        let mut problems = [
            format!("Error while loading C:\\Shop\\Core\\Core.csproj: {sdk}"),
            format!("Error while loading C:\\Shop\\App\\App.csproj: {sdk}"),
            format!("Error while loading /shop/Tool.csproj: {none}"),
            format!("Error while loading /shop/Old.csproj: {broken}"),
            "Project C:\\Shop\\Web\\Web.csproj has unresolved dependencies".into(),
            "Project C:\\Shop\\Jobs\\Jobs.csproj has unresolved dependencies".into(),
            "Project C:\\Shop\\Tests\\Tests.csproj has unresolved dependencies".into(),
        ];
        let expected = [
            "Old could not be loaded, so wires are missing: The project file could not be loaded. \
             The start tag does not match.",
            "App and one other project could not be loaded, so wires are missing: `global.json` \
             asks for the .NET SDK 8.0.100, which is not installed.",
            "Tool could not be loaded, so wires are missing: there is no .NET SDK on this computer.",
            "Packages of Jobs and 2 other projects are not installed, so wires may be missing. Run \
             `dotnet restore`.",
        ];
        assert_eq!(explain(&problems), expected);
        problems.reverse();
        assert_eq!(explain(&problems), expected, "the order says nothing");
    }
}

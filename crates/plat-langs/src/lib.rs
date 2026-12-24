//! What is specific to each language: which server to run, and how.
//!
//! Language servers run code from the workspace they look at. Never start one
//! in a workspace the user has not trusted.

mod csharp;
mod vue;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use camino::{Utf8Path, Utf8PathBuf};
use futures_util::future::try_join_all;
use plat_lsp::{Change, Client, Failure, Readiness, RelPath, ServerSpec, Settings};
use plat_model::{LangId, NodeKind, RefKind};
use plat_syntax::Decl;
use serde::Deserialize;
use serde_json::json;

pub use csharp::{BUILD_FILES, is_build_file, roslyn_program};
pub use vue::{VueMapper, is_tsconfig};

/// How to run the server for a language, given its executable.
pub fn server(lang: LangId, program: PathBuf) -> ServerSpec {
    let (args, settings): (&[&str], _) = match lang {
        LangId::Rust => (&[], rust()),
        LangId::TypeScript => (&["--lsp", "--stdio"], typescript()),
        LangId::Python => {
            (&["server"], Settings { configuration: json!({ "ty": {} }), ..Settings::default() })
        }
        LangId::CSharp => (&["--stdio", "--telemetryLevel", "off"], csharp::settings()),
    };
    ServerSpec { program, args: args.iter().map(Into::into).collect(), env: vec![], settings }
}

fn rust() -> Settings {
    let options = json!({
        "cargo": {
            "buildScripts": { "enable": false },
            // Never make the user's own `cargo build` wait for a lock.
            "targetDir": true,
        },
        "procMacro": { "enable": false },
        "checkOnSave": false,
    });
    Settings {
        configuration: json!({ "rust-analyzer": options }),
        options,
        readiness: Readiness::WhenQuiescent,
        ..Settings::default()
    }
}

fn typescript() -> Settings {
    Settings {
        // We never ask for errors and warnings in the code.
        options: json!({ "disablePushDiagnostics": true }),
        configuration: json!({
            // For plain JavaScript, it would have npm install type packages in the background. That
            // tells the registry what the project depends on, and nobody agreed to that.
            "js/ts": { "tsserver": { "automaticTypeAcquisition": { "enabled": false } } },
        }),
        ..Settings::default()
    }
}

/// What a server's answers depend on besides the workspace and its settings: its version, and what
/// is installed on this computer.
pub fn environment(lang: LangId, program: &Path) -> Vec<String> {
    let read = |file: Option<PathBuf>| file.and_then(|file| fs::read_to_string(file).ok());
    match lang {
        LangId::TypeScript => {
            let package = program.parent().and_then(Path::parent);
            Vec::from_iter(read(package.map(|package| package.join("package.json"))))
        }
        LangId::CSharp => {
            let version = read(Some(program.with_extension("deps.json")));
            version.into_iter().chain(csharp::sdks()).collect()
        }
        LangId::Rust | LangId::Python => vec![],
    }
}

/// Shows a server the files of its workspace, as they are on disk. For C#, also the project files
/// that say how they belong together.
///
/// Later versions of a file are up to the caller, as [`Change::Text`].
pub async fn introduce(
    client: &Client,
    lang: LangId,
    files: &[(&RelPath, &str)],
    projects: &[&RelPath],
) -> Result<(), Failure> {
    let on_disk = |&(file, text): &(&RelPath, &str)| match lang {
        // It answers only about files it was sent.
        LangId::Python => as_text(file, text),
        _ => Change::Disk { file: file.clone(), text: text.to_owned() },
    };
    let changes: Vec<Change> = files.iter().map(on_disk).collect();
    client.sync(changes).await;
    if lang == LangId::CSharp {
        csharp::open_projects(client, projects);
    }
    if lang == LangId::TypeScript {
        let configured = files.iter().map(|(file, _)| has_config(client, file));
        let configured = try_join_all(configured.collect::<Vec<_>>()).await?;
        let strays = files.iter().zip(configured).filter(|(_, configured)| !configured);
        let strays: Vec<Change> = strays.map(|((file, text), _)| as_text(file, text)).collect();
        client.sync(strays).await;
    }
    Ok(())
}

/// Whether something in the workspace can be meant by `token`, given all names in it.
///
/// Servers can be slow to look up what is in a library. Where a name says enough, this saves the
/// question.
pub fn may_lead_inside(lang: LangId, kind: RefKind, token: &str, names: &HashSet<&str>) -> bool {
    lang != LangId::CSharp || csharp::may_lead_inside(kind, token, names)
}

/// Why a language has no wires, or only those of an earlier search. In whole sentences.
pub fn explain_failure(lang: LangId, error: &str, has_earlier: bool) -> String {
    let what = if has_earlier {
        format!("The wires for {} may be out of date", lang.title())
    } else {
        format!("There are no wires for {}", lang.title())
    };
    if lang == LangId::CSharp && error.contains("You must install") {
        return format!(
            "{what}: its language server needs the .NET 10 runtime, which is not installed. You \
             can get it from https://dotnet.microsoft.com/download."
        );
    }
    format!("{what}: {error}.")
}

/// What the user should know about the problems that a server has reported, in whole sentences.
pub fn explain(lang: LangId, problems: &[String]) -> Vec<String> {
    match lang {
        LangId::CSharp => csharp::explain(problems),
        _ => {
            let sentence = |problem| format!("The language server for {}: {problem}", lang.title());
            problems.iter().map(sentence).collect()
        }
    }
}

fn as_text(file: &RelPath, text: &str) -> Change {
    Change::Text { file: file.clone(), language: language_id(file.as_str()), text: text.to_owned() }
}

/// Whether a `tsconfig.json` covers the file.
///
/// The server reads such files by itself, and then answers two to four times faster than if we
/// send them. But it has to be sent all others: asked about one that it only knows from disk, it
/// makes up a project for that one file, which takes long and misses targets in other files.
async fn has_config(client: &Client, file: &RelPath) -> Result<bool, Failure> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProjectInfo {
        config_file_path: String,
    }
    let document = json!({ "textDocument": { "uri": client.workspace().uri(file) } });
    let info: ProjectInfo = client.ask("custom/projectInfo", document).await?;
    Ok(!info.config_file_path.is_empty())
}

/// Whether two declarations with the same path are one thing.
pub fn is_continued_by(lang: LangId, earlier: &Decl, next: &Decl) -> bool {
    match lang {
        // The overloads of a function come before the function itself.
        LangId::TypeScript => {
            matches!(earlier.kind, NodeKind::Callable(_))
                && earlier.kind == next.kind
                && !earlier.has_body()
        }
        // A type can have any number of parts. A member has two, and only one of them has a body.
        LangId::CSharp => {
            earlier.is_partial
                && next.is_partial
                && (matches!(next.kind, NodeKind::Type(_)) || earlier.has_body() != next.has_body())
        }
        LangId::Rust | LangId::Python => false,
    }
}

/// The native compiler in a `node_modules` folder, without the script that wraps it.
pub fn typescript_program(packages: &Utf8Path) -> Utf8PathBuf {
    let system = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    };
    let processor = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    packages
        .join(format!("@typescript/typescript-{system}-{processor}/lib/tsc"))
        .with_extension(std::env::consts::EXE_EXTENSION)
}

/// The name of a file's language in the protocol.
pub fn language_id(path: &str) -> &'static str {
    match path.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyi" => "python",
        "cs" => "csharp",
        "vue" => "vue",
        "json" => "jsonc",
        _ => "plaintext",
    }
}

//! What is specific to each language: which server to run, and how.
//!
//! Language servers run code from the workspace they look at. Never start one
//! in a workspace the user has not trusted.

mod vue;

use std::path::PathBuf;

use camino::{Utf8Path, Utf8PathBuf};
use futures_util::future::try_join_all;
use plat_lsp::{Change, Client, Failure, Readiness, RelPath, ServerSpec, Settings};
use plat_model::{LangId, NodeKind};
use plat_syntax::Decl;
use serde::Deserialize;
use serde_json::json;

pub use vue::{VueMapper, is_tsconfig};

/// How to run the server for a language, given its executable.
pub fn server(lang: LangId, program: PathBuf) -> ServerSpec {
    let (args, settings): (&[&str], _) = match lang {
        LangId::Rust => (&[], rust()),
        LangId::TypeScript => (&["--lsp", "--stdio"], typescript()),
        LangId::Python => {
            (&["server"], Settings { configuration: json!({ "ty": {} }), ..Settings::default() })
        }
        // It loads the solution at the root, or else every project it finds.
        LangId::CSharp => (&["--stdio", "--autoLoadProjects", "--telemetryLevel", "off"], csharp()),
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

fn csharp() -> Settings {
    Settings {
        configuration: json!({
            // Looking at code must not write to it or download packages. What is missing then
            // is reported as a problem.
            "projects.dotnet_enable_automatic_restore": false,
            // For anything outside the workspace, its name is enough.
            "navigation.dotnet_navigate_to_decompiled_sources": false,
            "navigation.dotnet_navigate_to_source_link_and_embedded_sources": false,
            "csharp|background_analysis.dotnet_compiler_diagnostics_scope": "none",
            "csharp|background_analysis.dotnet_analyzer_diagnostics_scope": "none",
        }),
        readiness: Readiness::WhenNotified {
            method: "workspace/projectInitializationComplete",
            problems: &["Error while loading ", " has unresolved dependencies"],
        },
        ..Settings::default()
    }
}

/// Shows a server the files of its workspace, as they are on disk.
///
/// Later versions of a file are up to the caller, as [`Change::Text`].
pub async fn introduce(
    client: &Client,
    lang: LangId,
    files: &[(&RelPath, &str)],
) -> Result<(), Failure> {
    let on_disk = |&(file, text): &(&RelPath, &str)| match lang {
        // It answers only about files it was sent.
        LangId::Python => as_text(file, text),
        _ => Change::Disk { file: file.clone(), text: text.to_owned() },
    };
    let changes: Vec<Change> = files.iter().map(on_disk).collect();
    client.sync(changes).await;
    if lang == LangId::TypeScript {
        let configured = files.iter().map(|(file, _)| has_config(client, file));
        let configured = try_join_all(configured.collect::<Vec<_>>()).await?;
        let strays = files.iter().zip(configured).filter(|(_, configured)| !configured);
        let strays: Vec<Change> = strays.map(|((file, text), _)| as_text(file, text)).collect();
        client.sync(strays).await;
    }
    Ok(())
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

/// Whether a declaration and the next one are the same thing, provided they have the same name.
///
/// In TypeScript, the overloads of a function come right before the function itself.
pub fn merges_with_next(lang: LangId, decl: &Decl) -> bool {
    lang == LangId::TypeScript && matches!(decl.kind, NodeKind::Callable(_)) && !decl.has_body()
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

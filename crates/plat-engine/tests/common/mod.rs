//! What the tests of this crate have in common.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use plat_engine::{Folder, LanguageServer};
use plat_langs::{roslyn_program, typescript_program};
use plat_lsp::ServerSpec;
use plat_model::LangId;

pub(crate) fn manifest(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

pub(crate) fn read(path: &Path) -> Folder {
    Folder::read(path, &[LangId::TypeScript, LangId::CSharp]).unwrap()
}

pub(crate) fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// How to run a server that `cargo xtask servers` has installed.
pub(crate) fn spec(lang: LangId) -> ServerSpec {
    let servers = manifest("servers").canonicalize().unwrap();
    // Windows marks canonical paths with `\\?\`, which not every program understands.
    let servers = servers.to_str().unwrap().trim_start_matches(r"\\?\");
    let servers = Utf8PathBuf::from(servers);
    let program = match lang {
        LangId::CSharp => roslyn_program(&servers.join("roslyn")),
        _ => typescript_program(&servers.join("node_modules")),
    };
    plat_langs::server(lang, program.into())
}

pub(crate) fn server(lang: LangId) -> LanguageServer {
    LanguageServer { lang, spec: spec(lang), mapper: None }
}

/// A folder with these files, next to those of other tests.
pub(crate) fn write(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

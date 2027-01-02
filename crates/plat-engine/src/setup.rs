use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use plat_langs::BUILD_FILES;
use plat_lsp::RelPath;
use plat_model::{H128, Hasher128, LangId};
use rayon::prelude::*;

use crate::{Folder, LanguageServer};

/// Raise this when the same code should now lead somewhere else, or has other blocks.
const RULES: u32 = 6;

/// How package managers note down what they have installed, inside `node_modules`.
pub(crate) const NOTES: [&str; 4] =
    [".package-lock.json", ".yarn-integrity", ".yarn-state.yml", ".modules.yaml"];

/// Stands for everything besides the source files that a server's answers depend on. As long as it
/// stays the same, there is no use in asking again.
///
/// This cannot cover everything, such as files that Git ignores. Users can always ask for a new
/// search.
pub(crate) fn setup(folder: &Folder, server: &LanguageServer) -> H128 {
    let LanguageServer { lang, spec, mapper } = server;
    let mut hash = Hasher128::default();
    let mut add = |bytes: &[u8]| hash.write_delimited(bytes);
    add(&RULES.to_le_bytes());
    spec.args.iter().for_each(|argument| add(argument.as_encoded_bytes()));
    add(spec.settings.options.to_string().as_bytes());
    add(spec.settings.configuration.to_string().as_bytes());
    let environment = plat_langs::environment(*lang, &spec.program);
    environment.iter().for_each(|part| add(part.as_bytes()));
    if let Some(mapper) = mapper {
        add(mapper.version().unwrap_or_default().as_bytes());
    }

    let mut add_texts = |files: &BTreeMap<RelPath, String>| {
        for (file, text) in files {
            add(file.as_str().as_bytes());
            add(text.as_bytes());
        }
    };
    let others = if *lang == LangId::CSharp {
        add_texts(&folder.projects);
        add_texts(&folder.builds);
        build_state(folder)
    } else {
        add_texts(&folder.manifests);
        add_texts(&folder.configs);
        installed_state(folder)
    };
    let contents: Vec<Option<H128>> =
        others.par_iter().map(|file| Some(H128::of(&fs::read(file).ok()?))).collect();
    for (file, content) in others.iter().zip(contents) {
        // Most of these do not exist.
        if let Some(content) = content {
            add(file.as_str().as_bytes());
            add(content.as_bytes());
        }
    }
    if *lang != LangId::CSharp {
        installed_packages(folder).iter().for_each(|name| add(name.as_bytes()));
    }
    hash.finish()
}

/// Files outside the folder that C# projects in it are built with, and what `dotnet restore` has
/// left for each project.
fn build_state(folder: &Folder) -> Vec<Utf8PathBuf> {
    let root = folder.workspace.root();
    let around = root.ancestors().skip(1);
    let mut files: Vec<_> =
        around.flat_map(|around| BUILD_FILES.map(|name| around.join(name))).collect();
    files.extend(folder.projects.keys().map(|project| {
        let project = folder.workspace.path(project);
        project.with_file_name("obj/project.assets.json")
    }));
    files
}

/// Files outside the folder that apply to the TypeScript code in it, and what package managers have
/// noted down.
fn installed_state(folder: &Folder) -> Vec<Utf8PathBuf> {
    let around = folder.workspace.root().ancestors().skip(1);
    let around = around
        .flat_map(|around| [around.join("tsconfig.json"), around.join("package.json")])
        .chain(folder.workspace.root().ancestors().map(|around| around.join(".pnp.cjs")));
    let notes = installations(folder);
    let notes = notes.iter().flat_map(|modules| NOTES.map(|name| modules.join(name)));
    around.chain(notes).collect()
}

/// What is in each `node_modules` folder. Not every package manager leaves a note there, and people
/// delete or link single packages by hand.
fn installed_packages(folder: &Folder) -> BTreeSet<String> {
    let names = |modules: &Utf8PathBuf| {
        let entries = fs::read_dir(modules).into_iter().flatten().flatten();
        let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
        // Caches of other tools start with a dot. They come and go.
        let names = names.filter(|name| !name.starts_with('.'));
        names.map(|name| modules.join(name).into_string()).collect::<Vec<_>>()
    };
    installations(folder).par_iter().flat_map_iter(names).collect()
}

/// The `node_modules` folders where Node.js would look, for any package in the folder.
fn installations(folder: &Folder) -> Vec<Utf8PathBuf> {
    let root = folder.workspace.root();
    let inside = folder.manifests.keys().map(|file| folder.workspace.path(file));
    let inside = inside.filter_map(|file| file.parent().map(Utf8Path::to_owned));
    let homes: BTreeSet<Utf8PathBuf> =
        inside.chain(root.ancestors().map(Utf8Path::to_owned)).collect();
    let modules = homes.into_iter().map(|home| home.join("node_modules"));
    modules.filter(|modules| modules.is_dir()).collect()
}

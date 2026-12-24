use std::collections::HashMap;

use plat_lsp::RelPath;
use plat_model::Name;
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::Folder;

/// A folder with a `package.json` that gives it a name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Package {
    pub(crate) name: Name,
    /// Relative to the workspace. Empty for the workspace itself, otherwise it ends in `/`.
    pub(crate) folder: String,
    /// Packages it wants to have installed.
    pub(crate) dependencies: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    name: Option<String>,
    dependencies: HashMap<String, IgnoredAny>,
    dev_dependencies: HashMap<String, IgnoredAny>,
}

/// All packages in a folder, in the order of their names. There is always one for the folder
/// itself, for files that belong to no other.
pub(crate) fn packages(folder: &Folder) -> Vec<Package> {
    let mut packages = Vec::new();
    let mut root = None;
    for (file, text) in &folder.manifests {
        // Templates and test data are often not valid. They are no packages either.
        let Ok(manifest) = serde_json::from_str::<Manifest>(text) else { continue };
        let path = file.as_str().strip_suffix("package.json").unwrap_or_default();
        let mut dependencies: Vec<String> = manifest
            .dependencies
            .into_keys()
            .chain(manifest.dev_dependencies.into_keys())
            .collect();
        dependencies.sort_unstable();
        dependencies.dedup();
        let named = |name| Package { name, folder: path.to_owned(), dependencies };
        let name = manifest.name.filter(|name| !name.is_empty()).map(Name::from);
        match name {
            name if path.is_empty() => root = Some(named(name.unwrap_or_else(|| title(folder)))),
            Some(name) => packages.push(named(name)),
            // It only sets options for the folder, such as `"type": "module"`.
            None => {}
        }
    }
    packages.push(root.unwrap_or_else(|| Package {
        name: title(folder),
        folder: String::new(),
        dependencies: vec![],
    }));

    // Examples and templates tend to share a name. Their folders do not.
    let mut uses: HashMap<Name, usize> = HashMap::new();
    for package in &packages {
        *uses.entry(package.name.clone()).or_default() += 1;
    }
    for package in packages.iter_mut().filter(|package| uses[&package.name] > 1) {
        if !package.folder.is_empty() {
            package.name = package.folder.trim_end_matches('/').into();
        }
    }
    packages.sort_by(|a, b| (&a.name, &a.folder).cmp(&(&b.name, &b.folder)));
    packages
}

/// The position of the innermost package around a file.
pub(crate) fn package_of(packages: &[Package], file: &RelPath) -> usize {
    let around = packages
        .iter()
        .enumerate()
        .filter(|(_, package)| file.as_str().starts_with(&package.folder));
    around.max_by_key(|(_, package)| package.folder.len()).map_or(0, |(index, _)| index)
}

/// The name of the folder itself.
fn title(folder: &Folder) -> Name {
    folder.workspace.root().file_name().unwrap_or("workspace").into()
}

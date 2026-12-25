use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use plat_lsp::RelPath;
use plat_model::{LangId, Name};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::Folder;

/// Code that is built or published as one thing: an npm package or a C# project.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Package {
    /// Different for every package.
    pub(crate) name: Name,
    /// The same, or a part of it that says enough.
    pub(crate) title: Name,
    /// `None` for the one that only collects files which belong to no other.
    pub(crate) lang: Option<LangId>,
    /// Relative to the workspace. Empty for the workspace itself, otherwise it ends in `/`.
    pub(crate) folder: String,
    /// What the namespaces in a C# project should start with.
    pub(crate) namespace: Option<String>,
    /// The npm packages it wants to have installed.
    pub(crate) dependencies: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    name: Option<String>,
    dependencies: BTreeMap<String, IgnoredAny>,
    dev_dependencies: BTreeMap<String, IgnoredAny>,
}

/// All packages in a folder, in the order of their titles. There is always one for the folder
/// itself, for files that belong to no other.
pub(crate) fn packages(folder: &Folder) -> Vec<Package> {
    let root: Name = folder.workspace.root().file_name().unwrap_or("workspace").into();
    let mut packages: Vec<Package> =
        folder.projects.iter().map(|(file, text)| csharp_project(file, text)).collect();
    let manifests = folder.manifests.iter();
    packages.extend(manifests.filter_map(|(file, text)| npm_package(file, text, &root)));
    if packages.iter().all(|package| !package.folder.is_empty()) {
        packages.push(Package {
            title: root.clone(),
            name: root,
            lang: None,
            folder: String::new(),
            namespace: None,
            dependencies: vec![],
        });
    }

    // Examples and templates tend to share a name. Their folders do not.
    let mut uses: HashMap<Name, usize> = HashMap::new();
    for package in &packages {
        *uses.entry(package.name.clone()).or_default() += 1;
    }
    for package in packages.iter_mut().filter(|package| uses[&package.name] > 1) {
        if !package.folder.is_empty() {
            package.name = package.folder.trim_end_matches('/').into();
            package.title = package.name.clone();
        }
    }
    let names: HashSet<Name> = packages.iter().map(|package| package.name.clone()).collect();
    let is_project = |package: &&Package| package.lang == Some(LangId::CSharp);
    let projects = packages.iter().filter(is_project).map(|package| package.name.as_str());
    let prefix = usual_prefix(&projects.collect::<Vec<_>>()).to_owned();
    for package in packages.iter_mut().filter(|package| is_project(&&**package)) {
        if let Some(rest) = package.name.strip_prefix(&prefix)
            && !names.contains(rest)
        {
            package.title = rest.into();
        }
    }
    let order = |package: &Package| (package.title.clone(), package.name.clone(), package.lang);
    packages.sort_by_cached_key(order);
    packages
}

/// The `Shop.` in `Shop.Api` and `Shop.Domain`. Empty if most names have no such thing in common.
fn usual_prefix<'a>(names: &[&'a str]) -> &'a str {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for name in names {
        for (dot, _) in name.match_indices('.') {
            *uses.entry(&name[..=dot]).or_default() += 1;
        }
    }
    let most = uses.into_iter().max_by_key(|&(prefix, uses)| (uses, prefix.len(), prefix));
    let usual = most.filter(|&(_, uses)| uses > 1 && 2 * uses > names.len());
    usual.map_or("", |(prefix, _)| prefix)
}

/// A folder with a `package.json` that gives it a name.
fn npm_package(file: &RelPath, text: &str, root: &Name) -> Option<Package> {
    // Templates and test data are often not valid. They are no packages either.
    let manifest: Manifest = serde_json::from_str(text).ok()?;
    let folder = file.as_str().strip_suffix("package.json").unwrap_or_default();
    let name: Name = match manifest.name.filter(|name| !name.is_empty()) {
        Some(name) => name.into(),
        None if folder.is_empty() => root.clone(),
        // It only sets options for the folder, such as `"type": "module"`.
        None => return None,
    };
    let mut dependencies: Vec<String> =
        manifest.dependencies.into_keys().chain(manifest.dev_dependencies.into_keys()).collect();
    dependencies.sort_unstable();
    dependencies.dedup();
    Some(Package {
        title: name.clone(),
        name,
        lang: Some(LangId::TypeScript),
        folder: folder.to_owned(),
        namespace: None,
        dependencies,
    })
}

/// A folder with a `.csproj` file, which C# people call by the name of that file.
fn csharp_project(file: &RelPath, text: &str) -> Package {
    let path = file.as_str();
    let (folder, name) = path.split_at(path.rfind('/').map_or(0, |slash| slash + 1));
    let name = name.trim_end_matches(".csproj");
    let namespace = text.split_once("<RootNamespace>");
    let namespace = namespace.and_then(|(_, rest)| Some(rest.split_once('<')?.0.trim()));
    Package {
        name: name.into(),
        title: name.into(),
        lang: Some(LangId::CSharp),
        folder: folder.to_owned(),
        namespace: Some(namespace.unwrap_or(name).to_owned()),
        dependencies: vec![],
    }
}

/// The position of the package that a file belongs to: the innermost one around it for its own
/// language. If there is none, the innermost one for any, as for a script in a C# project.
pub(crate) fn package_of(packages: &[Package], file: &RelPath, lang: LangId) -> usize {
    let around = packages
        .iter()
        .enumerate()
        .filter(|(_, package)| file.as_str().starts_with(&package.folder));
    // Two projects can share a folder. The first is the one with the shorter name.
    let innermost = around.max_by_key(|&(index, package)| {
        (package.lang == Some(lang), package.folder.len(), Reverse(index))
    });
    innermost.map_or(0, |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_prefix_is_what_most_names_start_with() {
        let cases: [(&[&str], &str); 8] = [
            (&["Shop.Api", "Shop.Api.Tests", "Shop.Domain"], "Shop."),
            (&["A.Shop.Api", "A.Shop.Domain"], "A.Shop."),
            (&["Shop.Api", "Shop.Domain", "Seeder"], "Shop."),
            (&["Shop", "Shop.Tests"], ""),
            (&["Shop.Api", "Shop.Domain", "Bank.Api", "Bank.Domain"], ""),
            (&["Shop.Api", "Shopping.Api"], ""),
            (&["Shop.Api"], ""),
            (&[], ""),
        ];
        for (names, prefix) in cases {
            assert_eq!(usual_prefix(names), prefix, "{names:?}");
        }
    }
}

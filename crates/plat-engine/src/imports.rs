use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use camino::Utf8Path;
use plat_lsp::{Joined, RelPath};
use plat_model::{LangId, RefKind};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use crate::{Answers, Folder};

/// Something that TypeScript code imports, but that does not lead to its code.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) struct Gap {
    /// The name of a package, or else what the import says.
    pub(crate) module: String,
    /// How many names are imported from it.
    pub(crate) imports: usize,
    pub(crate) why: Why,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Why {
    NotInstalled {
        install: Install,
        /// Whether its code is in the folder, and no other package leads there. An installation
        /// only links to it.
        is_ours: bool,
    },
    /// Its code is in the folder, but its `package.json` leads to what is built from that.
    Built,
    /// It is not in any `package.json` around the code, such as `@/store`.
    Unknown { file: String },
}

/// What a user has to do to have some packages installed.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub(crate) struct Install {
    /// Relative to the workspace. Empty for the workspace itself, and for folders around it.
    pub(crate) folder: String,
    pub(crate) command: String,
    /// They are installed, but as archives.
    pub(crate) is_archived: bool,
}

/// What package managers leave next to the `package.json` that they install packages for.
const LOCKS: [(&str, &str); 7] = [
    ("pnpm-lock.yaml", "pnpm"),
    ("pnpm-workspace.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("bun.lock", "bun"),
    ("bun.lockb", "bun"),
    ("package-lock.json", "npm"),
    ("npm-shrinkwrap.json", "npm"),
];

/// Files that are imported for what they look like or say. They have no blocks.
const NO_CODE: [&str; 22] = [
    "css", "scss", "sass", "less", "styl", "svg", "png", "jpg", "jpeg", "gif", "webp", "avif",
    "ico", "woff", "woff2", "ttf", "mp3", "mp4", "json", "wasm", "html", "md",
];

/// What comes with Node.js. Nobody can find that without `@types/node`, but it has no code of ours.
const BUILTIN: &str = "assert async_hooks buffer child_process cluster console constants crypto \
                       dgram diagnostics_channel dns domain events fs http http2 https inspector \
                       module net os path perf_hooks process punycode querystring readline repl \
                       stream string_decoder timers tls tty url util v8 vm wasi worker_threads zlib";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    name: Option<String>,
    dependencies: BTreeMap<String, IgnoredAny>,
    dev_dependencies: BTreeMap<String, IgnoredAny>,
    peer_dependencies: BTreeMap<String, IgnoredAny>,
    optional_dependencies: BTreeMap<String, IgnoredAny>,
    package_manager: Option<String>,
    workspaces: Option<IgnoredAny>,
    r#type: Option<String>,
}

impl Manifest {
    fn declares(&self, package: &str) -> bool {
        let Manifest { dependencies, dev_dependencies, .. } = self;
        let Manifest { peer_dependencies, optional_dependencies, .. } = self;
        [dependencies, dev_dependencies, peer_dependencies, optional_dependencies]
            .iter()
            .any(|packages| packages.contains_key(package))
    }
}

/// How the imports of one package went.
#[derive(Default)]
struct Tally {
    lost: usize,
    /// Those that lead to its code.
    arrived: usize,
}

/// What imports in TypeScript code do not lead to, given the answers of its server. The most
/// wanted ones first.
pub(crate) fn gaps(folder: &Folder, answers: &Answers) -> Vec<Gap> {
    let manifests = Manifests::new(folder);
    let mut packages: BTreeMap<(&str, &str), Tally> = BTreeMap::new();
    let mut others: BTreeMap<&str, (usize, BTreeSet<&str>)> = BTreeMap::new();
    for import in imports(folder) {
        let Import { file, site, module, is_whole } = import;
        let is_lost = answers.is_lost(file, site, &folder.sources);
        let package = package_of(module);
        let is_ours = package.is_some_and(|package| manifests.is_ours(package, file));
        let around = manifests.around(file);
        let declared = package
            .and_then(|package| around.clone().find(|(_, it)| it.declares(package)))
            .or_else(|| around.clone().next().filter(|_| is_ours));
        if let (Some(package), Some((home, _))) = (package, declared) {
            // `import 'polyfill'` can lead nowhere because there is nothing to name in there.
            if is_whole && is_lost && manifests.is_installed(home, package) {
                continue;
            }
            let tally = packages.entry((home, package)).or_default();
            tally.lost += usize::from(is_lost);
            if is_ours && !is_lost {
                let (mut is_code, mut is_built) = (false, false);
                for target in answers.targets(file, site, &folder.sources) {
                    match target {
                        Joined::File(file) if !folder.sources.contains_key(&file) => {
                            is_built = true
                        }
                        Joined::File(_) | Joined::Decl(..) | Joined::Alias(..) => is_code = true,
                        // It may also pass on what it has from another package.
                        Joined::Outside(_) => {}
                    }
                }
                tally.arrived += usize::from(is_code);
                tally.lost += usize::from(is_built);
            }
        } else if is_lost
            && !package.is_some_and(|package| manifests.is_installed_for(file, package))
        {
            let other = others.entry(module).or_default();
            other.0 += 1;
            other.1.insert(file.as_str());
        }
    }

    let mut arrived: HashMap<&str, usize> = HashMap::new();
    for ((_, package), tally) in &packages {
        *arrived.entry(package).or_default() += tally.arrived;
    }
    let packages = packages.into_iter().filter(|(_, tally)| tally.lost > 0);
    let packages = packages.filter_map(|((home, package), tally)| {
        let is_ours = manifests.names.contains(package) && arrived[package] == 0;
        let why = if !manifests.is_installed(home, package) {
            Why::NotInstalled { install: manifests.install(home), is_ours }
        } else if is_ours {
            Why::Built
        } else {
            // It may have no types. Then there is nothing to be done.
            return None;
        };
        Some(Gap { module: package.to_owned(), imports: tally.lost, why })
    });
    let others = others.into_iter().filter_map(|(module, (imports, files))| {
        let file = (*files.first()?).to_owned();
        Some(Gap { module: module.to_owned(), imports, why: Why::Unknown { file } })
    });
    in_order(packages.chain(others).collect())
}

/// What will be missing once the server is asked. Only a guess, because nobody knows what else
/// tells the server where to look.
pub(crate) fn expected_gaps(folder: &Folder) -> Vec<Gap> {
    let manifests = Manifests::new(folder);
    let mut packages: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for Import { file, module, .. } in imports(folder) {
        let Some(package) = package_of(module) else { continue };
        let declared = manifests.around(file).find(|(_, it)| it.declares(package));
        // Projects have other ways to lead to code that is in the same folder.
        if let Some((home, _)) = declared.filter(|_| !manifests.names.contains(package)) {
            *packages.entry((home, package)).or_default() += 1;
        }
    }
    let missing = packages.into_iter().filter(|((home, it), _)| !manifests.is_installed(home, it));
    let gap = |((home, package), imports): ((&str, &str), usize)| Gap {
        module: package.to_owned(),
        imports,
        why: Why::NotInstalled { install: manifests.install(home), is_ours: false },
    };
    in_order(missing.map(gap).collect())
}

fn in_order(mut gaps: Vec<Gap>) -> Vec<Gap> {
    gaps.sort_by(|a, b| b.imports.cmp(&a.imports).then_with(|| a.module.cmp(&b.module)));
    gaps
}

/// One name that a file imports from somewhere else than another file next to it.
pub(crate) struct Import<'a> {
    pub(crate) file: &'a RelPath,
    /// Its position in the facts of the file.
    site: usize,
    /// What it is from.
    pub(crate) module: &'a str,
    /// There is no name, as in `import 'polyfill'`.
    is_whole: bool,
}

pub(crate) fn imports(folder: &Folder) -> impl Iterator<Item = Import<'_>> {
    let sources = folder.sources.iter();
    let sources = sources.filter(|(_, source)| source.grammar.lang() == LangId::TypeScript);
    sources.flat_map(|(file, source)| {
        let sites = source.facts.sites.iter().enumerate();
        let sites = sites.filter(|(_, site)| site.kind == RefKind::Import);
        sites.filter_map(move |(index, site)| {
            let span = source.facts.module_of(site, &source.text)?;
            // As in `./logo.svg?inline`.
            let module = span.of(&source.text).split('?').next().unwrap_or_default();
            let is_whole = span == site.span;
            is_code_elsewhere(module).then_some(Import { file, site: index, module, is_whole })
        })
    })
}

/// Whether something that is imported may be code, and in a place that not everybody knows.
fn is_code_elsewhere(module: &str) -> bool {
    // As in `./cart`, `/src/cart` and `node:fs`.
    if module.is_empty() || module.starts_with(['.', '/']) || module.contains(':') {
        return false;
    }
    let first = module.split('/').next().unwrap_or(module);
    if BUILTIN.split(' ').any(|name| name == first) {
        return false;
    }
    // The name of a package may look like that, but not what is in it.
    let inside = package_of(module).map_or(module, |package| &module[package.len()..]);
    !inside.rsplit_once('.').is_some_and(|(_, extension)| NO_CODE.contains(&extension))
}

/// The package in `react`, `react/jsx-runtime` or `@shop/core/cart`. `None` for names that no
/// package can have, such as `@/cart` and `#cart`.
pub(crate) fn package_of(module: &str) -> Option<&str> {
    let mut slashes = module.match_indices('/').map(|(at, _)| at);
    let end = if module.starts_with('@') {
        slashes.next().filter(|&slash| slash > 1)?;
        slashes.next()
    } else {
        slashes.next()
    };
    let package = &module[..end.unwrap_or(module.len())];
    let name = package.trim_start_matches('@');
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    let is_package = name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.ends_with('/')
        && name.chars().all(is_allowed);
    is_package.then_some(package)
}

/// The `package.json` files in a folder.
pub(crate) struct Manifests<'a> {
    root: &'a Utf8Path,
    /// By the folder they are in, which is empty or ends in `/`.
    by_folder: HashMap<&'a str, Manifest>,
    names: HashSet<String>,
}

impl<'a> Manifests<'a> {
    pub(crate) fn new(folder: &'a Folder) -> Manifests<'a> {
        let parse = |(file, text): (&'a RelPath, &'a String)| {
            // Templates are often not valid.
            let manifest: Manifest = serde_json::from_str(text).ok()?;
            Some((file.as_str().strip_suffix("package.json")?, manifest))
        };
        let by_folder: HashMap<&str, Manifest> =
            folder.manifests.iter().filter_map(parse).collect();
        let names = by_folder.values().filter_map(|manifest| manifest.name.clone()).collect();
        Manifests { root: folder.workspace.root(), by_folder, names }
    }

    /// The folder with a `package.json`, given by its path, which is empty or ends in `/`.
    pub(crate) fn home(&self, folder: &str) -> Option<&'a str> {
        self.by_folder.get_key_value(folder).map(|(&home, _)| home)
    }

    /// The closest folder around a file that has a `package.json`, or else the workspace.
    pub(crate) fn closest(&self, file: &str) -> &'a str {
        around(file).find_map(|folder| self.home(folder)).unwrap_or_default()
    }

    /// Whether the code in a package is made of modules, and not for `require`.
    pub(crate) fn is_module(&self, home: &str) -> bool {
        self.by_folder
            .get(home)
            .is_some_and(|manifest| manifest.r#type.as_deref() == Some("module"))
    }

    /// Those in the folders around a file, the closest one first.
    fn around(&self, file: &'a RelPath) -> impl Iterator<Item = (&'a str, &Manifest)> + Clone {
        let folders = around(file.as_str());
        folders.filter_map(|folder| Some((folder, self.by_folder.get(folder)?)))
    }

    /// Whether the code of a package is in the folder, but not around this file.
    pub(crate) fn is_ours(&self, package: &str, file: &'a RelPath) -> bool {
        let is_it = |manifest: &Manifest| manifest.name.as_deref() == Some(package);
        self.names.contains(package) && !self.around(file).any(|(_, manifest)| is_it(manifest))
    }

    fn is_installed_for(&self, file: &RelPath, package: &str) -> bool {
        self.is_installed(around(file.as_str()).next().unwrap_or_default(), package)
    }

    /// Looks where Node.js would: in this folder and all folders around it. Also for types that
    /// come in a package of their own.
    fn is_installed(&self, from: &str, package: &str) -> bool {
        let types = format!("@types/{}", package.trim_start_matches('@').replace('/', "__"));
        self.root.join(from).ancestors().any(|folder| {
            let modules = folder.join("node_modules");
            modules.join(package).exists() || modules.join(&types).exists()
        })
    }

    /// How to install the packages that a `package.json` asks for.
    fn install(&self, home: &str) -> Install {
        let manager = |path: &Utf8Path, manifest: Option<&Manifest>| {
            let named = manifest.and_then(|manifest| manifest.package_manager.as_deref());
            let named = named.and_then(|named| named.split('@').next());
            let named = LOCKS.iter().find(|(_, manager)| Some(*manager) == named);
            let found = named.or_else(|| LOCKS.iter().find(|(lock, _)| path.join(lock).exists()));
            let is_shared = manifest.is_some_and(|manifest| manifest.workspaces.is_some());
            found.map(|(_, manager)| *manager).or(is_shared.then_some("npm"))
        };
        // Packages in one repository are often installed together, somewhere further out. That can
        // be outside of the workspace, but not of the repository.
        let inside = around(home).find_map(|folder| {
            let path = self.root.join(folder);
            Some((folder, manager(&path, self.by_folder.get(folder))?, path))
        });
        let outside = || {
            let folders: Vec<&Utf8Path> = self.root.ancestors().collect();
            let end = folders.iter().position(|folder| folder.join(".git").exists());
            let mut folders = folders[1..=end.unwrap_or(0)].iter();
            folders.find_map(|&path| Some(("", manager(path, None)?, path.to_owned())))
        };
        let found = inside.or_else(outside);
        let (folder, manager, path) = found.unwrap_or_else(|| (home, "npm", self.root.join(home)));
        Install {
            folder: folder.trim_end_matches('/').to_owned(),
            command: format!("{manager} install"),
            is_archived: path.join(".pnp.cjs").exists(),
        }
    }
}

/// The folders around a file, or a folder and those around it. The closest one first.
pub(crate) fn around(path: &str) -> impl Iterator<Item = &str> + Clone {
    let ends = path.rmatch_indices('/').map(|(slash, _)| &path[..=slash]);
    ends.chain([""])
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn only_some_imports_name_a_package() {
        let cases = [
            ("react", Some("react")),
            ("react-dom/client", Some("react-dom")),
            ("@shop/core", Some("@shop/core")),
            ("@shop/core/src/cart", Some("@shop/core")),
            ("pixi.js", Some("pixi.js")),
            ("pixi.js/unsafe-eval", Some("pixi.js")),
            // What bundlers have names for.
            ("@/cart", None),
            ("@shop", None),
            ("~/cart", None),
            ("#cart", None),
            ("$lib/cart", None),
            ("", None),
        ];
        for (module, package) in cases {
            assert_eq!(package_of(module), package, "{module}");
        }
    }

    #[test]
    fn some_imports_are_no_code_or_known_to_everybody() {
        for module in ["react", "pixi.js", "@/cart", "@/cart.service", "@shop/core/cart.js", "mp3"]
        {
            assert!(is_code_elsewhere(module), "{module}");
        }
        let others = [
            "./cart",
            "../cart",
            "/src/cart",
            "fs",
            "fs/promises",
            "node:test",
            "virtual:pwa-register",
            "@/logo.svg",
            "@shop/core/style.css",
        ];
        for module in others {
            assert!(!is_code_elsewhere(module), "{module}");
        }
    }

    #[test]
    fn says_how_to_install_packages() {
        let home = std::env::temp_dir().join(format!("plat-imports-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        // Some files, the folder that is open, and the one that asks for packages.
        type Case = (&'static [(&'static str, &'static str)], &'static str, &'static str);
        let install = |test: usize, (files, open, from): Case| {
            let home = home.join(test.to_string());
            for (file, text) in files {
                let path = home.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            fs::create_dir_all(home.join(open).join(from)).unwrap();
            let folder = Folder::read(&home.join(open), &[]).unwrap();
            let Install { folder, command, is_archived } = Manifests::new(&folder).install(from);
            let place = if folder.is_empty() { ".".into() } else { folder };
            format!("{command} in {place}{}", if is_archived { ", archived" } else { "" })
        };
        let cases: [(Case, &str); 11] = [
            ((&[], "", "web/"), "npm install in web"),
            ((&[("web/yarn.lock", "")], "", "web/"), "yarn install in web"),
            ((&[("pnpm-lock.yaml", "")], "", "apps/web/"), "pnpm install in ."),
            ((&[("bun.lock", ""), ("web/yarn.lock", "")], "", "web/"), "yarn install in web"),
            ((&[("package.json", r#"{ "workspaces": ["*"] }"#)], "", "web/"), "npm install in ."),
            ((&[("package.json", "{}")], "", "web/"), "npm install in web"),
            (
                (&[("package.json", r#"{ "packageManager": "yarn@4.1.0" }"#)], "", "web/"),
                "yarn install in .",
            ),
            // Whatever it says ends up in a sentence, so it has to be one that we know.
            (
                (&[("package.json", r#"{ "packageManager": "rm -rf@1" }"#)], "", "web/"),
                "npm install in web",
            ),
            ((&[("yarn.lock", ""), (".pnp.cjs", "")], "", "web/"), "yarn install in ., archived"),
            // The open folder is only a part of the repository, or not in one.
            ((&[(".git/HEAD", ""), ("pnpm-lock.yaml", "")], "apps/web", ""), "pnpm install in ."),
            ((&[("pnpm-lock.yaml", "")], "apps/web", ""), "npm install in ."),
        ];
        for (test, (case, expected)) in cases.into_iter().enumerate() {
            assert_eq!(install(test, case), expected, "{case:?}");
        }
        let _ = fs::remove_dir_all(&home);
    }
}

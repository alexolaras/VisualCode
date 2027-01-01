use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use plat_langs::{TSCONFIGS, is_for_node, with_references};
use plat_lsp::RelPath;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Folder;
use crate::imports::{Import, Manifests, around, imports, package_of};

/// Folders in a package that its code is usually in. The first one that has it counts.
const CODE: [&str; 4] = ["src/", "", "lib/", "source/"];

/// What code can end in, and what can be made from it.
const ENDINGS: [&str; 8] = [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// Two projects that we make up for a package: one with its code, and one that others refer to. The
/// server never looks around for the project of what is in `node_modules`.
const PROJECTS: [&str; 2] =
    ["node_modules/.plat/tsconfig.code.json", "node_modules/.plat/tsconfig.json"];

/// Config files as TypeScript's server should see them to find the code of packages in the folder,
/// by the path where it looks for them. Nothing of this is written to the disk.
///
/// When one package imports another, `package.json` often leads to what is built from that, such as
/// `dist/index.d.ts`. That may not be there, and if it is, no wire can lead to it. TypeScript knows
/// a way from there to the code: it takes the code of projects that a `tsconfig.json` refers to for
/// what is built from them. So we refer to all packages that are needed. That also makes it read each
/// one by the rules of its own `tsconfig.json`.
///
/// We only change the `package.json` where that is not enough, because it makes the server slower:
/// if a package is built into something that TypeScript would not have made, or has no
/// `tsconfig.json`.
pub(crate) struct Leads<'a> {
    uses: Uses<'a>,
    /// By the folders of the packages. Only for those that do not lead to their code themselves.
    packages: BTreeMap<&'a str, Package>,
}

impl<'a> Leads<'a> {
    pub(crate) fn new(folder: &'a Folder) -> Leads<'a> {
        let uses = Uses::new(folder);
        let packages = uses.packages();
        let packages = packages.filter_map(|home| Some((home, Package::read(folder, home)?)));
        Leads { packages: packages.collect(), uses }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// What the server has to know from the start.
    pub(crate) fn for_all(&self, folder: &Folder) -> BTreeMap<RelPath, String> {
        let mut shown = BTreeMap::new();
        for (home, package) in &self.packages {
            for (name, project) in PROJECTS.iter().zip(package.projects.iter().flatten()) {
                shown.insert(RelPath::new(format!("{home}{name}")), project.clone());
            }
        }
        for (config, text) in &folder.configs {
            // It can cover more than its own folder, such as `../src`.
            let home = self.uses.manifests.closest(config.as_str());
            let needed = self.uses.all_of(home).into_iter();
            let has_projects =
                |it: &&str| self.packages.get(it).is_some_and(|it| it.projects.is_some());
            let needed = needed.filter(|it| *it != home).filter(has_projects);
            let projects: Vec<String> =
                needed.map(|home| path(folder, &format!("{home}{}", PROJECTS[1]))).collect();
            if !projects.is_empty()
                && let Some(text) = with_references(text, &projects)
            {
                shown.insert(config.clone(), text);
            }
        }
        let manifests = &self.uses.manifests;
        let for_node = folder.configs.iter().filter(|(_, text)| is_for_node(text));
        let for_node: HashSet<&str> =
            for_node.filter_map(|(it, _)| around(it.as_str()).next()).collect();
        // TypeScript may take the imports in a file for calls of `require`. It does that in code for
        // Node.js, unless `package.json` says otherwise.
        let uses_require = |file: &str| {
            let is_module = file.ends_with(".mts") || manifests.is_module(manifests.closest(file));
            (!is_module || file.ends_with(".cts"))
                && around(file).any(|home| for_node.contains(home))
        };
        let is_needed = |it: &&Use| {
            let [import, require] =
                self.packages.get(it.package).map_or([false; 2], |it| it.is_unusual);
            import || require && uses_require(it.file.as_str())
        };
        shown.extend(self.manifests(self.uses.uses.iter().filter(is_needed)));
        shown
    }

    /// The same for files that no `tsconfig.json` covers, so nothing refers to our projects.
    pub(crate) fn for_strays(
        &self,
        files: impl Iterator<Item = &'a RelPath>,
    ) -> BTreeMap<RelPath, String> {
        let mut needed: BTreeSet<&str> = BTreeSet::new();
        let mut strays = HashSet::new();
        for file in files {
            needed.extend(self.uses.all_of(file.as_str()));
            strays.insert(file);
        }
        // The code of a package that they need is read by the same rules.
        let uses = self.uses.uses.iter().filter(|it| {
            let file = it.file.as_str();
            strays.contains(it.file) || needed.iter().any(|home| file.starts_with(home))
        });
        self.manifests(uses).collect()
    }

    fn manifests<'b>(
        &'b self,
        uses: impl Iterator<Item = &'b Use<'a>>,
    ) -> impl Iterator<Item = (RelPath, String)> {
        uses.filter_map(|Use { package, link, .. }| {
            Some((link.clone()?, self.packages.get(package)?.manifest.clone()))
        })
    }
}

/// A file that imports a package whose code is in the folder.
struct Use<'a> {
    file: &'a RelPath,
    /// The folder of the package, which is empty or ends in `/`.
    package: &'a str,
    /// Where the server finds its `package.json`. `None` if that is outside of the folder.
    link: Option<RelPath>,
}

struct Uses<'a> {
    manifests: Manifests<'a>,
    /// In the order of the files.
    uses: Vec<Use<'a>>,
}

impl<'a> Uses<'a> {
    fn new(folder: &'a Folder) -> Uses<'a> {
        let manifests = Manifests::new(folder);
        let packages = imports(folder).filter_map(|Import { file, module, .. }| {
            Some((file, package_of(module).filter(|it| manifests.is_ours(it, file))?))
        });
        let packages: BTreeSet<(&RelPath, &str)> = packages.collect();
        let mut known = HashMap::new();
        let uses = packages.into_iter().filter_map(|(file, package)| {
            let from = manifests.closest(file.as_str());
            let found = known.entry((from, package));
            let found = found.or_insert_with(|| find(folder, &manifests, from, package));
            let (package, link) = found.clone()?;
            Some(Use { file, package, link })
        });
        let uses = uses.collect();
        Uses { manifests, uses }
    }

    fn packages(&self) -> impl Iterator<Item = &'a str> {
        self.uses.iter().map(|it| it.package).collect::<BTreeSet<_>>().into_iter()
    }

    /// The packages that a file, or the code in a folder, needs. Also those that they need in turn.
    fn all_of(&self, path: &str) -> BTreeSet<&'a str> {
        let mut found = BTreeSet::new();
        let mut open = vec![path];
        while let Some(path) = open.pop() {
            let first = self.uses.partition_point(|it| it.file.as_str() < path);
            let inside = self.uses[first..].iter();
            for Use { package, .. } in inside.take_while(|it| it.file.as_str().starts_with(path)) {
                if found.insert(*package) {
                    open.push(package);
                }
            }
        }
        found
    }
}

/// Looks for a package where Node.js would, starting in the folder `from`. Returns the folder that
/// has its code, and the place of its `package.json`.
fn find<'a>(
    folder: &Folder,
    manifests: &Manifests<'a>,
    from: &str,
    package: &str,
) -> Option<(&'a str, Option<RelPath>)> {
    let root = folder.workspace.root();
    let inside = around(from).map(|it| (Some(it), root.join(it)));
    let outside = root.ancestors().skip(1).map(|it| (None, it.to_owned()));
    let places =
        inside.chain(outside).map(|(it, path)| (it, path.join("node_modules").join(package)));
    let (home, path) = places.into_iter().find(|(_, path)| path.exists())?;
    let code = folder.workspace.follow(&path)?;
    let code = manifests.home(&format!("{code}/"))?;
    let link = home.map(|home| RelPath::new(format!("{home}node_modules/{package}/package.json")));
    Some((code, link))
}

/// The absolute path of a file in the folder, as TypeScript writes it.
fn path(folder: &Folder, file: &str) -> String {
    folder.workspace.root().join(file).as_str().replace('\\', "/")
}

/// How to get to the code of a package.
struct Package {
    /// What we make up for it, see [`PROJECTS`]. `None` if it has no `tsconfig.json`.
    projects: Option<[String; 2]>,
    /// Its `package.json`, but it leads to the code.
    manifest: String,
    /// Whether projects are not enough to get to everything, with `import` and with `require`.
    is_unusual: [bool; 2],
}

/// What a `package.json` leads to.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Entries {
    exports: Value,
    // These only count without the exports.
    types: Value,
    typings: Value,
    main: Value,
}

/// Something that a package is built into, and its code.
struct Built<'a> {
    /// As it says in `package.json`.
    path: &'a str,
    code: String,
    /// The folders for both, if they have the same place in there.
    folders: Option<(String, String)>,
}

impl Package {
    /// `None` if it leads to its code already, or if we cannot find that.
    fn read(folder: &Folder, home: &str) -> Option<Package> {
        let text = folder.manifests.get(format!("{home}package.json").as_str())?;
        let entries: Entries = serde_json::from_str(text).ok()?;
        let has = |file: &str| folder.sources.contains_key(format!("{home}{file}").as_str());
        let by_how = ["import", "require"].map(|how| entries.built(how, has));
        let built: Vec<&Built> = by_how.iter().flatten().collect();
        let first = built.first()?;

        let manifest = built.iter().fold(text.to_owned(), |text, Built { path, code, .. }| {
            text.replace(&format!("\"{path}\""), &format!("\"./{code}\""))
        });
        let configs = TSCONFIGS.iter().map(|name| format!("{home}{name}"));
        let mut configs = configs.filter_map(|it| folder.configs.get_key_value(it.as_str()));
        let Some((config, rules)) = configs.next() else {
            return Some(Package { projects: None, manifest, is_unusual: [true; 2] });
        };

        // Where most of it is.
        let mut counts: BTreeMap<&(String, String), usize> = BTreeMap::new();
        for folders in built.iter().filter_map(|it| it.folders.as_ref()) {
            *counts.entry(folders).or_default() += 1;
        }
        let usual = counts.into_iter().max_by_key(|(_, count)| *count).map(|(it, _)| it.clone());
        let is_unusual = by_how
            .each_ref()
            .map(|built| built.iter().any(|it| usual.is_none() || it.folders != usual));
        let (into, code) = usual.unwrap_or_else(|| {
            let code = CODE.iter().find(|folder| first.code.starts_with(**folder));
            ("dist/".into(), code.copied().unwrap_or_default().into())
        });
        let [into, code] = [into, code].map(|inside| path(folder, &format!("{home}{inside}")));
        let config = path(folder, config.as_str());
        let project = json!({
            "extends": config,
            "compilerOptions": {
                "allowJs": built.iter().any(|it| it.code.ends_with("js") || it.code.ends_with("jsx")),
                "rootDir": code,
                "outDir": into,
                "declarationDir": into,
            },
            "include": [code],
            "exclude": [],
        });
        let mut references = vec![json!({ "path": "./tsconfig.code.json" })];
        // It may only refer to others that say how to read the code.
        if rules.contains("\"references\"") {
            references.push(json!({ "path": config }));
        }
        // A file is asked about in the project that contains it, or else in one that this refers to.
        // It has to stay in the one it would be in without us, so the server must not load ours.
        let entry = json!({
            "files": [],
            "compilerOptions": { "disableReferencedProjectLoad": true },
            "references": references,
        });
        let projects = Some([project, entry].map(|it| it.to_string()));
        Some(Package { projects, manifest, is_unusual })
    }
}

impl Entries {
    /// What does not lead to code, given the files of the package.
    fn built(&self, how: &str, has: impl Fn(&str) -> bool + Copy) -> Vec<Built<'_>> {
        let built = self.targets(how).into_iter().filter_map(|(name, paths)| {
            let is_code = paths.iter().any(|path| is_code(path, has));
            paths.into_iter().filter(|_| !is_code).find_map(|path| Built::find(name, path, has))
        });
        built.collect()
    }

    /// What TypeScript takes for each name that others can import, such as `.` or `./web`. If there is
    /// nothing at the first path, it goes on to the next.
    fn targets(&self, how: &str) -> Vec<(&str, Vec<&str>)> {
        let Entries { exports, types, typings, main } = self;
        let names: Vec<(&str, &Value)> = match exports {
            Value::Null => {
                let paths = [types, typings, main].into_iter().filter_map(Value::as_str);
                return vec![(".", paths.collect())];
            }
            Value::Object(names) if names.keys().any(|name| name.starts_with('.')) => {
                names.iter().map(|(name, target)| (name.as_str(), target)).collect()
            }
            exports => vec![(".", exports)],
        };
        let targets = names.into_iter();
        targets.filter_map(|(name, target)| Some((name, vec![chosen(target, how)?]))).collect()
    }
}

/// The first of several targets that TypeScript would take.
fn chosen<'a>(target: &'a Value, how: &str) -> Option<&'a str> {
    match target {
        Value::String(path) => Some(path),
        Value::Array(targets) => targets.iter().find_map(|target| chosen(target, how)),
        Value::Object(targets) => {
            let applies = |when: &str| matches!(when, "types" | "node" | "default") || when == how;
            let mut targets = targets.iter().filter(|(when, _)| applies(when));
            targets.find_map(|(_, target)| chosen(target, how))
        }
        _ => None,
    }
}

/// Whether TypeScript finds code at a path in `package.json`, given the files of the package. For
/// `index.js`, that can be in `index.ts`.
fn is_code(path: &str, has: impl Fn(&str) -> bool) -> bool {
    let file = path.strip_prefix("./").unwrap_or(path);
    has(file) || without_ending(file).is_some_and(|stem| code_for(stem, &has).is_some())
}

/// The code with a certain path, except for how it ends. For a folder, that is its `index.ts`.
fn code_for(path: &str, has: impl Fn(&str) -> bool) -> Option<String> {
    let path = path.trim_end_matches('/');
    let index = if path.is_empty() { "index".into() } else { format!("{path}/index") };
    let paths = [path, &index];
    let mut files =
        paths.iter().flat_map(|path| ENDINGS.iter().map(move |ending| format!("{path}{ending}")));
    files.find(|file| has(file))
}

/// `None` for files that are no code, such as `style.css`. For `index.d.ts`, the `.d` stays.
fn without_ending(file: &str) -> Option<&str> {
    let stem = ENDINGS.iter().find_map(|ending| file.strip_suffix(ending));
    // It may be left out, as in `dist/index`.
    stem.or_else(|| {
        Some(file).filter(|it| !it.rsplit('/').next().unwrap_or_default().contains('.'))
    })
}

impl<'a> Built<'a> {
    /// Guesses what is built into a path in `package.json`, given the name that others import it by
    /// and the files of the package.
    fn find(name: &str, path: &'a str, has: impl Fn(&str) -> bool) -> Option<Built<'a>> {
        let file = path.strip_prefix("./").unwrap_or(path);
        if file.split('/').any(|part| part == "..") {
            return None;
        }
        let stem = without_ending(file)?;
        let stem = stem.strip_suffix(".d").unwrap_or(stem);
        let in_code =
            |path: &str| CODE.iter().find_map(|folder| code_for(&format!("{folder}{path}"), &has));
        // For `dist/web/index`, that is `dist/web/index`, `web/index` or `index`.
        let ends = [0].into_iter().chain(stem.match_indices('/').map(|(slash, _)| slash + 1));
        // Tools that put everything into a few files have their own names for them.
        let name = name.trim_start_matches(['.', '/']);
        let name = if name.is_empty() { "index" } else { name };
        let code =
            ends.into_iter().find_map(|end| in_code(&stem[end..])).or_else(|| in_code(name))?;
        let folders = same_place(file, stem, &code);
        Some(Built { path, code, folders })
    }
}

/// The folders where something is built and where its code is, if TypeScript could have built it.
fn same_place(file: &str, stem: &str, code: &str) -> Option<(String, String)> {
    let kind = |file: &str| {
        ['m', 'c'].into_iter().find(|kind| {
            file.ends_with(&format!(".{kind}ts")) || file.ends_with(&format!(".{kind}js"))
        })
    };
    let code_stem = &code[..code.rfind('.')?];
    if kind(file) != kind(code) {
        return None;
    }
    let ends = |path: &str| -> Vec<usize> {
        // Where each part starts, the last one first.
        let starts = path.rmatch_indices('/').map(|(slash, _)| slash + 1);
        starts.chain([0]).collect()
    };
    let both = ends(stem).into_iter().zip(ends(code_stem));
    let same = both.take_while(|&(a, b)| stem[a..] == code_stem[b..]).last();
    same.map(|(a, b)| (stem[..a].to_owned(), code[..b].to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a package with these files leads to, as `path = code (folder = folder)`. First with
    /// `import`, and then what is different with `require`.
    fn built(manifest: &str, files: &str) -> String {
        let entries: Entries = serde_json::from_str(manifest).unwrap();
        let has = |file: &str| files.split(' ').any(|it| it == file);
        let show = |it: &Built| match &it.folders {
            Some((into, code)) => format!("{} = {} ({into} = {code})", it.path, it.code),
            None => format!("{} = {}", it.path, it.code),
        };
        let by_how = ["import", "require"]
            .map(|how| entries.built(how, has).iter().map(show).collect::<Vec<_>>().join(", "));
        let [import, require] = by_how;
        if import == require { import } else { format!("{import} / {require}") }
    }

    #[test]
    fn finds_the_code_for_what_is_built() {
        let cases = [
            // The first one that is there or that we know the code for.
            (
                r#"{ "main": "dist/index.js" }"#,
                "src/index.ts",
                "dist/index.js = src/index.ts (dist/ = src/)",
            ),
            (
                r#"{ "main": "lib/a.js", "types": "types/a.d.ts" }"#,
                "src/a.ts",
                "types/a.d.ts = src/a.ts (types/ = src/)",
            ),
            (r#"{ "main": "index.ts", "types": "index.d.ts" }"#, "index.ts", ""),
            (r#"{ "main": "index.js" }"#, "index.ts src/index.ts", ""),
            (r#"{ "main": "index" }"#, "index.tsx", ""),
            (r#"{ "types": "./types/index.d.ts" }"#, "types/index.d.ts src/index.ts", ""),
            // The code can be in other places.
            (r#"{ "main": "index.js" }"#, "src/index.ts", "index.js = src/index.ts ( = src/)"),
            (r#"{ "main": "./dist" }"#, "index.ts", "./dist = index.ts"),
            (r#"{ "main": "dist/" }"#, "src/index.ts", "dist/ = src/index.ts"),
            (
                r#"{ "main": "build/esm/a/b.js" }"#,
                "lib/a/b.tsx b.ts",
                "build/esm/a/b.js = lib/a/b.tsx (build/esm/ = lib/)",
            ),
            (
                r#"{ "main": "dist/src/index.js" }"#,
                "src/index.js",
                "dist/src/index.js = src/index.js (dist/ = )",
            ),
            (r#"{ "main": "dist/web.js" }"#, "src/web/index.ts", "dist/web.js = src/web/index.ts"),
            // TypeScript would not have built these from it.
            (r#"{ "main": "dist/index.mjs" }"#, "src/index.ts", "dist/index.mjs = src/index.ts"),
            (
                r#"{ "main": "dist/index.mjs" }"#,
                "src/index.mts",
                "dist/index.mjs = src/index.mts (dist/ = src/)",
            ),
            (r#"{ "main": "dist/shop.js" }"#, "src/index.ts", "dist/shop.js = src/index.ts"),
            // Nothing that we know the code of.
            (r#"{ "main": "dist/shop.js" }"#, "src/main.ts", ""),
            (r#"{ "main": "../core/index.js" }"#, "src/index.ts index.ts", ""),
            (
                r#"{ "exports": { ".": "./dist/style.css", "./*": "./dist/*.js" } }"#,
                "src/style.ts src/index.ts",
                "",
            ),
            ("{}", "src/index.ts", ""),
            // Only the exports count if there are any.
            (r#"{ "main": "dist/index.js", "exports": "./src/index.ts" }"#, "src/index.ts", ""),
            (
                r#"{ "exports": { "types": "./dist/a.d.ts", "default": "./dist/b.js" } }"#,
                "src/a.ts src/b.ts",
                "./dist/a.d.ts = src/a.ts (dist/ = src/)",
            ),
            (
                r#"{ "exports": { "browser": "./dist/a.js", "default": "./dist/b.js" } }"#,
                "src/a.ts src/b.ts",
                "./dist/b.js = src/b.ts (dist/ = src/)",
            ),
            (
                r#"{ "exports": { ".": [null, { "types": "./dist/a.d.ts" }], "./b": "./dist/shop-b.js", "./c": null } }"#,
                "src/a.ts src/b/index.ts src/c.ts",
                "./dist/a.d.ts = src/a.ts (dist/ = src/), ./dist/shop-b.js = src/b/index.ts",
            ),
            (
                r#"{ "exports": { "import": { "types": "./dist/a.d.ts" }, "require": { "types": "./dist/a.d.cts" } } }"#,
                "src/a.ts",
                "./dist/a.d.ts = src/a.ts (dist/ = src/) / ./dist/a.d.cts = src/a.ts",
            ),
        ];
        for (manifest, files, expected) in cases {
            assert_eq!(built(manifest, files), expected, "{manifest} with {files}");
        }
    }

    /// Each open `package.json` makes the server slower.
    #[test]
    #[cfg(unix)]
    fn changes_only_what_somebody_needs() {
        use std::fs;
        use std::os::unix::fs::symlink;

        use plat_model::LangId;

        let home = std::env::temp_dir().join(format!("plat-leads-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let shown = |name: &str, files: &[(&str, &str)]| {
            let root = home.join(name);
            let both = r#"{ "name": "both", "exports": { "import": "./dist/a.js", "require": "./dist/a.cjs" } }"#;
            let own =
                [("both/package.json", both), ("both/tsconfig.json", "{}"), ("both/src/a.ts", "")];
            for (file, text) in own.iter().chain(files) {
                let path = root.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            fs::create_dir_all(root.join("app/node_modules")).unwrap();
            symlink(root.join("both"), root.join("app/node_modules/both")).unwrap();
            let folder = Folder::read(&root, &[LangId::TypeScript]).unwrap();
            let shown = Leads::new(&folder).for_all(&folder);
            let shown: Vec<&str> = shown.keys().map(RelPath::as_str).collect();
            shown.join(" ").replace("both/node_modules/.plat/tsconfig", "*")
        };
        let node = r#"{ "extends": "@tsconfig/node22/tsconfig.json" }"#;
        let (import, module) = ("import { a } from 'both';", r#"{ "type": "module" }"#);
        let with = "app/node_modules/both/package.json app/tsconfig.json *.code.json *.json";
        let without = "app/tsconfig.json *.code.json *.json";
        type Case<'a> = (&'a [(&'a str, &'a str)], &'a str);
        let cases: [Case; 7] = [
            (
                &[("app/a.ts", import), ("app/package.json", "{}"), ("app/tsconfig.json", node)],
                with,
            ),
            (
                &[("app/a.ts", import), ("app/package.json", "{}"), ("app/tsconfig.json", "{}")],
                without,
            ),
            (
                &[("app/a.ts", import), ("app/package.json", module), ("app/tsconfig.json", node)],
                without,
            ),
            (
                &[("app/a.cts", import), ("app/package.json", module), ("app/tsconfig.json", node)],
                with,
            ),
            (
                &[("app/a.mts", import), ("app/package.json", "{}"), ("app/tsconfig.json", node)],
                without,
            ),
            // Nobody needs it, or only in a place where it is not installed.
            (&[("app/a.ts", ""), ("app/package.json", "{}"), ("app/tsconfig.json", node)], ""),
            (&[("a.ts", import), ("app/package.json", "{}"), ("app/tsconfig.json", node)], ""),
        ];
        for (test, (files, expected)) in cases.into_iter().enumerate() {
            assert_eq!(shown(&test.to_string(), files), expected, "{files:?}");
        }
        let _ = fs::remove_dir_all(&home);
    }
}

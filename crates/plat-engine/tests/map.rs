//! From a folder to a map, on `ts-mini` and `csharp-mini` in `fixtures/repos`. The second one also
//! has a web page in TypeScript.

#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use camino::Utf8PathBuf;
use plat_engine::{
    Answers, Folder, Graph, Health, LanguageServer, Links, Map, Places, Wires, references, resolve,
    scene, wires,
};
use plat_langs::{roslyn_program, typescript_program};
use plat_lsp::{RelPath, ServerSpec};
use plat_model::{LangId, NodeId, RefKind, Tile};
use plat_store::{Saved, Store};

fn manifest(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn folder(name: &str) -> Folder {
    read(&manifest("fixtures/repos").join(name))
}

fn read(path: &Path) -> Folder {
    Folder::read(path, &[LangId::TypeScript, LangId::CSharp]).unwrap()
}

/// A copy of `csharp-mini`, because loading its projects leaves files behind.
fn copy(name: &str) -> Folder {
    let copy = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&copy);
    copy_folder(&manifest("fixtures/repos/csharp-mini"), &copy);
    read(&copy)
}

fn copy_folder(from: &Path, to: &Path) {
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
fn spec(lang: LangId) -> ServerSpec {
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

fn server(lang: LangId) -> LanguageServer {
    LanguageServer { lang, spec: spec(lang), mapper: None }
}

/// Every block below its container, with how many lines it has and what else its key says.
fn outline(graph: &Graph) -> String {
    let mut out = String::new();
    let mut open = vec![(NodeId::WORKSPACE, 0)];
    while let Some((id, depth)) = open.pop() {
        let node = graph.node(id);
        let name = format!("{:indent$}{}", "", node.name, indent = 2 * depth);
        writeln!(
            out,
            "{name:<25} {:<20}{:>4}  {}",
            format!("{:?}", node.kind),
            node.lines,
            node.key
        )
        .unwrap();
        open.extend(graph.children(id).iter().rev().map(|&child| (child, depth + 1)));
    }
    out
}

#[test]
fn packages_folders_files_and_declarations_become_blocks() {
    insta::assert_snapshot!(outline(&Graph::new(&folder("ts-mini"))));
}

#[test]
fn csharp_has_namespaces_instead_of_folders_and_files() {
    insta::assert_snapshot!(outline(&Graph::new(&folder("csharp-mini"))));
}

#[test]
fn says_what_is_missing() {
    let health = Health::check(&folder("ts-mini"), &Links::default());
    let lodash = "lodash is not installed, so wires will be missing. Run `npm install`, then \
                  refresh the map.";
    assert_eq!(health.missing, [lodash]);
    assert_eq!(health.warnings, ["One file is not on the map: Python is not supported yet."]);
    let health = Health::check(&folder("csharp-mini"), &Links::default());
    assert_eq!(health.missing, [""; 0]);
    assert_eq!(health.warnings, ["One file is not on the map: Razor is not supported yet."]);
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_text() {
    // Visual Studio puts one at the start of many files. Servers do not count it.
    let copy = copy("marked");
    let root = copy.workspace.root();
    for file in ["App/Program.cs", "web/package.json", "App/App.csproj"] {
        let text = fs::read_to_string(root.join(file)).unwrap();
        fs::write(root.join(file), format!("\u{feff}{text}")).unwrap();
    }
    let marked = read(root.as_std_path());
    let program = RelPath::new("App/Program.cs");
    assert_eq!(marked.sources[&program].text, copy.sources[&program].text);
    assert_eq!(outline(&Graph::new(&marked)), outline(&Graph::new(&copy)));
}

#[test]
fn contents_lie_inside_their_block_and_below_its_name() {
    let folder = folder("ts-mini");
    let graph = Graph::new(&folder);
    let tiles = scene(&graph, &Wires::new(), &Places::default());
    assert_eq!(tiles[0].blocks.len(), 5, "one for each package");
    for (index, tile) in tiles.iter().enumerate().skip(1) {
        let around = &tiles[..index];
        let around = around.iter().find(|other| Some(other.id) == tile.parent).unwrap();
        let block = around.blocks.iter().find(|block| block.id == tile.id).unwrap();
        let [left, top, width, height] =
            [block.x, block.y, block.width, block.height].map(f64::from);
        assert!(tile.x >= left && tile.y >= top + f64::from(block.title), "{}", block.name);
        assert!(tile.x + tile.scale * f64::from(tile.width) <= left + width, "{}", block.name);
        assert!(tile.y + tile.scale * f64::from(tile.height) <= top + height, "{}", block.name);
    }
}

fn health(folder: &Folder, answers: &Answers) -> Health {
    Health::check(folder, &Links::new(folder, &Graph::new(folder), answers))
}

/// The wires in each scope, as `scope: from -> to xcount`.
fn list_wires(folder: &Folder, answers: &Answers) -> String {
    let graph = Graph::new(folder);
    let links = Links::new(folder, &graph, answers);
    let wires = wires(&graph, &references(folder, &graph, &links));
    let mut lines = Vec::new();
    for id in graph.ids() {
        for wire in wires.get(&id).into_iter().flatten() {
            let name = |id| graph.node(id).name.as_str();
            let [from, to] = [wire.from, wire.to].map(|end| end.map_or("outside", name));
            lines.push(format!("{}: {from} -> {to} x{}", name(id), wire.count));
        }
    }
    lines.join("\n")
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn wires_connect_blocks_of_the_same_scope() {
    let folder = folder("ts-mini");
    let answers = resolve(&folder, &[server(LangId::TypeScript)], |_| {}).await;
    insta::assert_snapshot!(list_wires(&folder, &answers));
    // It knows where to find `@shop/core`, although that is not installed.
    let lodash = "lodash is not installed, so wires are missing: 1 import leads nowhere. Run `npm \
                  install`, then refresh the map.";
    assert_eq!(health(&folder, &answers).missing, [lodash]);
}

/// What the members in some files implement or override, as `member -> base`.
async fn overrides(folder: Folder, lang: LangId, within: &str) -> Vec<String> {
    let map = Map::new(folder, vec![server(lang)], &Saved::default());
    let map = map.with_answers(&map.search(&[lang], |_| {}).await);
    let graph = map.graph();
    let name = |id: NodeId| {
        format!("{}.{}", graph.node(graph.container(id).unwrap()).name, graph.node(id).name)
    };
    let members = graph.ids().filter(|&id| graph.children(id).is_empty());
    let members = members.filter(|&id| graph.node(id).key.to_string().contains(within));
    let mut found = Vec::new();
    for id in members {
        for relation in map.relations(id).uses {
            let mut kinds = relation.kinds.keys();
            if kinds.any(|kind| matches!(kind, RefKind::Implements | RefKind::Override)) {
                found.push(format!("{} -> {}", name(id), name(relation.other)));
            }
        }
    }
    found
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers` and the .NET 10 SDK"]
async fn members_lead_to_what_they_implement() {
    let expected = [
        "Discount.name -> Rule.name",
        "Discount.apply -> Rule.apply",
        "Coupon.apply -> Discount.apply",
        "gift.apply -> Rule.apply",
    ];
    assert_eq!(overrides(folder("ts-mini"), LangId::TypeScript, "rules.ts").await, expected);
    let expected = ["Discount.Apply -> IPriceRule.Apply"];
    assert_eq!(overrides(copy("overrides"), LangId::CSharp, "Pricing").await, expected);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers` and the .NET 10 SDK"]
async fn a_folder_can_mix_languages() {
    let folder = copy("mixed");
    let servers = [LangId::TypeScript, LangId::CSharp].map(server);
    let answers = resolve(&folder, &servers, |_| {}).await;
    insta::assert_snapshot!(list_wires(&folder, &answers));
    // Without the page in Razor, and without the packages, which nobody has restored.
    let health = health(&folder, &answers);
    assert_eq!((health.missing.len(), health.warnings.len()), (1, 1));

    // It was not asked about names that are nowhere in the folder. It would have said so.
    let program = &folder.sources[&RelPath::new("App/Program.cs")];
    let (_, given) = answers.by_file().find(|(file, _)| file.as_str() == "App/Program.cs").unwrap();
    let sites = program.facts.sites.iter().zip(given);
    let left_out = sites.filter(|(_, answer)| answer.is_none());
    let left_out: Vec<_> = left_out.map(|(site, _)| site.span.of(&program.text)).collect();
    assert_eq!(left_out, ["order", "Console", "WriteLine", "order"]);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers` and the .NET 10 SDK"]
async fn a_saved_map_is_as_good_as_a_new_one() {
    let root = copy("saved").workspace.root().to_owned();
    let store = Store::new(root.with_file_name("saved-maps").as_std_path(), root.as_std_path());
    store.save(&Saved::default()).unwrap();
    let open = |saved: &Saved| {
        let servers = [LangId::TypeScript, LangId::CSharp].map(server);
        Map::new(read(root.as_std_path()), servers.to_vec(), saved)
    };
    let search = async |map: Map| {
        let map = map.with_answers(&map.search(&map.outdated(), |_| {}).await);
        assert_eq!(map.outdated(), []);
        map
    };
    // Loading C# projects writes files. Those must not look like a change.
    let first = search(open(&Saved::default())).await;
    store.save(&first.saved()).unwrap();
    let again = open(&store.load().unwrap());
    assert_eq!(again.outdated(), []);
    assert_eq!(again.tiles(), first.tiles());
    assert_eq!(again.health(), first.health());

    // A type that others refer to moves to another file, and a file in each language is new.
    let order = root.join("Core/Order.cs");
    let text = fs::read_to_string(&order).unwrap();
    fs::remove_file(&order).unwrap();
    fs::write(root.join("Core/Moved.cs"), text).unwrap();
    let more = "namespace Shop;\nclass Sale { Order? order; }";
    fs::write(root.join("Core/Sale.cs"), more).unwrap();
    let more = "import { total } from './total';\nexport const twice = () => 2 * total([]);";
    fs::write(root.join("web/src/twice.ts"), more).unwrap();
    let changed = open(&store.load().unwrap());
    assert_eq!(changed.outdated(), [LangId::TypeScript, LangId::CSharp]);
    let (kept, fresh) = tokio::join!(search(changed), search(open(&Saved::default())));
    // Where the wires run is another matter: in the saved map, blocks have kept their places.
    let wires = |map: &Map| -> Vec<_> {
        let ends = |tile: &Tile| -> Vec<_> {
            tile.wires.iter().map(|wire| (wire.from, wire.to, wire.count)).collect()
        };
        map.tiles().iter().map(|tile| (tile.id, ends(tile))).collect()
    };
    assert_eq!(wires(&kept), wires(&fresh));
    assert_ne!(wires(&kept), wires(&first));
    assert_eq!(kept.health(), fresh.health());
}

/// A folder with these files, next to those of other tests.
fn write(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

const STRICT: &str =
    r#"{ "compilerOptions": { "module": "esnext", "moduleResolution": "bundler" } }"#;

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn says_why_imports_lead_nowhere() {
    let missing = async |name: &str, files: &[(&str, &str)]| {
        let folder = read(&write(name, files));
        let answers = resolve(&folder, &[server(LangId::TypeScript)], |_| {}).await;
        health(&folder, &answers).missing.join("\n")
    };
    let mixed = [
        (
            "package.json",
            r#"{ "dependencies": { "plain": "1", "react": "1", "@shop/core": "1" } }"#,
        ),
        ("pnpm-lock.yaml", ""),
        ("tsconfig.json", STRICT),
        // Nobody can help it that this one has no types.
        ("node_modules/plain/package.json", r#"{ "name": "plain", "main": "index.js" }"#),
        ("node_modules/plain/index.js", "exports.plain = () => {};"),
        ("core/package.json", r#"{ "name": "@shop/core" }"#),
        ("core/index.ts", "export const total = 1;"),
        ("docs/package.json", r#"{ "dependencies": { "astro": "1" } }"#),
        ("docs/package-lock.json", "{}"),
        ("docs/index.ts", "import { page } from 'astro';"),
        ("state.ts", "export { useState } from 'react';\nexport const here = 1;"),
        (
            "main.ts",
            "import { plain } from 'plain';\nimport { useRef, useMemo as memo } from 'react';\n\
             import { useState, here } from './state';\nimport { total } from '@shop/core';\n\
             import { store } from '@/store';\nimport fs from 'fs';\n\
             import logo from './logo.svg';\nimport 'react/register';\n\
             const late = () => import('react');",
        ),
    ];
    let archived = [
        ("package.json", r#"{ "dependencies": { "react": "1" } }"#),
        ("yarn.lock", ""),
        (".pnp.cjs", ""),
        ("main.ts", "import { useRef } from 'react';"),
    ];
    // One that is there, but whose `package.json` leads to files that are ignored.
    let built = [
        (".gitignore", "dist"),
        ("tsconfig.json", STRICT),
        ("node_modules/@shop/core/package.json", r#"{ "types": "../../../core/dist/index.d.ts" }"#),
        ("core/package.json", r#"{ "name": "@shop/core" }"#),
        ("core/index.ts", "export const total = 1;"),
        ("core/dist/index.d.ts", "export declare const total = 1;"),
        ("web/package.json", r#"{ "name": "web" }"#),
        ("web/main.ts", "import { total } from '@shop/core';"),
    ];
    let before_that = &built.iter().filter(|(file, _)| !file.contains("dist/"));
    let unbuilt: Vec<_> = before_that.clone().copied().collect();
    let (mixed, archived, built, unbuilt) = tokio::join!(
        missing("imports-mixed", &mixed),
        missing("imports-archived", &archived),
        missing("imports-built", &built),
        missing("imports-unbuilt", &unbuilt),
    );
    insta::assert_snapshot!([mixed, archived, built.clone()].join("\n\n"));
    assert_eq!(built, unbuilt);
}

#[test]
fn a_few_missing_packages_are_no_reason_to_doubt_the_map() {
    let check = |known: usize| {
        let mut code = "import { gone } from 'gone';\n".to_owned();
        (0..known).for_each(|n| writeln!(code, "import {{ a{n} }} from './known';").unwrap());
        let manifest = r#"{ "dependencies": { "gone": "1" } }"#;
        let root = write("tolerated", &[("package.json", manifest), ("main.ts", &code)]);
        let health = Health::check(&read(&root), &Links::default());
        (health.missing.len(), health.warnings.len())
    };
    assert_eq!(check(98), (1, 0));
    assert_eq!(check(99), (0, 1));
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn does_not_warn_about_imports_that_are_fine() {
    let files = [
        ("package.json", r#"{ "dependencies": { "typed": "1", "@shop/core": "1" } }"#),
        ("tsconfig.json", STRICT),
        // The types of this one come from somebody else.
        ("node_modules/@types/typed/index.d.ts", "export declare const typed: number;"),
        // Nobody has written down that this one is needed, and it has no types.
        ("node_modules/loose/index.js", "exports.loose = 1;"),
        ("node_modules/@shop/core/package.json", r#"{ "types": "../../../core/setup.ts" }"#),
        ("core/package.json", r#"{ "name": "@shop/core" }"#),
        // It has no names to import, so the server leads nowhere.
        ("core/setup.ts", "console.log('ready');"),
        (
            "main.ts",
            "import { typed } from 'typed';\nimport { loose } from 'loose';\nimport '@shop/core';",
        ),
    ];
    let folder = read(&write("imports-fine", &files));
    assert_eq!(Health::check(&folder, &Links::default()).missing, [""; 0]);
    let answers = resolve(&folder, &[server(LangId::TypeScript)], |_| {}).await;
    assert_eq!(health(&folder, &answers).missing, [""; 0]);
}

/// What the blocks without others in them use, as `block -> other`.
async fn uses(folder: Folder) -> Vec<String> {
    let map = Map::new(folder, vec![server(LangId::TypeScript)], &Saved::default());
    let map = map.with_answers(&map.search(&[LangId::TypeScript], |_| {}).await);
    let graph = map.graph();
    let key = |id: NodeId| {
        let key = graph.node(id).key.to_string().replace('`', "");
        key.rsplit_once(':').unwrap().1.to_owned()
    };
    let blocks = graph.ids().filter(|&id| graph.children(id).is_empty());
    let uses = blocks
        .flat_map(|id| map.relations(id).uses.into_iter().map(move |other| (id, other.other)));
    let mut uses: Vec<String> =
        uses.map(|(from, to)| format!("{} -> {}", key(from), key(to))).collect();
    uses.sort_unstable();
    uses
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn each_file_goes_by_the_rules_of_its_own_project() {
    let alias = r#"{ "compilerOptions": { "module": "esnext", "moduleResolution": "bundler",
                     "paths": { "~/*": ["./src/*"] } }, "include": ["src"] }"#;
    let store = "export interface Store { load(): void }";
    // More than stay loaded, each with an `~` of its own. The one at the top contains them all.
    let mut files = vec![
        ("jsconfig.json".to_owned(), r#"{ "exclude": ["loose"] }"#),
        ("start.js".to_owned(), "import './p0/src/main';"),
        // Nothing covers these.
        ("loose/run.ts".to_owned(), "import { part } from './part';\npart();"),
        ("loose/part.ts".to_owned(), "export function part() {}"),
        ("core/tsconfig.json".to_owned(), alias),
        ("core/src/store.ts".to_owned(), store),
    ];
    for n in 0..40 {
        let main = "import { Store } from '../../core/src/store';\nimport { size } from '~/size';\n\
                    export class Disk implements Store { load() { size(); } }";
        files.push((format!("p{n}/tsconfig.json"), alias));
        files.push((format!("p{n}/src/main.ts"), main));
        files.push((format!("p{n}/src/size.ts"), "export function size() {}"));
        // Only the project at the top covers this one.
        files.push((format!("p{n}/build.js"), "import { size } from './src/size';\nsize();"));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let found = uses(read(&write("many-projects", &files))).await;
    let alone = ["start.js/ -> p0/src/main.ts/", "loose/run.ts/ -> loose/part.ts/part()."];
    let mut expected = alone.map(str::to_owned).to_vec();
    for n in 0..40 {
        let load = format!("p{n}/src/main.ts/Disk#load().");
        expected.push(format!("p{n}/build.js/ -> p{n}/src/size.ts/size()."));
        expected.push(format!("{load} -> core/src/store.ts/Store#load()."));
        expected.push(format!("{load} -> p{n}/src/size.ts/size()."));
    }
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn a_file_that_the_server_refuses_does_not_cost_the_others() {
    let main = "import { type Options, size } from './size';\nimport App from './App.vue';\n\
                const Module = (options: Options) => (target: unknown) => {};\n\
                @Module({ create: () => size() }) export class Main {}";
    let files = [
        ("tsconfig.json", STRICT),
        // Nobody brings along what it takes to read this one.
        ("App.vue", "<script>\nexport default {}\n</script>"),
        ("main.ts", main),
        ("size.ts", "export function size() {}\nexport interface Options { create(): void }"),
    ];
    let expected = [
        "main.ts/Main#create(). -> size.ts/Options#create().",
        "main.ts/Main#create(). -> size.ts/size().",
        "main.ts/Module(). -> size.ts/Options#",
    ];
    let found = uses(read(&write("refused", &files))).await;
    assert_eq!(found, expected);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn a_package_that_one_place_finds_is_not_lost() {
    let link = r#"{ "types": "../../../../core/index.ts" }"#;
    let needs = r#"{ "dependencies": { "@shop/core": "1" } }"#;
    let import = "import { total } from '@shop/core';";
    let files = [
        ("tsconfig.json", STRICT),
        ("core/package.json", r#"{ "name": "@shop/core" }"#),
        ("core/index.ts", "export const total = 1;"),
        ("web/package.json", needs),
        ("web/node_modules/@shop/core/package.json", link),
        ("web/main.ts", import),
        ("docs/package.json", needs),
        ("docs/main.ts", import),
    ];
    let folder = read(&write("imports-partly", &files));
    let answers = resolve(&folder, &[server(LangId::TypeScript)], |_| {}).await;
    let expected = "@shop/core is not installed, so wires are missing: 1 import leads nowhere. Run \
                    `npm install` in `docs`, then refresh the map.";
    assert_eq!(health(&folder, &answers).missing, [expected]);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn wires_stay_when_somebody_deletes_the_packages() {
    let files = [
        ("package.json", r#"{ "dependencies": { "box": "1", "@shop/core": "1" } }"#),
        ("tsconfig.json", STRICT),
        ("node_modules/box/package.json", r#"{ "types": "index.d.ts" }"#),
        ("node_modules/box/index.d.ts", "export declare function use<T>(make: () => T): T;"),
        ("node_modules/@shop/core/package.json", r#"{ "types": "../../../core/index.ts" }"#),
        ("core/package.json", r#"{ "name": "@shop/core" }"#),
        ("core/index.ts", "export interface Rule { apply(): void }"),
        (
            "order.ts",
            "export class Order { total() {} }\nexport const make = () => new Order();\n\
             export interface Paper { size: number }\n\
             export const printer = () => (paper: Paper) => {};",
        ),
        (
            "main.ts",
            "import { use } from 'box';\nimport type { Rule } from '@shop/core';\n\
             import { make, printer } from './order';\n\
             export function first() { use(make).total(); }\n\
             export function print() { use(printer)({ size: 1 }); }\n\
             export class Coupon implements Rule { apply() {} }",
        ),
    ];
    let root = write("deleted", &files);
    let store = Store::new(&root.with_file_name("deleted-maps"), &root);
    store.save(&Saved::default()).unwrap();
    let open = || Map::new(read(&root), vec![server(LangId::TypeScript)], &store.load().unwrap());
    let search = async || {
        let map = open();
        let map = map.with_answers(&map.search(&map.outdated(), |_| {}).await);
        store.save(&map.saved()).unwrap();
        map
    };
    // What the functions and members use.
    let uses = |map: &Map| -> Vec<String> {
        let graph = map.graph();
        let name = |id: NodeId| {
            let around = graph.container(id).unwrap();
            format!("{}.{}", graph.node(around).name, graph.node(id).name)
        };
        let leaves = graph.ids().filter(|&id| graph.children(id).is_empty());
        let uses = leaves.flat_map(|id| {
            let uses = map.relations(id).uses.into_iter();
            uses.map(move |used| format!("{} -> {}", name(id), name(used.other)))
        });
        let mut uses: Vec<String> = uses.collect();
        uses.sort_unstable();
        uses
    };
    let before = search().await;
    let through_packages = [
        "Coupon.apply -> Rule.apply",
        "main.ts.first -> Order.total",
        "main.ts.print -> Paper.size",
    ];
    let known = uses(&before);
    assert!(through_packages.iter().all(|it| known.iter().any(|use_| use_ == it)), "{known:?}");
    assert_eq!(before.health().missing, [""; 0]);

    fs::remove_dir_all(root.join("node_modules")).unwrap();
    let map = search().await;
    assert_eq!(uses(&map), known);
    let expected = [
        "@shop/core and box are not installed, so wires may be missing: 2 imports lead nowhere. Run \
         `npm install`, then refresh the map.",
        "Files that have not changed still have their old wires.",
    ];
    assert_eq!(map.health().missing, expected);
    let lost = before.health().resolved - map.health().resolved;
    assert_eq!(lost, 3, "`use`, which leads outside, and its import");
    assert_eq!(open().outdated(), [], "nobody has to look again");
    assert_eq!(open().health(), map.health());

    // The next search does not know either, and what is new has no old wires.
    let more = "import { use } from 'box';\nimport { make } from './order';\n\
                export function second() { use(make).total(); }";
    fs::write(root.join("more.ts"), more).unwrap();
    let map = search().await;
    let second = |map: &Map| uses(map).iter().any(|it| it == "more.ts.second -> Order.total");
    assert!(known.iter().all(|it| uses(&map).contains(it)));
    assert!(!second(&map));
    assert_eq!(map.health().missing.len(), 2);

    for (file, text) in &files[2..5] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), text).unwrap();
    }
    let map = search().await;
    assert!(second(&map));
    assert_eq!(map.health().missing, [""; 0]);
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn a_server_that_fails_does_not_stop_the_others() {
    let folder = folder("csharp-mini");
    let mut broken = server(LangId::CSharp);
    broken.spec.program = "no-such-program".into();
    let answers = resolve(&folder, &[broken, server(LangId::TypeScript)], |_| {}).await;
    let expected = [
        "web: main.ts -> total.ts x2",
        "main.ts: shown -> outside x1",
        "total.ts: outside -> total x2",
    ];
    assert_eq!(list_wires(&folder, &answers), expected.join("\n"));
    let health = health(&folder, &answers);
    assert!(health.missing[0].starts_with("There are no wires for C#: cannot run"));
    assert!(health.resolved < health.references / 2, "{health:?}");
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers`"]
async fn the_server_downloads_nothing() {
    // By default it has npm install type packages for plain JavaScript, and so tells the
    // registry what a project depends on. It would keep them in one of these folders.
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-downloads");
    let _ = fs::remove_dir_all(&cache);
    fs::create_dir_all(&cache).unwrap();
    let mut server = server(LangId::TypeScript);
    for variable in ["LOCALAPPDATA", "XDG_CACHE_HOME", "HOME"] {
        server.spec.env.push((variable, cache.clone().into()));
    }

    let folder = folder("ts-mini");
    let answers = resolve(&folder, &[server], |_| {}).await;
    assert!(answers.by_file().count() > 0);
    // It starts such work on the side, after the first answers.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let left: Vec<_> = fs::read_dir(&cache).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(left, Vec::<PathBuf>::new());
}

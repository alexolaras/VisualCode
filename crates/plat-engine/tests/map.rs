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
    let warnings = |name| Health::check(&folder(name), &Links::default()).warnings.join("\n");
    insta::assert_snapshot!(warnings("ts-mini"));
    assert_eq!(warnings("csharp-mini"), "One file is not on the map: Razor is not supported yet.");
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
    assert_eq!(health(&folder, &answers).warnings.len(), 2, "the same as before");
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
    assert_eq!(health(&folder, &answers).warnings.len(), 2);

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
    assert!(health.warnings[0].starts_with("There are no wires for C#: cannot run"));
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

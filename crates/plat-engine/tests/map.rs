//! From a folder to a map, on `fixtures/repos/ts-mini`.

#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use plat_engine::{Folder, Graph, Health, Wires, references, resolve, scene, wires};
use plat_langs::typescript_program;
use plat_model::{LangId, NodeId};

fn manifest(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn folder() -> Folder {
    Folder::read(&manifest("fixtures/repos/ts-mini"), &[LangId::TypeScript]).unwrap()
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
            "{name:<24}{:<20}{:>4}  {}",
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
    insta::assert_snapshot!(outline(&Graph::new(&folder())));
}

#[test]
fn says_what_is_missing() {
    let health = Health::check(&folder(), None);
    insta::assert_snapshot!(health.warnings.join("\n"));
}

#[test]
fn contents_lie_inside_their_block_and_below_its_name() {
    let folder = folder();
    let graph = Graph::new(&folder);
    let tiles = scene(&graph, &Wires::new());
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

#[tokio::test]
#[ignore = "needs `npm ci` in `servers`"]
async fn wires_connect_blocks_of_the_same_scope() {
    let folder = folder();
    let packages = dunce(manifest("servers/node_modules"));
    let program = typescript_program(&packages).into();
    let spec = plat_langs::server(LangId::TypeScript, program);
    let answers = resolve(&folder, LangId::TypeScript, spec, None, |_| {}).await.unwrap();
    assert_eq!(answers.warning, None);

    let graph = Graph::new(&folder);
    let wires = wires(&graph, &references(&folder, &graph, &answers));
    let mut lines = Vec::new();
    for id in graph.ids() {
        for wire in wires.get(&id).into_iter().flatten() {
            let [scope, from, to] = [id, wire.from, wire.to].map(|id| &graph.node(id).name);
            lines.push(format!("{scope}: {from} -> {to} x{}", wire.count));
        }
    }
    insta::assert_snapshot!(lines.join("\n"));
}

#[tokio::test]
#[ignore = "needs `npm ci` in `servers`"]
async fn the_server_downloads_nothing() {
    // By default it has npm install type packages for plain JavaScript, and so tells the
    // registry what a project depends on. It would keep them in one of these folders.
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-downloads");
    let _ = fs::remove_dir_all(&cache);
    fs::create_dir_all(&cache).unwrap();
    let packages = dunce(manifest("servers/node_modules"));
    let mut spec = plat_langs::server(LangId::TypeScript, typescript_program(&packages).into());
    for variable in ["LOCALAPPDATA", "XDG_CACHE_HOME", "HOME"] {
        spec.env.push((variable, cache.clone().into()));
    }

    let folder = folder();
    let answers = resolve(&folder, LangId::TypeScript, spec, None, |_| {}).await.unwrap();
    assert!(answers.by_file().count() > 0);
    // It starts such work on the side, after the first answers.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let left: Vec<_> = fs::read_dir(&cache).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(left, Vec::<PathBuf>::new());
}

/// Windows marks canonical paths with `\\?\`, which not every program understands.
fn dunce(path: PathBuf) -> camino::Utf8PathBuf {
    let path = path.canonicalize().unwrap().into_os_string().into_string().unwrap();
    path.strip_prefix(r"\\?\").unwrap_or(&path).into()
}

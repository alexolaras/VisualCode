//! The map view is written in another language, so the packed form is a contract.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use plat_model::{NodeId, Tile, TileBlock, TileLine, TileWire};

/// `ui/src/map/tile.test.ts` reads the same file. If this fails, you changed
/// the format: change the reader too, then run with `UPDATE_FIXTURES=1`.
#[test]
fn packs_tiles_the_way_the_view_reads_them() {
    let block = |id, x, name: &str, signature: &str, style| TileBlock {
        x,
        y: -8,
        width: 184,
        height: 40,
        title: 32,
        style,
        id: NodeId(id),
        name: name.into(),
        signature: signature.into(),
    };
    let first = Tile {
        id: NodeId(7),
        parent: None,
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        width: 432,
        height: 40,
        blocks: vec![block(8, 0, "main", "", 1), block(9, 248, "größe→", "(π: number)", 2)],
        wires: vec![
            TileWire { from: None, to: Some(0), count: 2, line: 2 },
            TileWire { from: Some(0), to: Some(1), count: 3, line: 1 },
        ],
        lines: vec![
            TileLine { ends: [1472, 96, 1601, 96], before: None },
            TileLine { ends: [1601, 96, 1984, 96], before: Some(0) },
            TileLine { ends: [-96, 96, 0, 96], before: None },
        ],
    };
    let second = Tile {
        id: NodeId(8),
        parent: Some(NodeId(7)),
        x: 12.5,
        y: 30.25,
        scale: 0.1,
        blocks: vec![block(10, 0, "", ": string", 3)],
        wires: vec![],
        lines: vec![],
        ..first.clone()
    };
    let mut bytes = Vec::new();
    first.encode(&mut bytes);
    assert_eq!(bytes.len() % 4, 0, "the next tile must stay aligned");
    second.encode(&mut bytes);

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/scene/tiles.bin");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        fs::write(&path, &bytes).unwrap();
    }
    assert!(bytes == fs::read(&path).unwrap(), "the packed form of a tile has changed");
}

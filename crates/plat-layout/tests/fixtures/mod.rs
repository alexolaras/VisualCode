//! Ten real scopes, see `fixtures/layout/README.md`.

use std::fs;
use std::path::Path;

use plat_layout::{Point, Size};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Scope {
    #[serde(skip)]
    pub(crate) name: String,
    blocks: Vec<Block>,
    pub(crate) wires: Vec<(usize, usize)>,
    /// Where ELK puts each block.
    #[allow(dead_code, reason = "not all tests compare with it")]
    pub(crate) elk: Vec<(i32, i32)>,
}

#[derive(Deserialize)]
struct Block {
    width: i32,
    height: i32,
}

impl Scope {
    pub(crate) fn sizes(&self) -> Vec<Size> {
        self.blocks.iter().map(|block| Size { width: block.width, height: block.height }).collect()
    }
}

pub(crate) fn scopes() -> Vec<Scope> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/layout");
    let mut paths: Vec<_> =
        fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.retain(|path| path.extension().is_some_and(|extension| extension == "json"));
    paths.sort();
    let load = |path: &Path| {
        let scope: Scope = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        Scope { name: path.file_stem().unwrap().to_string_lossy().into_owned(), ..scope }
    };
    paths.iter().map(|path| load(path)).collect()
}

/// Stands for a list of positions.
pub(crate) fn fingerprint(positions: &[Point]) -> u64 {
    let numbers = positions.iter().flat_map(|point| [point.x, point.y]);
    numbers.fold(0xcbf2_9ce4_8422_2325, |hash: u64, number| {
        (hash ^ number as u64).wrapping_mul(0x100_0000_01b3)
    })
}

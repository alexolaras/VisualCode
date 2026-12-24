//! Lays out ten real scopes and compares them with ELK, the best known layered layout library.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::time::Instant;

use plat_layout::quality::{crossings, wire_length};
use plat_layout::{GRID, Point, Size, seed};
use proptest::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Scope {
    #[serde(skip)]
    name: String,
    blocks: Vec<Block>,
    wires: Vec<(usize, usize)>,
    /// Where ELK puts each block.
    elk: Vec<(i32, i32)>,
}

#[derive(Deserialize)]
struct Block {
    width: i32,
    height: i32,
}

impl Scope {
    fn sizes(&self) -> Vec<Size> {
        self.blocks.iter().map(|block| Size { width: block.width, height: block.height }).collect()
    }
}

fn scopes() -> Vec<Scope> {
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

#[test]
fn about_as_readable_as_elk() {
    let mut report = String::from(
        "scope                    crossings: elk   ours  ratio   length ratio   size         time\n",
    );
    let mut worst: f64 = 0.0;
    for scope in scopes() {
        let sizes = scope.sizes();
        let started = Instant::now();
        let layout = seed(&sizes, &scope.wires);
        let time = started.elapsed();
        let elk: Vec<_> = scope.elk.iter().map(|&(x, y)| Point { x, y }).collect();
        let theirs = crossings(&sizes, &elk, &scope.wires);
        let ours = crossings(&sizes, &layout.positions, &scope.wires);
        let ratio = ours as f64 / theirs.max(1) as f64;
        let length = wire_length(&sizes, &layout.positions, &scope.wires) as f64
            / wire_length(&sizes, &elk, &scope.wires) as f64;
        worst = worst.max(ratio);
        report += &format!(
            "{:<28}{theirs:>10}{ours:>7}{ratio:>7.2}{length:>15.2}   {:>5}x{:<6} {time:.1?}\n",
            scope.name, layout.size.width, layout.size.height,
        );
    }
    println!("{report}");
    assert!(worst <= 1.3, "{report}");
}

/// Two machines must draw the same map. CI runs this on all three platforms.
///
/// If you change the algorithm on purpose, update the numbers. Maps that
/// people already have are not affected, because their positions are stored.
#[test]
fn the_same_everywhere() {
    let fingerprint = |positions: &[Point]| {
        let numbers = positions.iter().flat_map(|point| [point.x, point.y]);
        numbers.fold(0xcbf2_9ce4_8422_2325, |hash: u64, number| {
            (hash ^ number as u64).wrapping_mul(0x100_0000_01b3)
        })
    };
    let actual: Vec<_> = scopes()
        .iter()
        .map(|scope| {
            (scope.name.clone(), fingerprint(&seed(&scope.sizes(), &scope.wires).positions))
        })
        .collect();
    let actual: Vec<_> = actual.iter().map(|(name, hash)| (name.as_str(), *hash)).collect();
    assert_eq!(actual, EXPECTED, "{actual:#x?}");
}

const EXPECTED: [(&str, u64); 10] = [
    ("012-src", 0xcc57_066f_96cd_a4e5),
    ("018-fonts", 0xae07_3a8d_b50e_9905),
    ("024-TTDDialog", 0xbdf7_dcd1_5130_b825),
    ("036-Portal_tsx_37", 0x85e4_7cc8_47cc_513d),
    ("047-excalidraw", 0x5871_57c8_7939_a345),
    ("070-Collab_tsx_151", 0x7647_324b_c915_4e4d),
    ("098-types", 0x5002_684e_ec0f_1505),
    ("133-components", 0xdd73_4698_ca5a_6ba5),
    ("229-icons", 0x7370_9727_fc0f_5275),
    ("278-App_tsx_488", 0x0ff4_f243_c6d1_3dbd),
];

fn blocks() -> impl Strategy<Value = Vec<Size>> {
    let size =
        (1..6, 1..40).prop_map(|(width, height)| Size { width: 40 * width, height: 11 * height });
    prop::collection::vec(size, 1..30)
}

proptest! {
    #[test]
    fn every_layout_is_sound(
        blocks in blocks(),
        wires in prop::collection::vec((any::<prop::sample::Index>(), any::<prop::sample::Index>()), 0..60),
        shuffle in any::<u64>(),
    ) {
        let mut wires: Vec<_> = wires.iter().map(|(a, b)| (a.index(blocks.len()), b.index(blocks.len()))).collect();
        let layout = seed(&blocks, &wires);

        for (i, (at, size)) in layout.positions.iter().zip(&blocks).enumerate() {
            prop_assert!(at.x % GRID == 0 && at.y % GRID == 0, "block {} is off the grid at {:?}", i, at);
            prop_assert!(at.x >= 0 && at.y >= 0);
            prop_assert!(at.x + size.width <= layout.size.width && at.y + size.height <= layout.size.height);
            for (other, other_size) in layout.positions.iter().zip(&blocks).take(i) {
                let apart = at.x + size.width <= other.x || other.x + other_size.width <= at.x
                    || at.y + size.height <= other.y || other.y + other_size.height <= at.y;
                prop_assert!(apart, "block {} at {:?} overlaps one at {:?}", i, at, other);
            }
        }

        // Wires lead to the right, unless they are reported as part of a cycle.
        for &(from, to) in wires.iter().filter(|(from, to)| from != to) {
            let to_the_right = layout.positions[from].x < layout.positions[to].x;
            prop_assert_eq!(to_the_right, !layout.backward.contains(&(from, to)), "{} -> {}", from, to);
        }

        // Wires come out of hash maps, so their order must not matter.
        wires.extend(wires.clone());
        let keys: Vec<u64> = (1..=wires.len() as u64).map(|i| i.wrapping_mul(shuffle | 1).rotate_left(29)).collect();
        let mut shuffled: Vec<_> = keys.into_iter().zip(wires).collect();
        shuffled.sort_unstable();
        let shuffled: Vec<_> = shuffled.into_iter().map(|(_, wire)| wire).collect();
        prop_assert_eq!(seed(&blocks, &shuffled), layout);
    }
}

#[test]
fn an_empty_scope_is_fine() {
    assert_eq!(seed(&[], &[]).size, Size::default());
}

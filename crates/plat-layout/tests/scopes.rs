//! Lays out ten real scopes and compares them with ELK, the best known layered layout library.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::time::Instant;

use plat_layout::quality::{crossings, wire_length};
use plat_layout::{GRID, Layout, Place, Point, Size, anchored, seed};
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

/// Takes every fifth block out of each scope and puts it back in, which is as if someone had
/// written a fifth of the code after the map was made.
#[test]
fn stays_readable_while_code_is_added() {
    let mut report = String::from(
        "scope                     blocks  added   crossings: new   kept   length ratio   time\n",
    );
    let mut worst: f64 = 0.0;
    for scope in scopes() {
        let sizes = scope.sizes();
        let is_new = |block: usize| block % 5 == 2;
        let old: Vec<usize> = (0..sizes.len()).filter(|&block| !is_new(block)).collect();
        let index = |block: usize| old.binary_search(&block).ok();
        let old_sizes: Vec<Size> = old.iter().map(|&block| sizes[block]).collect();
        let old_wires: Vec<_> =
            scope.wires.iter().filter_map(|&(a, b)| Some((index(a)?, index(b)?))).collect();
        let before = seed(&old_sizes, &old_wires);
        let place =
            |block| index(block).map_or(Place::New, |old| Place::Here(before.positions[old]));
        let places: Vec<Place> = (0..sizes.len()).map(place).collect();

        let started = Instant::now();
        let after = anchored(&sizes, &places, &scope.wires);
        let time = started.elapsed();
        for (block, place) in places.iter().enumerate() {
            let stayed = *place == Place::Here(after.positions[block]);
            assert!(stayed || *place == Place::New, "block {block} moved");
        }
        let best = seed(&sizes, &scope.wires);
        let measure = |layout: &Layout| {
            (
                crossings(&sizes, &layout.positions, &scope.wires),
                wire_length(&sizes, &layout.positions, &scope.wires),
            )
        };
        let ((best_crossings, best_length), (crossings, length)) =
            (measure(&best), measure(&after));
        worst = worst.max(crossings as f64 / best_crossings.max(1) as f64);
        report += &format!(
            "{:<25}{:>7}{:>7}{best_crossings:>17}{crossings:>7}{:>15.2}   {time:.1?}\n",
            scope.name,
            sizes.len(),
            sizes.len() - old.len(),
            length as f64 / best_length as f64,
        );
    }
    println!("{report}");
    assert!(worst <= 2.0, "{report}");
}

fn blocks() -> impl Strategy<Value = Vec<Size>> {
    let size =
        (1..6, 1..40).prop_map(|(width, height)| Size { width: 40 * width, height: 11 * height });
    prop::collection::vec(size, 1..30)
}

fn overlaps(layout: &Layout, blocks: &[Size]) -> Option<(usize, usize)> {
    let area = |block: usize| (layout.positions[block], blocks[block]);
    let pairs = (0..blocks.len()).flat_map(|a| (0..a).map(move |b| (a, b)));
    pairs.into_iter().find(|&(a, b)| {
        let ((at, size), (other, other_size)) = (area(a), area(b));
        at.x < other.x + other_size.width
            && other.x < at.x + size.width
            && at.y < other.y + other_size.height
            && other.y < at.y + size.height
    })
}

type Wires = Vec<(prop::sample::Index, prop::sample::Index)>;

proptest! {
    #[test]
    fn blocks_with_a_place_stay_there(
        blocks in blocks(),
        wires in any::<Wires>(),
        is_new in prop::collection::vec(any::<bool>(), 30),
        grown in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let mut blocks = blocks;
        let mut wires: Vec<_> = wires.iter().map(|(a, b)| (a.index(blocks.len()), b.index(blocks.len()))).collect();
        let first = seed(&blocks, &wires);
        let places: Vec<_> = first.positions.iter().map(|&at| Place::Here(at)).collect();
        // Opening a map again changes nothing.
        prop_assert_eq!(&anchored(&blocks, &places, &wires).positions, &first.positions);
        prop_assert_eq!(&anchored(&blocks, &vec![Place::New; blocks.len()], &wires), &first);

        let places: Vec<_> =
            places.iter().zip(&is_new).map(|(&at, is_new)| if *is_new { Place::New } else { at }).collect();
        if let Some(grown) = grown {
            let block = grown.index(blocks.len());
            blocks[block].height += 200;
        }
        let layout = anchored(&blocks, &places, &wires);
        prop_assert_eq!(overlaps(&layout, &blocks), None);
        for (block, (at, size)) in layout.positions.iter().zip(&blocks).enumerate() {
            prop_assert!(at.x % GRID == 0 && at.y % GRID == 0 && at.x >= 0 && at.y >= 0);
            prop_assert!(at.x + size.width <= layout.size.width && at.y + size.height <= layout.size.height);
            if let Place::Here(place) = places[block] {
                prop_assert_eq!(at.x, place.x);
                prop_assert!(at.y == place.y || grown.is_some() && at.y > place.y);
            }
        }
        wires.reverse();
        prop_assert_eq!(anchored(&blocks, &places, &wires), layout);
    }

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
        }
        prop_assert_eq!(overlaps(&layout, &blocks), None);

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

/// A block that comes back, as after switching branches, gets its old place. But it does not take
/// that from a block that has moved in since.
#[test]
fn a_returning_block_pushes_nobody_away() {
    let block = Size { width: 80, height: 40 };
    let (old, other) = (Point { x: 0, y: 80 }, Point { x: 400, y: 0 });
    let layout = anchored(&[block; 2], &[Place::Before(old), Place::Here(other)], &[]);
    assert_eq!(layout.positions, [old, other]);
    let layout = anchored(&[block; 2], &[Place::Before(old), Place::Here(old)], &[]);
    assert_eq!(layout.positions[1], old);
    assert_eq!(overlaps(&layout, &[block; 2]), None);
}

#[test]
fn an_empty_scope_is_fine() {
    assert_eq!(seed(&[], &[]).size, Size::default());
}

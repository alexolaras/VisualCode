//! What must be true of the ways of wires, in ten real scopes and in any other.

#![allow(clippy::unwrap_used)]

mod fixtures;

use std::collections::BTreeSet;

use fixtures::{fingerprint, scopes};
use plat_layout::quality::{clarity, crossings};
use plat_layout::{FINE, Line, Place, Point, Routes, Size, anchored, route, seed};
use proptest::prelude::*;

type Ends = Vec<(prop::sample::Index, prop::sample::Index)>;

fn blocks() -> impl Strategy<Value = Vec<Size>> {
    let size =
        (3..12, 4..60).prop_map(|(width, height)| Size { width: 40 * width, height: 8 * height });
    prop::collection::vec(size, 1..40)
}

fn wires(ends: &Ends, blocks: usize) -> Vec<(usize, usize)> {
    ends.iter().map(|(from, to)| (from.index(blocks), to.index(blocks))).collect()
}

/// The lines of a wire, beginning at the block that its bundle shares.
fn way(routes: &Routes, wire: usize) -> Vec<Line> {
    let mut way = Vec::new();
    let mut next = routes.wires[wire];
    while let Some(line) = next {
        way.push(routes.lines[line as usize]);
        next = routes.lines[line as usize].before;
    }
    way.reverse();
    way
}

/// Whether a wire touches a block where wires may: in the middle of one of its sides.
fn is_at(point: Point, block: usize, blocks: &[Size], positions: &[Point]) -> bool {
    let (at, size) = (positions[block], blocks[block]);
    (point.x == at.x * FINE || point.x == (at.x + size.width) * FINE)
        && point.y == (at.y + size.height / 2) * FINE
}

fn check(
    blocks: &[Size],
    positions: &[Point],
    wires: &[(usize, usize)],
) -> Result<Routes, TestCaseError> {
    let routes = route(blocks, positions, wires);
    prop_assert_eq!(routes.wires.len(), wires.len());
    for (index, &(from, to)) in wires.iter().enumerate() {
        let way = way(&routes, index);
        if from == to {
            prop_assert!(way.is_empty());
            continue;
        }
        let (start, end) = (way[0].start, way[way.len() - 1].end);
        let is = |point, block| is_at(point, block, blocks, positions);
        prop_assert!(is(start, from) && is(end, to) || is(start, to) && is(end, from));
        for pair in way.windows(2) {
            prop_assert_eq!(pair[0].end, pair[1].start);
        }
        for line in &way {
            prop_assert!(line.start.x == line.end.x || line.start.y == line.end.y);
        }
    }
    // So much is free around the contents of every container, but not more.
    let side =
        |far: fn(&Size, &Point) -> i32| blocks.iter().zip(positions).map(|(a, b)| far(a, b)).max();
    let width = side(|size, at| at.x + size.width).unwrap_or(0);
    let height = side(|size, at| at.y + size.height).unwrap_or(0);
    for Point { x, y } in routes.lines.iter().flat_map(|line| [line.start, line.end]) {
        prop_assert!(-10 * FINE <= x && x <= (width + 10) * FINE);
        prop_assert!(-10 * FINE <= y && y <= (height + 10) * FINE);
    }
    Ok(routes)
}

proptest! {
    // Each case is a whole scope, and draws it several times.
    #![proptest_config(ProptestConfig::with_cases(80))]

    #[test]
    fn wires_never_run_through_blocks(blocks in blocks(), ends in prop::collection::vec(any::<(prop::sample::Index, prop::sample::Index)>(), 0..120)) {
        let mut wires = wires(&ends, blocks.len());
        let layout = seed(&blocks, &wires);
        let routes = check(&blocks, &layout.positions, &wires)?;
        prop_assert_eq!(clarity(&blocks, &layout.positions, &wires, &routes).hidden, 0);
        // They come out of hash maps, so their order must not matter.
        wires.reverse();
        let reversed = route(&blocks, &layout.positions, &wires);
        prop_assert_eq!(reversed.lines, routes.lines);
        prop_assert!(reversed.wires.iter().rev().eq(&routes.wires));
    }

    /// Blocks that grow can touch others, so that nothing fits between them.
    #[test]
    fn every_wire_has_a_way_even_if_blocks_have_grown(
        blocks in blocks(),
        ends in prop::collection::vec(any::<(prop::sample::Index, prop::sample::Index)>(), 0..60),
        grown in prop::collection::vec((any::<prop::sample::Index>(), 0..200, 0..200), 0..6),
    ) {
        let wires = wires(&ends, blocks.len());
        let places: Vec<Place> =
            seed(&blocks, &wires).positions.into_iter().map(Place::Here).collect();
        let mut blocks = blocks;
        for (block, width, height) in grown {
            let block = block.index(blocks.len());
            blocks[block].width += width;
            blocks[block].height += height;
        }
        let layout = anchored(&blocks, &places, &wires);
        check(&blocks, &layout.positions, &wires)?;
    }
}

/// The heights or widths at which wires run up or down.
fn tracks(routes: &Routes) -> BTreeSet<i32> {
    let upright = routes.lines.iter().filter(|line| line.start.y != line.end.y);
    upright.map(|line| line.start.x).collect()
}

/// Two columns of blocks with the same size and a gap of 64 between them. The second one begins
/// lower.
fn columns(rows: [usize; 2], lower: i32) -> (Vec<Size>, Vec<Point>) {
    let places = rows.iter().enumerate().flat_map(|(column, &rows)| {
        let (x, top) = (column as i32 * 264, column as i32 * lower);
        (0..rows).map(move |row| Point { x, y: top + row as i32 * 64 })
    });
    let positions: Vec<Point> = places.collect();
    (vec![Size { width: 200, height: 40 }; positions.len()], positions)
}

#[test]
fn all_wires_to_one_block_share_a_track() {
    let (blocks, positions) = columns([6, 1], 0);
    let wires: Vec<_> = (0..6).map(|from| (from, 6)).collect();
    let routes = route(&blocks, &positions, &wires);
    assert_eq!(tracks(&routes).len(), 1, "{routes:?}");
}

#[test]
fn wires_with_nothing_in_common_run_side_by_side() {
    let (blocks, positions) = columns([4, 4], 24);
    // Each one crosses all others, so all of them have to pass the same height.
    let wires = [(0, 7), (1, 6), (2, 5), (3, 4)];
    let routes = route(&blocks, &positions, &wires);
    let tracks = Vec::from_iter(tracks(&routes));
    assert_eq!(tracks.len(), 4);
    assert!(tracks.windows(2).all(|pair| pair[1] - pair[0] == 8 * FINE), "{tracks:?}");
    let clarity = clarity(&blocks, &positions, &wires, &routes);
    assert_eq!((clarity.crossings, clarity.shared), (6, 0));
}

/// Twenty tracks do not fit into a gap of 64 with a distance of 8. But they still have to be apart.
#[test]
fn crowded_wires_move_closer_together() {
    let (blocks, positions) = columns([20, 20], 24);
    let wires: Vec<_> = (0..20).map(|block| (block, 39 - block)).collect();
    let routes = route(&blocks, &positions, &wires);
    let tracks = Vec::from_iter(tracks(&routes));
    assert_eq!(tracks.len(), 20);
    assert!(tracks[0] > 200 * FINE && tracks[19] < 264 * FINE, "{tracks:?}");
    assert_eq!(clarity(&blocks, &positions, &wires, &routes).shared, 0);
}

/// One wire arrives at the height at which the other one leaves, both on the way down and up.
#[test]
fn a_wire_that_leaves_does_not_run_into_one_that_arrives() {
    let (blocks, positions) = columns([3, 3], 0);
    for wires in [[(0, 4), (1, 5)], [(1, 3), (2, 4)]] {
        let routes = route(&blocks, &positions, &wires);
        assert_eq!(clarity(&blocks, &positions, &wires, &routes).shared, 0, "{routes:?}");
    }
}

/// The groups in a real file, `binding.ts` in excalidraw. Several wires want to run at the height at
/// which others enter a block.
#[test]
fn wires_make_room_for_those_that_cannot_move() {
    let areas = [
        (2376, 288, 256, 280),
        (0, 336, 424, 184),
        (488, 360, 400, 440),
        (952, 320, 528, 232),
        (1544, 16, 496, 552),
        (2104, 320, 208, 232),
    ];
    let blocks = areas.map(|(_, _, width, height)| Size { width, height });
    let positions = areas.map(|(x, y, ..)| Point { x, y });
    let all = (0..6).flat_map(|from| (0..6).map(move |to| (from, to)));
    let none = [(0, 1), (0, 2), (0, 3), (0, 5), (5, 1), (5, 2), (5, 3), (5, 4), (2, 1)];
    let wires: Vec<_> = all.filter(|wire| wire.0 != wire.1 && !none.contains(wire)).collect();
    let routes = route(&blocks, &positions, &wires);
    let clarity = clarity(&blocks, &positions, &wires, &routes);
    assert_eq!((clarity.shared, clarity.hidden), (0, 0));
}

#[test]
fn real_wires_are_easy_to_follow() {
    let mut report = String::from(
        "scope                      wires   crossings: straight   routed   on others   behind blocks\n",
    );
    let mut is_clear = true;
    let mut total = (0, 0);
    for scope in scopes() {
        let sizes = scope.sizes();
        let positions = seed(&sizes, &scope.wires).positions;
        let routes = route(&sizes, &positions, &scope.wires);
        let straight = crossings(&sizes, &positions, &scope.wires);
        let clarity = clarity(&sizes, &positions, &scope.wires, &routes);
        let length: i64 = routes.lines.iter().map(length).sum();
        let on_others = clarity.shared as f64 / length as f64;
        report += &format!(
            "{:<26}{:>6}{straight:>22}{:>9}{:>11.2}%{:>16}\n",
            scope.name,
            scope.wires.len(),
            clarity.crossings,
            100.0 * on_others,
            clarity.hidden,
        );
        is_clear &= clarity.hidden == 0 && on_others < 0.1;
        is_clear &= clarity.crossings <= straight + straight / 2;
        total = (total.0 + straight, total.1 + clarity.crossings);
    }
    // They cannot cut corners, and yet they cross less often.
    is_clear &= total.1 <= total.0;
    println!("{report}");
    assert!(is_clear, "{report}");
}

fn length(line: &Line) -> i64 {
    i64::from((line.end.x - line.start.x).abs() + (line.end.y - line.start.y).abs())
}

/// Two machines must draw the same map. CI runs this on all three platforms.
///
/// If you change the algorithm on purpose, update the number. Nothing that people have saved
/// depends on it.
#[test]
fn the_same_everywhere() {
    let ways = scopes().into_iter().flat_map(|scope| {
        let sizes = scope.sizes();
        route(&sizes, &seed(&sizes, &scope.wires).positions, &scope.wires).lines
    });
    let points: Vec<Point> = ways.flat_map(|line| [line.start, line.end]).collect();
    assert_eq!(fingerprint(&points), 0x95c9_33bf_f8f2_c657, "{:#x}", fingerprint(&points));
}

//! What must be true of the ways of wires, in ten real scopes and in any other.

#![allow(clippy::unwrap_used)]

mod fixtures;

use std::collections::BTreeSet;

use fixtures::{fingerprint, scopes};
use plat_layout::quality::{Clarity, clarity, crossings};
use plat_layout::{
    Ends, FINE, Layout, Line, Pins, Place, Point, Routes, Size, anchored, route, seed,
};
use proptest::prelude::*;

fn blocks() -> impl Strategy<Value = Vec<Size>> {
    let size =
        (3..12, 4..60).prop_map(|(width, height)| Size { width: 40 * width, height: 8 * height });
    prop::collection::vec(size, 1..40)
}

type Picks = Vec<(prop::sample::Index, prop::sample::Index)>;

fn picks(count: usize) -> impl Strategy<Value = Picks> {
    prop::collection::vec(any::<(prop::sample::Index, prop::sample::Index)>(), 0..count)
}

/// Some of the wires come from outside, and some lead there.
fn wires(picks: &Picks, blocks: usize) -> Vec<Ends> {
    let end = |pick: &prop::sample::Index| Some(pick.index(blocks + 1)).filter(|&it| it < blocks);
    let wires = picks.iter().map(|(from, to)| (end(from), end(to)));
    wires.filter(|&wire| wire != (None, None)).collect()
}

/// How far the pins are away from the contents at the left, at the right and at the top.
fn room() -> impl Strategy<Value = (i32, i32, i32)> {
    (12..300, 12..300, -60..200)
}

fn pins(blocks: &[Size], positions: &[Point], (left, right, y): (i32, i32, i32)) -> Pins {
    let Size { width, .. } = extent(blocks, positions);
    Pins { left: Point { x: -left, y }, right: Point { x: width + right, y } }
}

/// The size of the whole scope.
fn extent(blocks: &[Size], positions: &[Point]) -> Size {
    let side = |far: fn(&Size, &Point) -> i32| {
        blocks.iter().zip(positions).map(|(size, at)| far(size, at)).max().unwrap_or(0)
    };
    Size { width: side(|size, at| at.x + size.width), height: side(|size, at| at.y + size.height) }
}

fn between(wires: &[Ends]) -> Vec<(usize, usize)> {
    wires.iter().filter_map(|&(from, to)| from.zip(to)).collect()
}

fn inside(wires: &[(usize, usize)]) -> Vec<Ends> {
    wires.iter().map(|&(from, to)| (Some(from), Some(to))).collect()
}

/// The ways of wires that all stay in their scope, and how easy it is to follow them.
fn draw(blocks: &[Size], positions: &[Point], wires: &[(usize, usize)]) -> (Routes, Clarity) {
    let (pins, wires) = (Pins::beside(extent(blocks, positions)), inside(wires));
    let routes = route(blocks, positions, &pins, &wires);
    let clarity = clarity(blocks, positions, &wires, &routes);
    (routes, clarity)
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

fn check(
    blocks: &[Size],
    positions: &[Point],
    pins: &Pins,
    wires: &[Ends],
) -> Result<Routes, TestCaseError> {
    let routes = route(blocks, positions, pins, wires);
    prop_assert_eq!(routes.wires.len(), wires.len());
    // Wires leave in the middle of the right side, and enter in the middle of the left one.
    let side = |block: usize, width: i32| {
        let (at, size) = (positions[block], blocks[block]);
        Point { x: at.x + width, y: at.y + size.height / 2 }
    };
    let fine = |Point { x, y }: Point| Point { x: x * FINE, y: y * FINE };
    for (index, &(from, to)) in wires.iter().enumerate() {
        let way = way(&routes, index);
        if from == to {
            prop_assert!(way.is_empty());
            continue;
        }
        let start = fine(from.map_or(pins.left, |from| side(from, blocks[from].width)));
        let end = fine(to.map_or(pins.right, |to| side(to, 0)));
        let ends = (way[0].start, way[way.len() - 1].end);
        prop_assert!(ends == (start, end) || ends == (end, start), "{:?}", ends);
        for pair in way.windows(2) {
            prop_assert_eq!(pair[0].end, pair[1].start);
        }
        for line in &way {
            prop_assert!(line.start.x == line.end.x || line.start.y == line.end.y);
        }
    }
    // Next to the contents, there is room as far as the pins. Above and below, there is less.
    let Size { height, .. } = extent(blocks, positions);
    let (top, bottom) = ((pins.left.y - 2).min(-10), (pins.left.y + 2).max(height + 10));
    for Point { x, y } in routes.lines.iter().flat_map(|line| [line.start, line.end]) {
        prop_assert!(pins.left.x * FINE <= x && x <= pins.right.x * FINE);
        prop_assert!(top * FINE <= y && y <= bottom * FINE);
    }
    Ok(routes)
}

proptest! {
    // Each case is a whole scope, and draws it several times.
    #![proptest_config(ProptestConfig::with_cases(80))]

    #[test]
    fn wires_never_run_through_blocks(blocks in blocks(), picks in picks(120), room in room()) {
        let mut wires = wires(&picks, blocks.len());
        let Layout { positions, .. } = seed(&blocks, &between(&wires));
        let pins = pins(&blocks, &positions, room);
        let routes = check(&blocks, &positions, &pins, &wires)?;
        prop_assert_eq!(clarity(&blocks, &positions, &wires, &routes).hidden, 0);
        // They come out of hash maps, so their order must not matter.
        wires.reverse();
        let reversed = route(&blocks, &positions, &pins, &wires);
        prop_assert_eq!(reversed.lines, routes.lines);
        prop_assert!(reversed.wires.iter().rev().eq(&routes.wires));
    }

    /// Blocks that grow can touch others, so that nothing fits between them.
    #[test]
    fn every_wire_has_a_way_even_if_blocks_have_grown(
        blocks in blocks(),
        picks in picks(60),
        room in room(),
        grown in prop::collection::vec((any::<prop::sample::Index>(), 0..200, 0..200), 0..6),
    ) {
        let wires = wires(&picks, blocks.len());
        let places = seed(&blocks, &between(&wires)).positions;
        let places: Vec<Place> = places.into_iter().map(Place::Here).collect();
        let mut blocks = blocks;
        for (block, width, height) in grown {
            let block = block.index(blocks.len());
            blocks[block].width += width;
            blocks[block].height += height;
        }
        let Layout { positions, .. } = anchored(&blocks, &places, &between(&wires));
        check(&blocks, &positions, &pins(&blocks, &positions, room), &wires)?;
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
    let (routes, _) = draw(&blocks, &positions, &wires);
    assert_eq!(tracks(&routes).len(), 1, "{routes:?}");
}

#[test]
fn wires_with_nothing_in_common_run_side_by_side() {
    let (blocks, positions) = columns([4, 4], 24);
    // Each one crosses all others, so all of them have to pass the same height.
    let (routes, clarity) = draw(&blocks, &positions, &[(0, 7), (1, 6), (2, 5), (3, 4)]);
    let tracks = Vec::from_iter(tracks(&routes));
    assert_eq!(tracks.len(), 4);
    assert!(tracks.windows(2).all(|pair| pair[1] - pair[0] == 8 * FINE), "{tracks:?}");
    assert_eq!((clarity.crossings, clarity.shared), (6, 0));
}

/// Twenty tracks do not fit into a gap of 64 with a distance of 8. But they still have to be apart.
#[test]
fn crowded_wires_move_closer_together() {
    let (blocks, positions) = columns([20, 20], 24);
    let wires: Vec<_> = (0..20).map(|block| (block, 39 - block)).collect();
    let (routes, clarity) = draw(&blocks, &positions, &wires);
    let tracks = Vec::from_iter(tracks(&routes));
    assert_eq!(tracks.len(), 20);
    assert!(tracks[0] > 200 * FINE && tracks[19] < 264 * FINE, "{tracks:?}");
    assert_eq!(clarity.shared, 0);
}

/// One wire arrives at the height at which the other one leaves, both on the way down and up.
#[test]
fn a_wire_that_leaves_does_not_run_into_one_that_arrives() {
    let (blocks, positions) = columns([3, 3], 0);
    for wires in [[(0, 4), (1, 5)], [(1, 3), (2, 4)]] {
        let (routes, clarity) = draw(&blocks, &positions, &wires);
        assert_eq!(clarity.shared, 0, "{routes:?}");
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
    let (_, clarity) = draw(&blocks, &positions, &wires);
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
        let (routes, clarity) = draw(&sizes, &positions, &scope.wires);
        let straight = crossings(&sizes, &positions, &scope.wires);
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

/// What comes from outside, and what goes there, is the same for a reader as one more block on either
/// side. Each side needs a single track for all of its wires.
#[test]
fn wires_from_outside_share_a_track() {
    let (blocks, positions) = columns([6, 6], 0);
    let into = (0..6).map(|block| (None, Some(block)));
    let out_of = (6..12).map(|block| (Some(block), None));
    let wires: Vec<Ends> = into.chain(out_of).collect();
    let pins = pins(&blocks, &positions, (40, 40, 100));
    let routes = route(&blocks, &positions, &pins, &wires);
    let tracks = Vec::from_iter(tracks(&routes));
    assert!(matches!(tracks[..], [left, right] if left < 0 && right > 464 * FINE), "{tracks:?}");
}

/// Two machines must draw the same map. CI runs this on all three platforms.
///
/// If you change the algorithm on purpose, update the number. Nothing that people have saved
/// depends on it.
#[test]
fn the_same_everywhere() {
    let ways = scopes().into_iter().flat_map(|scope| {
        let sizes = scope.sizes();
        let Layout { positions, size, .. } = seed(&sizes, &scope.wires);
        let mut wires = inside(&scope.wires);
        let some = |step: usize| (0..sizes.len()).step_by(step).map(Some);
        wires.extend(some(2).map(|to| (None, to)).chain(some(3).map(|from| (from, None))));
        route(&sizes, &positions, &Pins::beside(size), &wires).lines
    });
    let points: Vec<Point> = ways.flat_map(|line| [line.start, line.end]).collect();
    assert_eq!(fingerprint(&points), 0x5497_52db_cfc6_081f, "{:#x}", fingerprint(&points));
}

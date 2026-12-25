//! Measures how readable a layout is.

use crate::{Point, Size};

/// Counts pairs of wires that cross when drawn as straight lines.
///
/// Wires that share a block are not counted, since they meet there anyway.
pub fn crossings(blocks: &[Size], positions: &[Point], wires: &[(usize, usize)]) -> usize {
    let lines: Vec<_> =
        wires.iter().map(|&(from, to)| (line(blocks, positions, from, to), from, to)).collect();
    let mut total = 0;
    for (i, (a, from, to)) in lines.iter().enumerate() {
        for (b, other_from, other_to) in &lines[..i] {
            let apart =
                from != other_from && from != other_to && to != other_from && to != other_to;
            total += usize::from(apart && cross(*a, *b));
        }
    }
    total
}

/// The total length of all wires, horizontal and vertical parts added up.
pub fn wire_length(blocks: &[Size], positions: &[Point], wires: &[(usize, usize)]) -> i64 {
    let length = |&(from, to): &(usize, usize)| {
        let (start, end) = line(blocks, positions, from, to);
        i64::from((start.x - end.x).abs()) + i64::from((start.y - end.y).abs())
    };
    wires.iter().map(length).sum()
}

/// From the middle of one side to the middle of the facing side.
fn line(blocks: &[Size], positions: &[Point], from: usize, to: usize) -> (Point, Point) {
    let middle = |block: usize| positions[block].y + blocks[block].height / 2;
    let (left, right) = (
        |block: usize| positions[block].x,
        |block: usize| positions[block].x + blocks[block].width,
    );
    let (start, end) = if right(from) <= left(to) {
        (right(from), left(to))
    } else if right(to) <= left(from) {
        (left(from), right(to))
    } else {
        ((left(from) + right(from)) / 2, (left(to) + right(to)) / 2)
    };
    (Point { x: start, y: middle(from) }, Point { x: end, y: middle(to) })
}

fn cross(a: (Point, Point), b: (Point, Point)) -> bool {
    // Which side of the line through `p` and `q` a point is on.
    let side = |(p, q): (Point, Point), r: Point| {
        let (px, py) = (i64::from(p.x), i64::from(p.y));
        ((i64::from(q.x) - px) * (i64::from(r.y) - py)
            - (i64::from(q.y) - py) * (i64::from(r.x) - px))
            .signum()
    };
    side(a, b.0) * side(a, b.1) < 0 && side(b, a.0) * side(b, a.1) < 0
}

//! Measures how readable a layout is.

use crate::{Ends, FINE, Line, Point, Routes, Size};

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

/// How easy it is to follow wires that have been routed. Lengths are in units of 1 / [`FINE`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Clarity {
    /// Pairs of wires that cross. As in [`crossings`], wires that share a block do not count.
    pub crossings: usize,
    /// The length of wires that runs behind blocks.
    pub hidden: i64,
    /// The length along which such wires lie on top of each other, so that nobody can tell which
    /// one goes where.
    pub shared: i64,
}

/// Measures how easy it is to follow wires.
pub fn clarity(blocks: &[Size], positions: &[Point], wires: &[Ends], routes: &Routes) -> Clarity {
    let way = |last: &Option<u32>| -> Vec<Line> {
        let line = |&line: &u32| routes.lines[line as usize];
        std::iter::successors(*last, |at| line(at).before).map(|at| line(&at)).collect()
    };
    let ways: Vec<Vec<Line>> = routes.wires.iter().map(way).collect();
    let mut clarity = Clarity::default();
    for (index, (way, (from, to))) in ways.iter().zip(wires).enumerate() {
        for line in way {
            let behind = blocks.iter().zip(positions).map(|(size, at)| {
                let left = overlap(range(line, |point| point.x), (at.x, at.x + size.width));
                let top = overlap(range(line, |point| point.y), (at.y, at.y + size.height));
                if left >= 0 && top >= 0 { left + top } else { 0 }
            });
            clarity.hidden += behind.sum::<i64>();
        }
        for (other, (other_from, other_to)) in ways.iter().zip(wires).take(index) {
            let is_same = |end: &Option<usize>, other| end.is_some() && end == other;
            // Wires that share a block meet there anyway, and so do those that share a pin.
            if from == other_from
                || to == other_to
                || is_same(from, other_to)
                || is_same(to, other_from)
            {
                continue;
            }
            let pairs = || way.iter().flat_map(|a| other.iter().map(move |b| (a, b)));
            clarity.crossings += pairs().filter(|(a, b)| lines_cross(a, b)).count();
            clarity.shared += pairs().map(|(a, b)| shared(a, b)).sum::<i64>();
        }
    }
    clarity
}

fn range(line: &Line, side: impl Fn(Point) -> i32) -> (i32, i32) {
    let (a, b) = (side(line.start), side(line.end));
    (a.min(b), a.max(b))
}

/// How much of a line lies between two sides of a block. Negative if it only touches them.
fn overlap((from, to): (i32, i32), (low, high): (i32, i32)) -> i64 {
    let (low, high) = (low * FINE, high * FINE);
    if from == to {
        return if low < from && from < high { 0 } else { -1 };
    }
    let length = i64::from(to.min(high)) - i64::from(from.max(low));
    if length > 0 { length } else { -1 }
}

fn lines_cross(a: &Line, b: &Line) -> bool {
    let crosses = |across: &Line, down: &Line| {
        let ((left, right), (y, other_y)) = (range(across, |it| it.x), range(across, |it| it.y));
        let ((x, other_x), (top, bottom)) = (range(down, |it| it.x), range(down, |it| it.y));
        y == other_y && x == other_x && left < x && x < right && top < y && y < bottom
    };
    crosses(a, b) || crosses(b, a)
}

fn shared(a: &Line, b: &Line) -> i64 {
    let along = |side: fn(Point) -> i32, across: fn(Point) -> i32| {
        let is_level = |line: &Line| across(line.start) == across(line.end);
        if !is_level(a) || !is_level(b) || across(a.start) != across(b.start) {
            return 0;
        }
        let ((from, to), (other_from, other_to)) = (range(a, side), range(b, side));
        i64::from(to.min(other_to) - from.max(other_from)).max(0)
    };
    along(|it| it.x, |it| it.y) + along(|it| it.y, |it| it.x)
}

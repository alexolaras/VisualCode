//! Finds the way of each wire around the blocks of a scope.
//!
//! Wires that begin at the same block run together until they part, like the branches of a tree, and
//! so do wires that end at the same block. Such a tree is a bundle. Every wire is in exactly one.
//!
//! First each bundle takes the shortest way through the gaps between blocks. Corners make a way
//! longer, and so do the bundles that it has to cross. Then those that share a gap get tracks next to
//! each other, see [`crate::tracks`].

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use crate::tracks::{Run, spread};
use crate::{Point, Size};

/// Positions along a wire are multiples of an eighth of a unit, because gaps can be crowded.
pub const FINE: i32 = 8;

/// How far wires keep away from blocks if there is room.
const DISTANCE: i32 = 12;
/// How far they may leave the scope. That much is free around the contents of a container.
const OUTSIDE: i32 = 10;
/// What a corner costs, in units of length.
const CORNER: u64 = 48;
/// What it costs to run where another bundle has to be, for each line of the grid that is crossed.
const TAKEN: u64 = 2 * CORNER;
/// What it costs to cross another bundle.
const CROSS: u64 = 12;
/// Costs are counted this much finer than lengths, to settle what would else be a tie.
const TIE: u64 = 64;

/// The ways of all wires in a scope.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Routes {
    /// Each comes after the one it continues.
    pub lines: Vec<Line>,
    /// The last line of each wire. The others are those that it continues. `None` for a wire from a
    /// block to itself.
    pub wires: Vec<Option<u32>>,
}

/// A straight part of one or more wires. All positions are in units of 1 / [`FINE`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Line {
    pub start: Point,
    pub end: Point,
    /// The line that ends where this one starts, closer to the block that all these wires share.
    pub before: Option<u32>,
}

/// Finds a way for every wire. The order of the wires makes no difference.
///
/// # Panics
/// If a wire refers to a block that does not exist.
pub fn route(blocks: &[Size], positions: &[Point], wires: &[(usize, usize)]) -> Routes {
    let areas: Vec<Area> =
        blocks.iter().zip(positions).map(|(size, at)| Area::new(*at, *size)).collect();
    let grid = Grid::new(&areas);
    let families = bundles(areas.len(), wires);
    let crossings = grid.xs.len() * grid.ys.len();
    let mut used =
        Used { lanes: vec![false; crossings], straight: [vec![0; crossings], vec![0; crossings]] };
    let mut bundles: Vec<Bundle> = families
        .iter()
        .map(|(&Hub { block: hub, .. }, others)| {
            let tree = grid.tree(hub, others, &used);
            let bundle = Bundle { hub, others, tree, grid: &grid, areas: &areas };
            bundle.use_up(&mut used);
            bundle
        })
        .collect();

    let mut runs = Vec::new();
    bundles.iter_mut().for_each(|bundle| bundle.add_runs(&mut runs));
    // Heights first. After that, it is known which wires pass each other between two columns.
    let obstacles: Vec<_> = areas.iter().map(|area| area.fine()).collect();
    let bounds = grid.bounds.fine();
    spread(&mut runs, false, &obstacles, bounds);
    spread(&mut runs, true, &obstacles, bounds);

    let mut lines = Vec::new();
    let mut ends = BTreeMap::new();
    for (hub, bundle) in families.keys().zip(&bundles) {
        for (&other, last) in bundle.others.iter().zip(bundle.draw(&runs, &mut lines)) {
            let wire = if hub.is_start { (hub.block, other) } else { (other, hub.block) };
            ends.insert(wire, last);
        }
    }
    Routes { lines, wires: wires.iter().map(|wire| ends.get(wire).copied()).collect() }
}

/// The block that all wires of a bundle have in common.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Hub {
    block: usize,
    /// Whether they start there. If not, they end there.
    is_start: bool,
}

/// Divides the wires into bundles, with the blocks at the other ends.
///
/// Each wire goes with the larger family: all wires from where it starts, or all wires to where it
/// ends. A function with forty callers then needs one track and not forty.
fn bundles(blocks: usize, wires: &[(usize, usize)]) -> BTreeMap<Hub, Vec<usize>> {
    let mut wires: Vec<_> = wires.iter().copied().filter(|(from, to)| from != to).collect();
    wires.sort_unstable();
    wires.dedup();
    let (mut starts, mut ends) = (vec![0; blocks], vec![0; blocks]);
    for &(from, to) in &wires {
        starts[from] += 1;
        ends[to] += 1;
    }
    let mut bundles: BTreeMap<Hub, Vec<usize>> = BTreeMap::new();
    for (from, to) in wires {
        let is_start = starts[from] >= ends[to];
        let (block, other) = if is_start { (from, to) } else { (to, from) };
        bundles.entry(Hub { block, is_start }).or_default().push(other);
    }
    bundles
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    fn new(at: Point, size: Size) -> Area {
        Area { left: at.x, top: at.y, right: at.x + size.width, bottom: at.y + size.height }
    }

    fn fine(self) -> Area {
        let Area { left, top, right, bottom } = self;
        let [left, top, right, bottom] = [left, top, right, bottom].map(|side| side * FINE);
        Area { left, top, right, bottom }
    }

    /// Where wires leave and enter, on either side.
    fn middle(self) -> i32 {
        (self.top + self.bottom) / 2
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

/// Lines on which wires may run, and where blocks are in the way.
///
/// There is one to the left of each block, which is also one to the right of the blocks before it.
/// Between these, wires run above and below each block, and at the height where it is entered. A
/// place where two such lines meet is called a crossing here, and has a number.
struct Grid {
    bounds: Area,
    xs: Vec<i32>,
    ys: Vec<i32>,
    /// Whether a block is on the way from each crossing to the next one to the right, and to the
    /// next one below.
    blocked: [Vec<bool>; 2],
    /// Where a wire that leaves each block to the left or right first meets the grid. `None` if
    /// another block is too close.
    doors: Vec<[Option<usize>; 2]>,
}

/// A way through the grid that has been found.
#[derive(Clone, Copy)]
struct Step {
    cost: u64,
    /// The crossing before this one, with the direction in which it was left. The start has itself.
    from: usize,
}

impl Grid {
    fn new(areas: &[Area]) -> Grid {
        let width = areas.iter().map(|area| area.right).max().unwrap_or(0);
        let height = areas.iter().map(|area| area.bottom).max().unwrap_or(0);
        let bounds = Area {
            left: -OUTSIDE,
            top: -OUTSIDE,
            right: width + OUTSIDE,
            bottom: height + OUTSIDE,
        };
        let within = |low: i32, high: i32, mut lines: Vec<i32>| {
            lines.iter_mut().for_each(|line| *line = (*line).clamp(low + 2, high - 2));
            lines.sort_unstable();
            lines.dedup();
            lines
        };
        let left = areas.iter().map(|area| area.left - DISTANCE);
        let xs = within(bounds.left, bounds.right, left.chain([bounds.right]).collect());
        let beside = |area: &Area| [area.top - DISTANCE, area.middle(), area.bottom + DISTANCE];
        let ys = within(bounds.top, bounds.bottom, areas.iter().flat_map(beside).collect());

        let mut blocked = [vec![false; xs.len() * ys.len()], vec![false; xs.len() * ys.len()]];
        let position = |lines: &[i32], at: i32| lines.partition_point(|&line| line < at);
        for area in areas {
            // The first and last line that touches the block, and those that run through it.
            let across = |lines: &[i32], low: i32, high: i32| {
                let inside = position(lines, low + 1)..position(lines, high);
                (position(lines, low + 1).saturating_sub(1)..position(lines, high), inside)
            };
            let (over_x, inside_x) = across(&xs, area.left, area.right);
            let (over_y, inside_y) = across(&ys, area.top, area.bottom);
            for y in inside_y {
                for x in over_x.clone() {
                    blocked[0][y * xs.len() + x] = true;
                }
            }
            for y in over_y {
                for x in inside_x.clone() {
                    blocked[1][y * xs.len() + x] = true;
                }
            }
        }

        let door = |area: &Area, side: Side| {
            let y = area.middle();
            let (x, from, to) = match side {
                Side::Right => {
                    let x = position(&xs, area.right + 1);
                    (x, area.right, *xs.get(x)?)
                }
                Side::Left => {
                    let x = position(&xs, area.left).checked_sub(1)?;
                    (x, xs[x], area.left)
                }
            };
            let is_free = !areas.iter().any(|other| {
                other.left < to && from < other.right && other.top < y && y < other.bottom
            });
            is_free.then(|| position(&ys, y) * xs.len() + x)
        };
        let doors =
            areas.iter().map(|area| [door(area, Side::Left), door(area, Side::Right)]).collect();
        Grid { bounds, xs, ys, blocked, doors }
    }

    fn at(&self, crossing: usize) -> Point {
        Point { x: self.xs[crossing % self.xs.len()], y: self.ys[crossing / self.xs.len()] }
    }

    /// The crossings next to one that wires can get to, how far away they are, and whether they are
    /// above or below.
    fn neighbours(&self, crossing: usize) -> impl Iterator<Item = (usize, u64, bool)> {
        let columns = self.xs.len();
        let (x, y) = (crossing % columns, crossing / columns);
        let [sideways, down] = &self.blocked;
        // The parts of the grid around it, each by the crossing where it begins.
        let right = (x + 1 < columns).then_some((crossing, crossing + 1, false));
        let left = (x > 0).then(|| (crossing - 1, crossing - 1, false));
        let below = (y + 1 < self.ys.len()).then_some((crossing, crossing + columns, true));
        let above = (y > 0).then(|| (crossing - columns, crossing - columns, true));
        let parts = [right, left, below, above].into_iter().flatten();
        let here = self.at(crossing);
        parts.filter_map(move |(part, to, is_vertical)| {
            let is_free = !if is_vertical { down[part] } else { sideways[part] };
            let there = self.at(to);
            let length = (there.x - here.x).abs() + (there.y - here.y).abs();
            is_free.then_some((to, length as u64, is_vertical))
        })
    }

    /// The shortest ways from one block to some others.
    fn tree(&self, hub: usize, others: &[usize], used: &Used) -> Tree {
        // Each crossing counts twice: once for wires that arrive sideways, and once for those that
        // arrive from above or below.
        let mut steps: Vec<Option<Step>> = vec![None; 2 * self.xs.len() * self.ys.len()];
        let mut queue = BinaryHeap::new();
        for door in self.doors[hub].into_iter().flatten() {
            steps[2 * door] = Some(Step { cost: 0, from: 2 * door });
            queue.push(Reverse((0, 2 * door)));
        }
        let mut wanted: Vec<bool> = vec![false; self.xs.len() * self.ys.len()];
        let mut left = 0;
        for door in others.iter().flat_map(|&other| self.doors[other]).flatten() {
            left += usize::from(!std::mem::replace(&mut wanted[door], true));
        }
        let middle = self.doors[hub].into_iter().flatten().next().map_or(0, |door| self.at(door).x);
        let width = (self.bounds.right - self.bounds.left).max(1);
        while let Some(Reverse((cost, state))) = queue.pop() {
            if left == 0 {
                break;
            }
            let Some(Step { cost: least, from: previous }) = steps[state] else { continue };
            if least < cost {
                continue;
            }
            let (crossing, was_vertical) = (state / 2, state % 2 == 1);
            if std::mem::replace(&mut wanted[crossing], false) {
                left -= 1;
            }
            // Changing height far away from the hub costs a bit less, so that wires stay together
            // for longer.
            let away = (self.at(crossing).x - middle).abs().min(width);
            let near = (4 - 4 * i64::from(away) / i64::from(width)) as u64;
            for (to, length, is_vertical) in self.neighbours(crossing) {
                // Otherwise, wires would turn around to get out of a crossing.
                if to == previous / 2 {
                    continue;
                }
                let mut cost = cost + length * if is_vertical { TIE + near } else { TIE };
                if is_vertical == was_vertical {
                    let across = used.straight[usize::from(!is_vertical)][crossing];
                    cost += CROSS * TIE * u64::from(across);
                } else {
                    cost += CORNER * TIE;
                }
                if !is_vertical && used.lanes[to.min(crossing)] {
                    cost += TAKEN * TIE;
                }
                let next = 2 * to + usize::from(is_vertical);
                if steps[next].is_none_or(|step| cost < step.cost) {
                    steps[next] = Some(Step { cost, from: state });
                    queue.push(Reverse((cost, next)));
                }
            }
        }
        self.grow(hub, others, &steps)
    }

    /// Joins the ways to each block into a tree.
    fn grow(&self, hub: usize, others: &[usize], steps: &[Option<Step>]) -> Tree {
        let mut tree = Tree::default();
        for &other in others {
            // Wires arrive sideways. If not, there is one more corner.
            let arrival = |door: usize| {
                let sideways = steps[2 * door].map(|step| (step.cost, 2 * door));
                let upright =
                    steps[2 * door + 1].map(|step| (step.cost + CORNER * TIE, 2 * door + 1));
                [sideways, upright].into_iter().flatten().min()
            };
            let doors = self.doors[other].into_iter().flatten().filter_map(arrival);
            let Some((_, last)) = doors.min() else {
                tree.leaves.push(None);
                continue;
            };
            let mut child: Option<usize> = None;
            for crossing in way(steps, last) {
                let known = tree.nodes.contains_key(&crossing);
                let node = tree.nodes.entry(crossing).or_default();
                node.after.extend(child);
                if let Some(child) = child
                    && let Some(child) = tree.nodes.get_mut(&child)
                {
                    child.before = Some(crossing);
                }
                if known {
                    break;
                }
                child = Some(crossing);
            }
            tree.leaves.push(Some(last / 2));
        }
        // The hub has up to two sides. Wires begin at the ones that are in use.
        let doors = self.doors[hub].into_iter().flatten();
        tree.roots = doors
            .filter(|door| tree.nodes.get(door).is_some_and(|it| it.before.is_none()))
            .collect();
        tree
    }
}

/// The crossings on the way to a state, beginning with the last one.
fn way(steps: &[Option<Step>], last: usize) -> Vec<usize> {
    let before = |&state: &usize| steps[state].map(|step| step.from).filter(|&from| from != state);
    let mut way: Vec<usize> = Vec::new();
    for state in std::iter::successors(Some(last), before) {
        let crossing = state / 2;
        // To get around many other wires, it can be cheaper to go in a circle. Nobody wants to see
        // that.
        match way.iter().position(|&known| known == crossing) {
            Some(known) => way.truncate(known + 1),
            None => way.push(crossing),
        }
    }
    way
}

/// The ways of one bundle, from the hub outwards.
#[derive(Default)]
struct Tree {
    /// By crossing.
    nodes: BTreeMap<usize, TreeNode>,
    /// Where wires from the hub enter the grid.
    roots: Vec<usize>,
    /// Where the wire to each of the other blocks leaves it. `None` if there is no way.
    leaves: Vec<Option<usize>>,
}

#[derive(Default)]
struct TreeNode {
    before: Option<usize>,
    after: Vec<usize>,
    /// The horizontal and the vertical run through this crossing.
    runs: [Option<usize>; 2],
}

const HORIZONTAL: usize = 0;
const VERTICAL: usize = 1;

/// What the bundles before this one have used up.
struct Used {
    /// Parts of the grid where wires run at the height at which they enter a block. Those cannot
    /// make room for others. By the crossing to the left of each.
    lanes: Vec<bool>,
    /// How many bundles run straight through each crossing, sideways and up or down.
    straight: [Vec<u32>; 2],
}

/// One bundle with what it is about.
struct Bundle<'a> {
    hub: usize,
    others: &'a [usize],
    tree: Tree,
    grid: &'a Grid,
    areas: &'a [Area],
}

impl Bundle<'_> {
    /// Divides the tree into straight runs, and notes where they meet.
    fn add_runs(&mut self, runs: &mut Vec<Run>) {
        let grid = self.grid;
        let new = |runs: &mut Vec<Run>, crossing: usize, axis: usize| {
            let Point { x, y } = grid.at(crossing);
            let at = if axis == VERTICAL { x } else { y } * FINE;
            runs.push(Run { is_vertical: axis == VERTICAL, at, ..Run::default() });
            runs.len() - 1
        };
        let mut next = self.tree.roots.clone();
        let mut order = Vec::new();
        while let Some(crossing) = next.pop() {
            order.push(crossing);
            for after in self.tree.nodes[&crossing].after.clone() {
                let axis = self.axis(crossing, after);
                let known = self.tree.nodes[&crossing].runs[axis];
                let run = known.unwrap_or_else(|| new(runs, crossing, axis));
                for crossing in [crossing, after] {
                    self.node(crossing).runs[axis] = Some(run);
                }
                next.push(after);
            }
        }
        // The last bit to a block is always horizontal.
        let ports = self.ports();
        for &(block, crossing) in &ports {
            let run = self.tree.nodes[&crossing].runs[HORIZONTAL];
            let run = run.unwrap_or_else(|| new(runs, crossing, HORIZONTAL));
            self.node(crossing).runs[HORIZONTAL] = Some(run);
            runs[run].ports.push(self.port(block, crossing).x);
        }
        for crossing in order {
            let node = &self.tree.nodes[&crossing];
            let [Some(horizontal), Some(vertical)] = node.runs else { continue };
            let here = grid.at(crossing);
            for other in node.before.iter().chain(&node.after) {
                let there = grid.at(*other);
                if there.y == here.y {
                    runs[vertical].turns.push((horizontal, there.x > here.x));
                } else {
                    runs[horizontal].turns.push((vertical, there.y > here.y));
                }
            }
            for &(block, _) in ports.iter().filter(|&&(_, door)| door == crossing) {
                let is_after = self.port(block, crossing).x > here.x * FINE;
                runs[vertical].turns.push((horizontal, is_after));
            }
        }
    }

    /// Notes which parts of the grid this bundle takes.
    fn use_up(&self, used: &mut Used) {
        for (&crossing, node) in &self.tree.nodes {
            for axis in [HORIZONTAL, VERTICAL] {
                let others = node.before.iter().chain(&node.after);
                let along = others.filter(|&&other| self.axis(crossing, other) == axis).count();
                used.straight[axis][crossing] += u32::from(along == 2);
            }
        }
        for (_, door) in self.ports() {
            // Along the straight part that leads to the block.
            let mut next = vec![(door, door)];
            while let Some((crossing, from)) = next.pop() {
                let node = &self.tree.nodes[&crossing];
                for &other in node.before.iter().chain(&node.after) {
                    if other != from && self.axis(crossing, other) == HORIZONTAL {
                        used.lanes[crossing.min(other)] = true;
                        next.push((other, crossing));
                    }
                }
            }
        }
    }

    /// The blocks of this bundle, with the crossing at the door that their wires take.
    fn ports(&self) -> Vec<(usize, usize)> {
        let hub = self.tree.roots.iter().map(|&crossing| (self.hub, crossing));
        let others = self.others.iter().zip(&self.tree.leaves);
        hub.chain(others.filter_map(|(&other, &crossing)| Some((other, crossing?)))).collect()
    }

    /// The point where a wire touches a block if it comes from this crossing.
    fn port(&self, block: usize, crossing: usize) -> Point {
        let area = self.areas[block];
        let x = if self.grid.at(crossing).x < area.left { area.left } else { area.right };
        Point { x: x * FINE, y: area.middle() * FINE }
    }

    fn axis(&self, a: usize, b: usize) -> usize {
        if self.grid.at(a).y == self.grid.at(b).y { HORIZONTAL } else { VERTICAL }
    }

    fn node(&mut self, crossing: usize) -> &mut TreeNode {
        self.tree.nodes.get_mut(&crossing).expect("the crossing is part of the tree")
    }

    /// Adds the lines of all wires. Returns the last one of the wire to each other block.
    fn draw(&self, runs: &[Run], lines: &mut Vec<Line>) -> Vec<u32> {
        let add = |lines: &mut Vec<Line>, start: Point, end: Point, before: Option<u32>| {
            lines.push(Line { start, end, before });
            Some(lines.len() as u32 - 1)
        };
        let at = |crossing: usize| {
            let [horizontal, vertical] = self.tree.nodes[&crossing].runs;
            let Point { x, y } = self.grid.at(crossing);
            Point {
                x: vertical.map_or(x * FINE, |run| runs[run].at),
                y: horizontal.map_or(y * FINE, |run| runs[run].at),
            }
        };
        let mut last = vec![None; self.others.len()];
        let mut next: Vec<(usize, usize, Point, Option<u32>)> = Vec::new();
        for &root in self.tree.roots.iter().rev() {
            next.push((root, HORIZONTAL, self.port(self.hub, root), None));
        }
        while let Some((crossing, axis, start, before)) = next.pop() {
            let node = &self.tree.nodes[&crossing];
            let ends: Vec<usize> = (0..self.others.len())
                .filter(|&other| self.tree.leaves[other] == Some(crossing))
                .collect();
            match (&node.after[..], &ends[..]) {
                // It goes straight on.
                (&[after], []) if self.axis(crossing, after) == axis => {
                    next.push((after, axis, start, before));
                }
                ([], &[other]) if axis == HORIZONTAL => {
                    last[other] =
                        add(lines, start, self.port(self.others[other], crossing), before);
                }
                _ => {
                    let here = at(crossing);
                    let before =
                        if here == start { before } else { add(lines, start, here, before) };
                    for other in ends {
                        let port = self.port(self.others[other], crossing);
                        last[other] = add(lines, here, port, before);
                    }
                    for &after in node.after.iter().rev() {
                        next.push((after, self.axis(crossing, after), here, before));
                    }
                }
            }
        }
        let behind = |(other, last): (&usize, Option<u32>), lines: &mut Vec<Line>| {
            last.unwrap_or_else(|| self.draw_behind(*other, lines))
        };
        self.others.iter().zip(last).map(|wire| behind(wire, lines)).collect()
    }

    /// Blocks can touch, and then there may be no way between them. Such a wire passes behind the
    /// blocks in between.
    fn draw_behind(&self, other: usize, lines: &mut Vec<Line>) -> u32 {
        let (hub, other) = (self.areas[self.hub], self.areas[other]);
        let is_forward = hub.right <= other.left;
        let (start, end) =
            if is_forward { (hub.right, other.left) } else { (hub.left, other.right) };
        let turn = if is_forward { start + DISTANCE } else { start - DISTANCE };
        let points = [
            Point { x: start, y: hub.middle() },
            Point { x: turn, y: hub.middle() },
            Point { x: turn, y: other.middle() },
            Point { x: end, y: other.middle() },
        ];
        let points = points.map(|Point { x, y }| Point { x: x * FINE, y: y * FINE });
        let first = lines.len() as u32;
        for (index, ends) in points.windows(2).enumerate() {
            let before = (index > 0).then(|| first + index as u32 - 1);
            lines.push(Line { start: ends[0], end: ends[1], before });
        }
        lines.len() as u32 - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_in_a_circle_is_cut_short() {
        // Each state is twice the number of its crossing. This way goes 0, 1, 2, 3, 1, 4.
        let mut steps = vec![None; 10];
        for (state, from) in [(0, 0), (2, 0), (4, 2), (6, 4), (3, 6), (8, 3)] {
            steps[state] = Some(Step { cost: 0, from });
        }
        assert_eq!(way(&steps, 8), [4, 1, 0]);
    }
}

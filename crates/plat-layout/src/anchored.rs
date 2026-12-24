use std::collections::BTreeSet;

use crate::coordinates::BLOCK_GAP;
use crate::seed::COLUMN_GAP;
use crate::{GRID, Layout, Point, Size, seed, up_to_grid};

/// What it costs a new block if one of its wires has to lead backwards, in units of length.
const BACKWARD: i64 = 800;

/// What is known about where a block belongs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// Nothing. It was never on the map.
    New,
    /// It is there now, and stays there.
    Here(Point),
    /// It was there, and then gone for a while, as after a switch to another branch. It gets the
    /// place back if that is still free.
    Before(Point),
}

/// Lays out a scope of which some blocks have been on the map already.
///
/// Those stay where they are. Only if one has grown over another, the lower of the two moves down.
/// New blocks go to free places near the blocks they have wires with. The order of the blocks
/// settles every tie, as in [`seed`]. If all blocks are new, this is the same as [`seed`].
///
/// # Panics
/// If a wire refers to a block that does not exist, or if there is not one place for each block.
pub fn anchored(blocks: &[Size], places: &[Place], wires: &[(usize, usize)]) -> Layout {
    assert_eq!(blocks.len(), places.len(), "one place for each block");
    if places.iter().all(|place| *place == Place::New) {
        return seed(blocks, wires);
    }
    let mut neighbours = vec![BTreeSet::new(); blocks.len()];
    for &(from, to) in wires.iter().filter(|(from, to)| from != to) {
        neighbours[from].insert((to, Side::Right));
        neighbours[to].insert((from, Side::Left));
    }

    let mut map = Map { blocks, neighbours, areas: vec![None; blocks.len()] };
    map.keep(places);
    let mut fresh: Vec<usize> =
        (0..blocks.len()).filter(|&block| map.areas[block].is_none()).collect();
    // The best connected one first, so that a chain of new blocks grows out of what is there.
    while let Some((next, _)) = fresh
        .iter()
        .enumerate()
        .max_by_key(|&(at, &block)| (map.placed_neighbours(block).count(), std::cmp::Reverse(at)))
    {
        let block = fresh.remove(next);
        let at = map.best_place(block);
        map.areas[block] = Some(Area::new(at, blocks[block]));
    }

    let areas: Vec<Area> = map.areas.into_iter().flatten().collect();
    let positions: Vec<Point> = areas.iter().map(|area| area.at()).collect();
    let mut backward: Vec<_> =
        wires.iter().copied().filter(|&(from, to)| positions[to].x < positions[from].x).collect();
    backward.sort_unstable();
    backward.dedup();
    let size = Size {
        width: areas.iter().map(|area| area.right).max().unwrap_or(0),
        height: areas.iter().map(|area| area.bottom).max().unwrap_or(0),
    };
    Layout { positions, size, backward }
}

/// Where a neighbour should lie, as seen from the block.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Area {
    fn new(at: Point, size: Size) -> Area {
        Area {
            left: at.x,
            top: at.y,
            right: at.x + up_to_grid(size.width),
            bottom: at.y + up_to_grid(size.height),
        }
    }

    fn at(self) -> Point {
        Point { x: self.left, y: self.top }
    }

    fn middle(self) -> i32 {
        (self.top + self.bottom) / 2
    }

    /// Whether there is less than `gap` between the two.
    fn is_near(self, other: Area, gap: i32) -> bool {
        self.left < other.right + gap
            && other.left < self.right + gap
            && self.top < other.bottom + gap
            && other.top < self.bottom + gap
    }
}

struct Map<'a> {
    blocks: &'a [Size],
    neighbours: Vec<BTreeSet<(usize, Side)>>,
    /// `None` for blocks that have no place yet.
    areas: Vec<Option<Area>>,
}

impl Map<'_> {
    /// Puts blocks where they were, and moves down those that are in the way of a higher one.
    fn keep(&mut self, places: &[Place]) {
        let mut known = Vec::new();
        let mut former = Vec::new();
        for (block, place) in places.iter().enumerate() {
            match *place {
                Place::New => {}
                Place::Here(at) => known.push((at, block)),
                Place::Before(at) => former.push((at, block)),
            }
        }
        known.sort_unstable_by_key(|&(at, block)| (at.y, at.x, block));
        for (at, block) in known {
            let mut area = Area::new(at, self.blocks[block]);
            // Touching is fine for blocks that grew. Moving more than needed is not.
            while let Some(above) = self.placed().find(|other| area.is_near(*other, 0)) {
                area =
                    Area::new(Point { x: at.x, y: above.bottom + BLOCK_GAP }, self.blocks[block]);
            }
            self.areas[block] = Some(area);
        }
        for (at, block) in former {
            let area = Area::new(at, self.blocks[block]);
            if !self.placed().any(|other| area.is_near(other, BLOCK_GAP)) {
                self.areas[block] = Some(area);
            }
        }
    }

    fn placed(&self) -> impl Iterator<Item = Area> {
        self.areas.iter().copied().flatten()
    }

    fn placed_neighbours(&self, block: usize) -> impl Iterator<Item = (Area, Side)> {
        self.neighbours[block].iter().filter_map(|&(other, side)| Some((self.areas[other]?, side)))
    }

    /// The best free place for a block, given all that have one.
    fn best_place(&self, block: usize) -> Point {
        let size = self.blocks[block];
        let neighbours: Vec<(Area, Side)> = self.placed_neighbours(block).collect();
        let edge = self.placed().map(|area| area.right).max().unwrap_or(0);
        // Existing columns, and a new one after the last.
        let mut columns: BTreeSet<i32> = self.placed().map(|area| area.left).collect();
        let (wish, cost): (i32, Box<dyn Fn(Area) -> i64>) = if neighbours.is_empty() {
            // Like the next item in a list: right after the one that comes before it.
            let after = self.last_loose_before(block).unwrap_or(Area {
                left: 0,
                right: 0,
                top: self.placed().map(|area| area.bottom + BLOCK_GAP).max().unwrap_or(0),
                bottom: 0,
            });
            let next = if after.right == 0 { 0 } else { after.right + BLOCK_GAP };
            columns.insert(next);
            let cost = move |area: Area| {
                let wider = i64::from((area.right - edge).max(0));
                let away =
                    i64::from((area.left - next).abs()) + i64::from((area.top - after.top).abs());
                away + 100 * wider
            };
            (after.top, Box::new(cost))
        } else {
            columns.insert(edge + COLUMN_GAP);
            let mut middles: Vec<i32> = neighbours.iter().map(|(area, _)| area.middle()).collect();
            middles.sort_unstable();
            let wish = middles[middles.len() / 2] - size.height / 2;
            (wish, Box::new(move |area| neighbours.iter().map(|&it| wire_cost(area, it)).sum()))
        };
        let options = columns.into_iter().map(|x| Area::new(self.free_place(x, wish, size), size));
        let best = options.min_by_key(|&area| (cost(area), area.top, area.left));
        best.map(Area::at).unwrap_or_default()
    }

    /// The nearest block before this one in the list that has no wires either.
    fn last_loose_before(&self, block: usize) -> Option<Area> {
        let is_loose = |&other: &usize| self.neighbours[other].is_empty();
        (0..block).rev().filter(is_loose).find_map(|other| self.areas[other])
    }

    /// The free place in a column that is closest to a height.
    fn free_place(&self, x: i32, wish: i32, size: Size) -> Point {
        let at = |y| Area::new(Point { x, y }, size);
        let Area { left, right, bottom: height, .. } = at(0);
        let beside = |area: &Area| left < area.right + BLOCK_GAP && area.left < right + BLOCK_GAP;
        let column: Vec<Area> = self.placed().filter(beside).collect();
        let is_free =
            |&y: &i32| y >= 0 && !column.iter().any(|area| at(y).is_near(*area, BLOCK_GAP));
        // Right above or below a block, if not exactly where it should be. All of those are on the
        // grid already.
        let edges =
            column.iter().flat_map(|area| [area.top - height - BLOCK_GAP, area.bottom + BLOCK_GAP]);
        let wish = wish.max(0).div_euclid(GRID) * GRID;
        let options = edges.chain([wish]).filter(is_free);
        let y = options.min_by_key(|&y| ((y - wish).abs(), y));
        Point { x, y: y.expect("there is always room below everything") }
    }
}

/// How bad a wire from an area to a neighbour would be.
fn wire_cost(area: Area, (other, side): (Area, Side)) -> i64 {
    let across = match side {
        Side::Right => other.left - area.right,
        Side::Left => area.left - other.right,
    };
    let backward = if across < 0 { BACKWARD } else { 0 };
    i64::from(across.abs()) + i64::from((area.middle() - other.middle()).abs()) + backward
}

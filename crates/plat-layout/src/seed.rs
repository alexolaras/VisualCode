use crate::coordinates::{BLOCK_GAP, Column};
use crate::ordering::Layered;
use crate::quality::{crossings, wire_length};
use crate::{GRID, Point, Size, cycles, layering};

/// Room between columns for wires to change height.
const COLUMN_GAP: i32 = 64;
/// How much wider than high a scope should be, in tenths.
const ASPECT: i64 = 16;
/// Groups up to this many blocks are cheap enough to try more ways.
const SMALL: usize = 40;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Layout {
    pub positions: Vec<Point>,
    pub size: Size,
    /// The wires that lead backwards. Each of them is part of a cycle.
    pub backward: Vec<(usize, usize)>,
}

/// Lays out a scope that has never been laid out before.
///
/// Wires lead from left to right. The order of the blocks settles every tie,
/// so callers must pass them in an order that does not vary, such as by symbol
/// key. The order of the wires does not matter.
///
/// # Panics
/// If a wire refers to a block that does not exist.
pub fn seed(blocks: &[Size], wires: &[(usize, usize)]) -> Layout {
    let mut wires: Vec<_> = wires.iter().copied().filter(|(from, to)| from != to).collect();
    wires.sort_unstable();
    wires.dedup();
    let back = cycles::reversed(blocks.len(), &wires);
    let forward: Vec<_> = wires
        .iter()
        .zip(&back)
        .map(|(&(from, to), &back)| if back { (to, from) } else { (from, to) })
        .collect();

    let (groups, loose) = connected_groups(blocks.len(), &forward);
    let mut parts: Vec<Part> =
        groups.into_iter().map(|group| Part::arrange(group, blocks, &forward)).collect();
    parts.sort_by_key(|part| std::cmp::Reverse(part.size.height));
    let loose = loose.into_iter().map(|block| Part {
        blocks: vec![(block, Point::default())],
        size: Size {
            width: up_to_grid(blocks[block].width),
            height: up_to_grid(blocks[block].height),
        },
    });

    let mut positions = vec![Point::default(); blocks.len()];
    let loose: Vec<Part> = loose.collect();
    let widest = parts.iter().chain(&loose).map(|part| part.size.width).max().unwrap_or(0);
    let total = area(parts.iter().chain(&loose).map(|part| part.size));
    let width = widest.max((total * ASPECT / 10).isqrt() as i32);
    let mut shelf = Shelf { width, ..Shelf::default() };
    // Blocks without wires go last and stay in order, where they read like a list.
    for (group, gap) in [(parts, COLUMN_GAP), (loose, BLOCK_GAP)] {
        shelf.start_row(BLOCK_GAP);
        for part in group {
            let at = shelf.place(part.size, gap);
            for (block, offset) in part.blocks {
                positions[block] = Point { x: at.x + offset.x, y: at.y + offset.y };
            }
        }
    }
    let backward =
        wires.into_iter().zip(back).filter(|&(_, back)| back).map(|(wire, _)| wire).collect();
    Layout { positions, size: shelf.size, backward }
}

/// The room that boxes need, with the gaps around them.
fn area(sizes: impl Iterator<Item = Size>) -> i64 {
    sizes.map(|size| i64::from(size.width + COLUMN_GAP) * i64::from(size.height + BLOCK_GAP)).sum()
}

fn up_to_grid(length: i32) -> i32 {
    (length + GRID - 1).div_euclid(GRID) * GRID
}

/// Splits the blocks into groups joined by wires, and those without any wire.
fn connected_groups(count: usize, wires: &[(usize, usize)]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut neighbours = vec![Vec::new(); count];
    for &(from, to) in wires {
        neighbours[from].push(to);
        neighbours[to].push(from);
    }
    let mut seen = vec![false; count];
    let (mut groups, mut loose) = (Vec::new(), Vec::new());
    for start in 0..count {
        if neighbours[start].is_empty() {
            loose.push(start);
        } else if !seen[start] {
            seen[start] = true;
            let mut group = vec![start];
            let mut next = 0;
            while let Some(&block) = group.get(next) {
                next += 1;
                for &other in &neighbours[block] {
                    if !std::mem::replace(&mut seen[other], true) {
                        group.push(other);
                    }
                }
            }
            group.sort_unstable();
            groups.push(group);
        }
    }
    (groups, loose)
}

/// Blocks that have been placed relative to each other.
struct Part {
    blocks: Vec<(usize, Point)>,
    size: Size,
}

impl Part {
    /// Lays out one connected group.
    fn arrange(group: Vec<usize>, blocks: &[Size], wires: &[(usize, usize)]) -> Part {
        let index = |block: usize| group.binary_search(&block).ok();
        let edges: Vec<_> =
            wires.iter().filter_map(|&(from, to)| Some((index(from)?, index(to)?))).collect();
        let sizes: Vec<Size> = group.iter().map(|&block| blocks[block]).collect();
        let layer_of = layering::assign(group.len(), &edges);

        // Wires from one block share a lane past other blocks, which keeps large
        // groups compact. With few blocks, separate lanes may cross less.
        let mut best: Option<(i64, Vec<Point>, Size)> = None;
        for share_lanes in [true, false].into_iter().take(if group.len() <= SMALL { 2 } else { 1 })
        {
            let mut graph = Layered::new(&layer_of, &edges, share_lanes);
            for order in graph.good_orders() {
                graph.layers = order;
                let (positions, size) = place(&graph, &sizes);
                let crossings = crossings(&sizes, &positions, &edges) as i64;
                let score = (crossings + 1) * wire_length(&sizes, &positions, &edges);
                if best.as_ref().is_none_or(|(least, ..)| score < *least) {
                    best = Some((score, positions, size));
                }
            }
        }
        let (_, positions, size) = best.expect("there is always at least one order");
        Part { blocks: group.into_iter().zip(positions).collect(), size }
    }
}

/// Turns an order within columns into positions. The first vertices are the
/// blocks, with the given sizes. The others are bends.
fn place(graph: &Layered, sizes: &[Size]) -> (Vec<Point>, Size) {
    let rows = Rows::fold(graph, sizes);
    let tops = Column { graph: &rows.graph, heights: &rows.heights, is_bend: &rows.is_bend }.tops();
    let first = tops.iter().copied().min().unwrap_or(0);
    let mut positions = vec![Point::default(); sizes.len()];
    let mut size = Size::default();
    let mut x = 0;
    for layer in &rows.graph.layers {
        let mut right = x;
        for &row in layer {
            let mut left = x;
            for &vertex in &rows.members[row] {
                // Rounding down keeps the gaps, because they are multiples of the grid too.
                let y = (tops[row] - first).div_euclid(GRID) * GRID;
                positions[vertex] = Point { x: left, y };
                size.height = size.height.max(y + up_to_grid(sizes[vertex].height));
                left += up_to_grid(sizes[vertex].width) + BLOCK_GAP;
            }
            right = right.max(left - BLOCK_GAP);
        }
        size.width = right;
        x = right + COLUMN_GAP;
    }
    (positions, size)
}

/// A layered graph whose tallest columns are folded: several blocks share one row.
struct Rows {
    graph: Layered,
    heights: Vec<i32>,
    is_bend: Vec<bool>,
    /// The blocks in each row. Empty for the bends of wires.
    members: Vec<Vec<usize>>,
}

impl Rows {
    /// The first vertices are the blocks, with the given sizes. The others are bends.
    fn fold(graph: &Layered, sizes: &[Size]) -> Rows {
        let blocks = sizes.len();
        let heights: Vec<i32> = sizes.iter().map(|size| up_to_grid(size.height)).collect();
        let height = |layer: &[usize]| -> i64 {
            layer.iter().filter(|&&v| v < blocks).map(|&v| i64::from(heights[v] + BLOCK_GAP)).sum()
        };
        // A column may be as high as the whole group would be if it were well proportioned.
        let limit = (area(sizes.iter().copied()) * 10 / ASPECT).isqrt().max(1200);

        let mut row_of = vec![0; graph.before.len()];
        let mut rows = Rows {
            graph: Layered { layers: Vec::new(), before: Vec::new(), after: Vec::new() },
            heights: Vec::new(),
            is_bend: Vec::new(),
            members: Vec::new(),
        };
        for layer in &graph.layers {
            let across = (height(layer) + limit - 1) / limit;
            let mut folded = Vec::new();
            for &vertex in layer {
                let is_bend = vertex >= blocks;
                let open = folded.last().copied().filter(|&row: &usize| {
                    !is_bend && !rows.is_bend[row] && (rows.members[row].len() as i64) < across
                });
                let row = open.unwrap_or_else(|| {
                    rows.heights.push(0);
                    rows.is_bend.push(is_bend);
                    rows.members.push(Vec::new());
                    folded.push(rows.heights.len() - 1);
                    rows.heights.len() - 1
                });
                if !is_bend {
                    rows.members[row].push(vertex);
                    rows.heights[row] = rows.heights[row].max(heights[vertex]);
                }
                row_of[vertex] = row;
            }
            rows.graph.layers.push(folded);
        }
        let translate = |lists: &[Vec<usize>]| {
            let mut out = vec![Vec::new(); rows.heights.len()];
            for (vertex, list) in lists.iter().enumerate() {
                out[row_of[vertex]].extend(list.iter().map(|&other| row_of[other]));
            }
            for list in &mut out {
                list.sort_unstable();
                list.dedup();
            }
            out
        };
        (rows.graph.before, rows.graph.after) = (translate(&graph.before), translate(&graph.after));
        rows
    }
}

/// Fills rows from left to right.
#[derive(Default)]
struct Shelf {
    width: i32,
    at: Point,
    size: Size,
}

impl Shelf {
    fn start_row(&mut self, gap: i32) {
        if self.size.height > 0 {
            self.at = Point { x: 0, y: self.size.height + gap };
        }
    }

    fn place(&mut self, size: Size, gap: i32) -> Point {
        if self.at.x > 0 && self.at.x + size.width > self.width {
            self.start_row(BLOCK_GAP);
        }
        let place = self.at;
        self.at.x += size.width + gap;
        self.size.width = self.size.width.max(place.x + size.width);
        self.size.height = self.size.height.max(place.y + size.height);
        place
    }
}

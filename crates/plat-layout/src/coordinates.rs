//! Decides how far down each block goes, once the order in its column is fixed.
//!
//! This is the method of Brandes and Köpf, "Fast and simple horizontal
//! coordinate assignment" (2001). It lines blocks up with the middle one of
//! their neighbours in four ways (towards the previous or next column,
//! favouring the top or the bottom) and takes the average of the middle two.
//! For the step that packs the lines, longest paths replace the original
//! procedure, which has known mistakes.

use crate::ordering::Layered;

pub(crate) struct Column<'a> {
    pub(crate) graph: &'a Layered,
    /// Zero for the bends of long wires.
    pub(crate) heights: &'a [i32],
    pub(crate) is_bend: &'a [bool],
}

pub(crate) const BLOCK_GAP: i32 = 24;
const BEND_GAP: i32 = 8;

impl Column<'_> {
    /// The top of each vertex.
    pub(crate) fn tops(&self) -> Vec<i32> {
        let places = self.graph.places();
        let blocked = self.edges_across_long_wires(&places);
        let mut layouts = Vec::with_capacity(4);
        for forward in [true, false] {
            for from_top in [true, false] {
                let line = self.line_up(forward, from_top, &places, &blocked);
                layouts.push(self.pack(&line, from_top));
            }
        }
        // Shift all four onto the one that takes the least room.
        let extent = |centers: &[i32]| {
            let top =
                (0..centers.len()).map(|v| centers[v] - self.heights[v] / 2).min().unwrap_or(0);
            let bottom =
                (0..centers.len()).map(|v| centers[v] + self.heights[v] / 2).max().unwrap_or(0);
            (top, bottom)
        };
        let extents: Vec<_> = layouts.iter().map(|centers| extent(centers)).collect();
        let smallest =
            extents.iter().copied().min_by_key(|(top, bottom)| bottom - top).unwrap_or_default();
        for (index, centers) in layouts.iter_mut().enumerate() {
            let from_top = index % 2 == 0;
            let shift = if from_top {
                smallest.0 - extents[index].0
            } else {
                smallest.1 - extents[index].1
            };
            centers.iter_mut().for_each(|center| *center += shift);
        }
        (0..self.heights.len())
            .map(|vertex| {
                let mut centers = [0, 1, 2, 3].map(|layout: usize| layouts[layout][vertex]);
                centers.sort_unstable();
                (centers[1] + centers[2]).div_euclid(2) - self.heights[vertex] / 2
            })
            .collect()
    }

    /// The distance between the centers of a vertex and the one below it.
    fn separation(&self, above: usize, below: usize) -> i32 {
        let gap = match (self.is_bend[above], self.is_bend[below]) {
            (false, false) => BLOCK_GAP,
            (true, true) => BEND_GAP,
            _ => 2 * BEND_GAP,
        };
        (self.heights[above] + self.heights[below]) / 2 + gap
    }

    /// Edges that cross the middle part of a long wire. Lining up along them
    /// would put a kink into the long wire.
    fn edges_across_long_wires(&self, places: &[usize]) -> Vec<(usize, usize)> {
        let mut blocked = Vec::new();
        for pair in self.graph.layers.windows(2) {
            let last = pair[0].len().saturating_sub(1);
            let (mut scanned, mut from) = (0, 0);
            for (place, &vertex) in pair[1].iter().enumerate() {
                let middle = self.graph.before[vertex]
                    .first()
                    .filter(|&&other| self.is_bend[vertex] && self.is_bend[other])
                    .map(|&other| places[other]);
                if middle.is_none() && place + 1 < pair[1].len() {
                    continue;
                }
                let to = middle.unwrap_or(last);
                for &vertex in &pair[1][scanned..=place] {
                    for &other in &self.graph.before[vertex] {
                        if places[other] < from || places[other] > to {
                            blocked.push((other, vertex));
                        }
                    }
                }
                (scanned, from) = (place + 1, to);
            }
        }
        blocked.sort_unstable();
        blocked
    }

    /// Joins vertices into lines that should end up at the same height. Gives
    /// each vertex the first vertex of its line.
    fn line_up(
        &self,
        forward: bool,
        from_top: bool,
        places: &[usize],
        blocked: &[(usize, usize)],
    ) -> Vec<usize> {
        let mut line: Vec<usize> = (0..self.heights.len()).collect();
        let mut taken = vec![false; self.heights.len()];
        let layers = &self.graph.layers;
        for step in 1..layers.len() {
            let (index, neighbours) = if forward {
                (step, &self.graph.before)
            } else {
                (layers.len() - 1 - step, &self.graph.after)
            };
            // Lines must not cross, so each may only start beyond the previous one.
            let mut limit: Option<usize> = None;
            for i in 0..layers[index].len() {
                let vertex = layers[index][if from_top { i } else { layers[index].len() - 1 - i }];
                let mut others = neighbours[vertex].clone();
                others.sort_unstable_by_key(|&other| places[other]);
                if others.is_empty() {
                    continue;
                }
                let (low, high) = ((others.len() - 1) / 2, others.len() / 2);
                for middle in if from_top { [low, high] } else { [high, low] } {
                    let other = others[middle];
                    let edge = if forward { (other, vertex) } else { (vertex, other) };
                    let free = limit.is_none_or(|limit| {
                        if from_top { places[other] > limit } else { places[other] < limit }
                    });
                    if free && !taken[other] && blocked.binary_search(&edge).is_err() {
                        line[vertex] = line[other];
                        taken[other] = true;
                        limit = Some(places[other]);
                        break;
                    }
                }
            }
        }
        line
    }

    /// Places whole lines as close together as the blocks on them allow.
    fn pack(&self, line: &[usize], from_top: bool) -> Vec<i32> {
        let count = self.heights.len();
        let mut below: Vec<Vec<(usize, i32)>> = vec![Vec::new(); count];
        let mut above = below.clone();
        let mut waiting = vec![0; count];
        for layer in &self.graph.layers {
            for pair in layer.windows(2) {
                let (upper, lower) = (line[pair[0]], line[pair[1]]);
                let separation = self.separation(pair[0], pair[1]);
                below[upper].push((lower, separation));
                above[lower].push((upper, separation));
                waiting[lower] += 1;
            }
        }
        let mut order: Vec<usize> =
            (0..count).filter(|&v| line[v] == v && waiting[v] == 0).collect();
        let mut next = 0;
        while let Some(&vertex) = order.get(next) {
            next += 1;
            for &(lower, _) in &below[vertex] {
                waiting[lower] -= 1;
                if waiting[lower] == 0 {
                    order.push(lower);
                }
            }
        }
        // First everything as far to one side as possible, then back as far as
        // the neighbours allow, which closes the gaps that opened in between.
        let mut center = vec![0; count];
        if from_top {
            for &vertex in &order {
                center[vertex] = above[vertex]
                    .iter()
                    .map(|&(upper, gap)| center[upper] + gap)
                    .max()
                    .unwrap_or(0);
            }
            for &vertex in order.iter().rev() {
                if let Some(room) =
                    below[vertex].iter().map(|&(lower, gap)| center[lower] - gap).min()
                {
                    center[vertex] = center[vertex].max(room);
                }
            }
        } else {
            for &vertex in order.iter().rev() {
                center[vertex] = below[vertex]
                    .iter()
                    .map(|&(lower, gap)| center[lower] - gap)
                    .min()
                    .unwrap_or(0);
            }
            for &vertex in &order {
                if let Some(room) =
                    above[vertex].iter().map(|&(upper, gap)| center[upper] + gap).max()
                {
                    center[vertex] = center[vertex].min(room);
                }
            }
        }
        line.iter().map(|&first| center[first]).collect()
    }
}

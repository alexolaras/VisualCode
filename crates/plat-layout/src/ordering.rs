//! Orders the blocks within each column so that few wires cross.

use std::collections::HashMap;

/// A graph in which every edge joins two neighbouring layers.
pub(crate) struct Layered {
    /// The vertices of each layer, from top to bottom.
    pub(crate) layers: Vec<Vec<usize>>,
    /// For each vertex, its neighbours in the previous layer.
    pub(crate) before: Vec<Vec<usize>>,
    /// For each vertex, its neighbours in the next layer.
    pub(crate) after: Vec<Vec<usize>>,
}

/// Rounds without improvement before giving up.
const PATIENCE: usize = 6;
const ROUNDS: usize = 40;
/// Passes of swapping per round. More cost time and change next to nothing.
const SWAP_PASSES: usize = 4;

impl Layered {
    /// Builds the graph from the layer of each block. A wire that passes
    /// through a layer gets a bend there, so that the layer leaves room for it.
    ///
    /// The blocks keep their numbers. The bends come after them.
    pub(crate) fn new(layer_of: &[usize], edges: &[(usize, usize)], share_lanes: bool) -> Self {
        let mut layers = vec![Vec::new(); layer_of.iter().max().map_or(0, |last| last + 1)];
        for (block, &layer) in layer_of.iter().enumerate() {
            layers[layer].push(block);
        }
        let mut graph = Layered {
            layers,
            before: vec![Vec::new(); layer_of.len()],
            after: vec![Vec::new(); layer_of.len()],
        };
        let mut lanes = HashMap::new();
        for (wire, &(from, to)) in edges.iter().enumerate() {
            let owner = if share_lanes { from } else { wire };
            let mut previous = from;
            for layer in layer_of[from] + 1..layer_of[to] {
                previous = *lanes.entry((owner, layer)).or_insert_with(|| {
                    let bend = graph.before.len();
                    graph.layers[layer].push(bend);
                    graph.before.push(vec![previous]);
                    graph.after.push(Vec::new());
                    graph.after[previous].push(bend);
                    bend
                });
            }
            graph.after[previous].push(to);
            graph.before[to].push(previous);
        }
        graph
    }

    /// The place of each vertex within its layer.
    pub(crate) fn places(&self) -> Vec<usize> {
        let mut places = vec![0; self.before.len()];
        for layer in &self.layers {
            for (place, &vertex) in layer.iter().enumerate() {
                places[vertex] = place;
            }
        }
        places
    }

    /// Orders with few crossings, one for each of several starting points.
    ///
    /// The search only finds the nearest good order, and the abstract count is
    /// not quite what people see, so the caller compares the finished pictures.
    pub(crate) fn good_orders(&mut self) -> Vec<Vec<Vec<usize>>> {
        let given = self.layers.clone();
        let mut reversed = given.clone();
        reversed.iter_mut().for_each(|layer| layer.reverse());
        let starts = [self.follow_edges(&given), self.follow_edges(&reversed), given, reversed];
        let mut orders: Vec<_> = starts.into_iter().map(|start| self.improve(start)).collect();
        orders.sort();
        orders.dedup();
        orders
    }

    /// Sorts each layer by where its neighbours are, back and forth, and swaps
    /// vertices next to each other as long as that helps.
    fn improve(&mut self, start: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
        self.layers = start;
        let mut best = (self.crossings(&self.places()), self.layers.clone());
        let mut stuck = 0;
        for round in 0..ROUNDS {
            if stuck == PATIENCE || best.0 == 0 {
                break;
            }
            let mut places = self.places();
            // Taking ties in the other order now and then gets out of dead ends.
            self.sweep(round % 2 == 0, round % 4 >= 2, &mut places);
            self.swap_neighbours(&mut places);
            let crossings = self.crossings(&places);
            stuck += 1;
            if crossings < best.0 {
                best = (crossings, self.layers.clone());
                stuck = 0;
            }
        }
        best.1
    }

    /// Reorders the vertices by walking along edges, which keeps connected ones close together.
    fn follow_edges(&self, layers: &[Vec<usize>]) -> Vec<Vec<usize>> {
        let mut layer_of = vec![0; self.before.len()];
        for (index, layer) in layers.iter().enumerate() {
            layer.iter().for_each(|&vertex| layer_of[vertex] = index);
        }
        let mut visited = vec![false; self.before.len()];
        let mut followed = vec![Vec::new(); layers.len()];
        for &root in layers.iter().flatten() {
            let mut open = vec![root];
            while let Some(vertex) = open.pop() {
                if !std::mem::replace(&mut visited[vertex], true) {
                    followed[layer_of[vertex]].push(vertex);
                    open.extend(
                        self.before[vertex].iter().rev().chain(self.after[vertex].iter().rev()),
                    );
                }
            }
        }
        followed
    }

    fn sweep(&mut self, forward: bool, flip_ties: bool, places: &mut [usize]) {
        let count = self.layers.len();
        for step in 1..count {
            let (index, neighbours) =
                if forward { (step, &self.before) } else { (count - 1 - step, &self.after) };
            let layer = &mut self.layers[index];
            // Vertices without neighbours on that side keep their place.
            let slots: Vec<usize> =
                (0..layer.len()).filter(|&slot| !neighbours[layer[slot]].is_empty()).collect();
            let mut moving: Vec<_> = slots
                .iter()
                .map(|&slot| {
                    let vertex = layer[slot];
                    let sum: usize = neighbours[vertex].iter().map(|&other| places[other]).sum();
                    // A fraction with enough digits to tell different averages apart.
                    let average = (sum << 20) / neighbours[vertex].len();
                    (average, if flip_ties { usize::MAX - slot } else { slot }, vertex)
                })
                .collect();
            moving.sort_unstable();
            for (slot, (_, _, vertex)) in slots.into_iter().zip(moving) {
                layer[slot] = vertex;
            }
            for (place, &vertex) in layer.iter().enumerate() {
                places[vertex] = place;
            }
        }
    }

    fn swap_neighbours(&mut self, places: &mut [usize]) {
        for _ in 0..SWAP_PASSES {
            let mut improved = false;
            for index in 0..self.layers.len() {
                // The layers on both sides stay as they are meanwhile, so this can be computed once.
                let sorted = |lists: &[Vec<usize>], vertex: usize| {
                    let mut places: Vec<usize> =
                        lists[vertex].iter().map(|&other| places[other]).collect();
                    places.sort_unstable();
                    places
                };
                let mut layer: Vec<_> = self.layers[index]
                    .iter()
                    .map(|&vertex| {
                        (vertex, sorted(&self.before, vertex), sorted(&self.after, vertex))
                    })
                    .collect();
                for i in 1..layer.len() {
                    let (above, below) = (&layer[i - 1], &layer[i]);
                    let now = inversions(&above.1, &below.1) + inversions(&above.2, &below.2);
                    let swapped = inversions(&below.1, &above.1) + inversions(&below.2, &above.2);
                    if swapped < now {
                        layer.swap(i - 1, i);
                        improved = true;
                    }
                }
                for (place, (vertex, _, _)) in layer.into_iter().enumerate() {
                    self.layers[index][place] = vertex;
                    places[vertex] = place;
                }
            }
            if !improved {
                break;
            }
        }
    }

    /// Counts pairs of edges that cross.
    pub(crate) fn crossings(&self, places: &[usize]) -> usize {
        let mut total = 0;
        for pair in self.layers.windows(2) {
            // Going down the left side, each edge crosses the earlier ones that end further down.
            let mut ends = Tally::new(pair[1].len());
            let mut seen = 0;
            for &vertex in &pair[0] {
                for &other in &self.after[vertex] {
                    total += seen - ends.up_to(places[other]);
                }
                for &other in &self.after[vertex] {
                    ends.add(places[other]);
                    seen += 1;
                }
            }
        }
        total
    }
}

/// How many pairs have their element of `above` greater than that of `below`.
/// Both lists are sorted.
fn inversions(above: &[usize], below: &[usize]) -> usize {
    let mut smaller = 0;
    let mut total = 0;
    for &place in above {
        while below.get(smaller).is_some_and(|&other| other < place) {
            smaller += 1;
        }
        total += smaller;
    }
    total
}

/// Counts how many recorded numbers are at most a given one (a Fenwick tree).
struct Tally(Vec<usize>);

impl Tally {
    fn new(size: usize) -> Self {
        Tally(vec![0; size + 1])
    }

    fn add(&mut self, number: usize) {
        let mut at = number + 1;
        while at < self.0.len() {
            self.0[at] += 1;
            at += at.isolate_lowest_one();
        }
    }

    fn up_to(&self, number: usize) -> usize {
        let mut at = number + 1;
        let mut total = 0;
        while at > 0 {
            total += self.0[at];
            at -= at.isolate_lowest_one();
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn two_layers(left: usize, right: usize, edges: &[(usize, usize)]) -> Layered {
        let mut before = vec![Vec::new(); left + right];
        let mut after = before.clone();
        for &(from, to) in edges {
            after[from].push(left + to);
            before[left + to].push(from);
        }
        Layered { layers: vec![(0..left).collect(), (left..left + right).collect()], before, after }
    }

    proptest! {
        #[test]
        fn counts_crossings_correctly(edges in prop::collection::btree_set((0..7usize, 0..7usize), 0..25)) {
            let edges: Vec<_> = edges.into_iter().collect();
            let graph = two_layers(7, 7, &edges);
            let mut expected = 0;
            for (i, a) in edges.iter().enumerate() {
                expected += edges[..i].iter().filter(|b| (a.0 < b.0 && a.1 > b.1) || (a.0 > b.0 && a.1 < b.1)).count();
            }
            prop_assert_eq!(graph.crossings(&graph.places()), expected);
        }

        #[test]
        fn never_makes_it_worse(edges in prop::collection::btree_set((0..7usize, 0..7usize), 0..25)) {
            let edges: Vec<_> = edges.into_iter().collect();
            let mut graph = two_layers(7, 7, &edges);
            let before = graph.crossings(&graph.places());
            // One of the searches starts from the given order. The others may end up with more.
            let mut least = usize::MAX;
            for order in graph.good_orders() {
                graph.layers = order;
                least = least.min(graph.crossings(&graph.places()));
                graph.layers.iter_mut().for_each(|layer| layer.sort_unstable());
                prop_assert_eq!(&graph.layers, &[(0..7).collect::<Vec<_>>(), (7..14).collect()], "same vertices");
            }
            prop_assert!(least <= before);
        }
    }

    #[test]
    fn untangles_what_can_be_untangled() {
        // Every vertex on the left goes to the one diagonally opposite.
        let edges: Vec<_> = (0..20).map(|i| (i, 19 - i)).collect();
        let mut graph = two_layers(20, 20, &edges);
        assert_eq!(graph.crossings(&graph.places()), 190);
        graph.layers = graph.good_orders().remove(0);
        assert_eq!(graph.crossings(&graph.places()), 0);
    }
}

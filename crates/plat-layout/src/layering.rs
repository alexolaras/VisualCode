//! Assigns blocks to columns.

/// Gives each vertex a layer such that every edge leads to a later layer and
/// the edges are as short as possible in total.
///
/// This is the network simplex method of Gansner, Koutsofios, North and Vo,
/// "A technique for drawing directed graphs" (1993). The graph must be
/// connected and free of cycles.
pub(crate) fn assign(count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut simplex = Simplex::new(count, edges);
    simplex.build_tree();
    // The method may go round in circles between equally good solutions. Every
    // state is a valid layering, so stopping early only costs quality.
    let mut from = 0;
    for _ in 0..8 * count + 64 {
        match simplex.leaving_edge(from) {
            Some(edge) => {
                simplex.exchange(edge);
                from = edge + 1;
            }
            None => break,
        }
    }
    simplex.balance();
    simplex.layer.iter().map(|&layer| layer as usize).collect()
}

struct Simplex<'a> {
    edges: &'a [(usize, usize)],
    /// Edges at each vertex.
    incident: Vec<Vec<usize>>,
    layer: Vec<i32>,
    in_tree: Vec<bool>,
}

impl<'a> Simplex<'a> {
    /// Starts with every vertex as early as possible.
    fn new(count: usize, edges: &'a [(usize, usize)]) -> Self {
        let mut incident = vec![Vec::new(); count];
        let mut waiting = vec![0; count];
        for (edge, &(from, to)) in edges.iter().enumerate() {
            incident[from].push(edge);
            incident[to].push(edge);
            waiting[to] += 1;
        }
        let mut layer = vec![0; count];
        let mut ready: Vec<usize> = (0..count).filter(|&vertex| waiting[vertex] == 0).collect();
        while let Some(vertex) = ready.pop() {
            for &edge in &incident[vertex] {
                let (from, to) = edges[edge];
                if from == vertex {
                    layer[to] = layer[to].max(layer[from] + 1);
                    waiting[to] -= 1;
                    if waiting[to] == 0 {
                        ready.push(to);
                    }
                }
            }
        }
        Simplex { edges, incident, layer, in_tree: vec![false; edges.len()] }
    }

    /// How much longer than necessary an edge is.
    fn slack(&self, edge: usize) -> i32 {
        let (from, to) = self.edges[edge];
        self.layer[to] - self.layer[from] - 1
    }

    /// Finds a spanning tree in which no edge has slack, moving vertices to get one.
    fn build_tree(&mut self) {
        let mut joined = vec![false; self.layer.len()];
        joined[0] = true;
        let mut fresh = vec![0];
        loop {
            while let Some(vertex) = fresh.pop() {
                for &edge in &self.incident[vertex] {
                    let (from, to) = self.edges[edge];
                    let other = if from == vertex { to } else { from };
                    if !joined[other] && self.slack(edge) == 0 {
                        joined[other] = true;
                        self.in_tree[edge] = true;
                        fresh.push(other);
                    }
                }
            }
            let leaving = (0..self.edges.len())
                .filter(|&edge| joined[self.edges[edge].0] != joined[self.edges[edge].1]);
            let Some(nearest) = leaving.min_by_key(|&edge| self.slack(edge)) else { break };
            // Move the whole tree so that this edge fits, then continue from it.
            let slack = self.slack(nearest);
            let shift = if joined[self.edges[nearest].0] { slack } else { -slack };
            for vertex in (0..joined.len()).filter(|&vertex| joined[vertex]) {
                self.layer[vertex] += shift;
            }
            let (from, to) = self.edges[nearest];
            fresh.push(if joined[from] { from } else { to });
        }
    }

    /// Finds a tree edge that would be better off longer, searching from `start`.
    fn leaving_edge(&self, start: usize) -> Option<usize> {
        let mut balance: Vec<i32> = vec![0; self.layer.len()];
        for &(from, to) in self.edges {
            balance[from] += 1;
            balance[to] -= 1;
        }
        // Summed over a subtree, edges inside it cancel out. What remains is how
        // many more edges leave the subtree than enter it.
        let mut cut = vec![0; self.edges.len()];
        for &(vertex, link) in self.walk(0, usize::MAX).iter().rev() {
            if link == usize::MAX {
                continue;
            }
            let (from, to) = self.edges[link];
            let parent = if from == vertex { to } else { from };
            cut[link] = if from == vertex { balance[vertex] } else { -balance[vertex] };
            balance[parent] += balance[vertex];
        }
        let count = self.edges.len();
        (0..count).map(|i| (start + i) % count).find(|&edge| self.in_tree[edge] && cut[edge] < 0)
    }

    /// The tree below `root` without crossing `barrier`: each vertex with the
    /// edge that led to it, parents first.
    fn walk(&self, root: usize, barrier: usize) -> Vec<(usize, usize)> {
        let mut visited = vec![(root, usize::MAX)];
        let mut next = 0;
        while let Some(&(vertex, link)) = visited.get(next) {
            next += 1;
            for &edge in &self.incident[vertex] {
                if self.in_tree[edge] && edge != link && edge != barrier {
                    let (from, to) = self.edges[edge];
                    visited.push((if from == vertex { to } else { from }, edge));
                }
            }
        }
        visited
    }

    /// Takes `leaving` out of the tree and puts the best replacement in.
    fn exchange(&mut self, leaving: usize) {
        let mut behind = vec![false; self.layer.len()];
        let tail = self.walk(self.edges[leaving].0, leaving);
        for &(vertex, _) in &tail {
            behind[vertex] = true;
        }
        let entering = (0..self.edges.len())
            .filter(|&edge| !behind[self.edges[edge].0] && behind[self.edges[edge].1])
            .min_by_key(|&edge| self.slack(edge))
            .expect("a negative cut value means that some edge crosses the other way");
        let slack = self.slack(entering);
        for (vertex, _) in tail {
            self.layer[vertex] -= slack;
        }
        self.in_tree[leaving] = false;
        self.in_tree[entering] = true;
    }

    /// Moves vertices that could be in several layers at the same cost to the
    /// emptiest one, and makes the first layer 0.
    fn balance(&mut self) {
        let first = self.layer.iter().copied().min().unwrap_or(0);
        self.layer.iter_mut().for_each(|layer| *layer -= first);
        let mut occupancy = vec![0; self.layer.iter().max().map_or(0, |&last| last as usize + 1)];
        self.layer.iter().for_each(|&layer| occupancy[layer as usize] += 1);
        for vertex in 0..self.layer.len() {
            let (mut earliest, mut latest) = (0, occupancy.len() as i32 - 1);
            let mut difference = 0;
            for &edge in &self.incident[vertex] {
                let (from, to) = self.edges[edge];
                if from == vertex {
                    latest = latest.min(self.layer[to] - 1);
                    difference += 1;
                } else {
                    earliest = earliest.max(self.layer[from] + 1);
                    difference -= 1;
                }
            }
            if difference == 0 {
                let current = self.layer[vertex];
                let best = (earliest..=latest)
                    .min_by_key(|&layer| occupancy[layer as usize])
                    .unwrap_or(current);
                if occupancy[best as usize] + 1 < occupancy[current as usize] {
                    occupancy[current as usize] -= 1;
                    occupancy[best as usize] += 1;
                    self.layer[vertex] = best;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn length(layers: &[usize], edges: &[(usize, usize)]) -> usize {
        edges.iter().map(|&(from, to)| layers[to] - layers[from]).sum()
    }

    /// The best total length, by trying everything.
    fn shortest(count: usize, edges: &[(usize, usize)]) -> usize {
        let mut layers = vec![0; count];
        let mut best = usize::MAX;
        loop {
            if edges.iter().all(|&(from, to)| layers[from] < layers[to]) {
                best = best.min(length(&layers, edges));
            }
            let Some(digit) = layers.iter().position(|&layer| layer + 1 < count) else {
                return best;
            };
            layers[digit] += 1;
            layers[..digit].fill(0);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn finds_the_shortest_layering(
            extra in prop::collection::vec((0..6usize, 0..6usize), 0..8),
            links in prop::collection::vec(0..6usize, 5),
        ) {
            // A tree keeps it connected, and edges from low to high keep it free of cycles.
            let tree = links.iter().enumerate().map(|(i, &link)| (link % (i + 1), i + 1));
            let mut edges: Vec<_> = extra.into_iter().filter(|(from, to)| from < to).chain(tree).collect();
            edges.sort_unstable();
            edges.dedup();
            let layers = assign(6, &edges);
            prop_assert!(edges.iter().all(|&(from, to)| layers[from] < layers[to]), "{:?}", layers);
            prop_assert_eq!(length(&layers, &edges), shortest(6, &edges), "{:?} for {:?}", layers, edges);
        }
    }
}

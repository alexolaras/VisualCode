//! Finds a small set of edges to turn around so that no cycle remains.

/// Tells for each edge whether to reverse it.
///
/// Only edges on a cycle are ever reversed, so that "part of a cycle" is a
/// true statement about each of them.
pub(crate) fn reversed(count: usize, edges: &[(usize, usize)]) -> Vec<bool> {
    let component = strong_components(count, edges);
    let mut members = vec![Vec::new(); count];
    for vertex in 0..count {
        members[component[vertex]].push(vertex);
    }
    let mut position = vec![0; count];
    for vertices in members.iter().filter(|vertices| vertices.len() > 1) {
        let inside = |&&(from, to): &&(usize, usize)| {
            component[from] == component[vertices[0]] && component[to] == component[vertices[0]]
        };
        for (at, vertex) in arrange(vertices, edges.iter().filter(inside)).into_iter().enumerate() {
            position[vertex] = at;
        }
    }
    edges
        .iter()
        .map(|&(from, to)| component[from] == component[to] && position[from] > position[to])
        .collect()
}

/// Orders the vertices so that few edges point backwards: the greedy heuristic
/// of Eades, Lin and Smyth (1993).
fn arrange<'a>(vertices: &[usize], edges: impl Iterator<Item = &'a (usize, usize)>) -> Vec<usize> {
    let index =
        |vertex: usize| vertices.binary_search(&vertex).expect("both ends are among the vertices");
    let mut outgoing = vec![Vec::new(); vertices.len()];
    let mut incoming = vec![Vec::new(); vertices.len()];
    for &(from, to) in edges {
        outgoing[index(from)].push(index(to));
        incoming[index(to)].push(index(from));
    }
    let mut outs: Vec<i32> = outgoing.iter().map(|list| list.len() as i32).collect();
    let mut ins: Vec<i32> = incoming.iter().map(|list| list.len() as i32).collect();
    let mut left: Vec<usize> = (0..vertices.len()).collect();
    let (mut first, mut last) = (Vec::new(), Vec::new());
    while !left.is_empty() {
        let sink = left.iter().position(|&v| outs[v] == 0);
        let source = || left.iter().position(|&v| ins[v] == 0);
        // The first of equals, so that the result depends on nothing but the order.
        let best = || (0..left.len()).rev().max_by_key(|&i| outs[left[i]] - ins[left[i]]);
        let at = sink.or_else(source).or_else(best).expect("something is left");
        let vertex = left.remove(at);
        if sink.is_some() { &mut last } else { &mut first }.push(vertices[vertex]);
        for &to in &outgoing[vertex] {
            ins[to] -= 1;
        }
        for &from in &incoming[vertex] {
            outs[from] -= 1;
        }
    }
    first.extend(last.into_iter().rev());
    first
}

/// Numbers the strongly connected component of each vertex (Tarjan 1972, without recursion).
fn strong_components(count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    const NONE: usize = usize::MAX;
    let mut outgoing = vec![Vec::new(); count];
    for &(from, to) in edges {
        outgoing[from].push(to);
    }
    let (mut index, mut low, mut component) =
        (vec![NONE; count], vec![0; count], vec![NONE; count]);
    let (mut open, mut path) = (Vec::new(), Vec::new());
    let (mut next_index, mut next_component) = (0, 0);
    for root in 0..count {
        if index[root] != NONE {
            continue;
        }
        path.push((root, 0));
        while let Some((vertex, next)) = path.last_mut() {
            let vertex = *vertex;
            if *next == 0 {
                (index[vertex], low[vertex]) = (next_index, next_index);
                next_index += 1;
                open.push(vertex);
            }
            if let Some(&to) = outgoing[vertex].get(*next) {
                // From here on it is not zero any more, so the vertex is entered only once.
                *next += 1;
                if index[to] == NONE {
                    path.push((to, 0));
                } else if component[to] == NONE {
                    low[vertex] = low[vertex].min(index[to]);
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                low[parent] = low[parent].min(low[vertex]);
            }
            if low[vertex] == index[vertex] {
                while let Some(member) = open.pop() {
                    component[member] = next_component;
                    if member == vertex {
                        break;
                    }
                }
                next_component += 1;
            }
        }
    }
    component
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn acyclic(count: usize, edges: &[(usize, usize)]) -> bool {
        let component = strong_components(count, edges);
        edges.iter().all(|&(from, to)| component[from] != component[to])
    }

    proptest! {
        #[test]
        fn no_cycle_survives_and_nothing_else_is_touched(
            edges in prop::collection::vec((0..12usize, 0..12usize), 0..40)
        ) {
            let edges: Vec<_> = edges.into_iter().filter(|(from, to)| from != to).collect();
            let component = strong_components(12, &edges);
            let reversed = reversed(12, &edges);
            let turned: Vec<_> = edges
                .iter()
                .zip(&reversed)
                .map(|(&(from, to), &back)| if back { (to, from) } else { (from, to) })
                .collect();
            prop_assert!(acyclic(12, &turned));
            for (&(from, to), &back) in edges.iter().zip(&reversed) {
                prop_assert!(!back || component[from] == component[to]);
            }
            prop_assert!(reversed.iter().filter(|&&back| back).count() <= edges.len() / 2);
        }
    }

    #[test]
    fn a_ring_loses_one_edge() {
        let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 0)];
        assert_eq!(reversed(5, &edges).iter().filter(|&&back| back).count(), 1);
    }
}

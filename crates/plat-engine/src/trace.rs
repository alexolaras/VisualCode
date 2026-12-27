use std::collections::HashMap;

use plat_model::{NodeId, Tile};

use crate::{Graph, Reference, Wire, wires};

/// References of one block on a part of their way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Traced {
    /// The container that the wire is in.
    pub scope: NodeId,
    /// Its position among [`Tile::wires`] there.
    pub wire: u32,
    /// How many of its references begin or end in the block.
    pub count: u32,
    /// Whether they lead to the block, and not away from it.
    pub is_in: bool,
}

/// All wires on the way between a block, or anything inside it, and what is outside of it.
pub(crate) fn trace(
    graph: &Graph,
    references: &[Reference],
    tiles: &[Tile],
    id: NodeId,
) -> Vec<Traced> {
    let is_inside = graph.is_inside(id);
    let tiles: HashMap<NodeId, &Tile> = tiles.iter().map(|tile| (tile.id, tile)).collect();
    let mut traced = Vec::new();
    for is_in in [true, false] {
        let is_wanted = |reference: &&Reference| {
            let [from, to] = [reference.from, reference.to].map(|end| is_inside[end.index()]);
            from != to && to == is_in
        };
        for (scope, wires) in wires(graph, references.iter().filter(is_wanted)) {
            let position = |id: NodeId| graph.children(scope).binary_search(&id).ok();
            let position = |id: Option<NodeId>| id.and_then(position).map(|block| block as u32);
            for Wire { from, to, count } in wires {
                let ends = (position(from), position(to));
                let all = &tiles[&scope].wires;
                let wire = all.binary_search_by_key(&ends, |wire| (wire.from, wire.to));
                let wire = wire.expect("the map has all wires of all references") as u32;
                traced.push(Traced { scope, wire, count, is_in });
            }
        }
    }
    traced.sort_unstable_by_key(|it| (it.scope, it.wire));
    traced
}

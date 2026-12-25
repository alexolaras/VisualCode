//! What uses a block, and what it uses.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use plat_model::{NodeId, RefKind};

use crate::{Graph, Reference};

/// What a block has to do with those outside of it. References that stay inside do not count.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Relations {
    /// Blocks that refer to it, or to something inside it.
    pub used_by: Vec<Relation>,
    /// Blocks that it refers to, or that something inside it does.
    pub uses: Vec<Relation>,
}

/// All references in one direction between a block and another one outside of it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Relation {
    /// The one outside.
    pub other: NodeId,
    /// How many references there are of each kind.
    pub kinds: BTreeMap<RefKind, u32>,
    /// Where they begin or end on this side: the block itself, or blocks inside it. The one with
    /// the most references comes first.
    pub ends: Vec<NodeId>,
}

impl Relation {
    pub fn count(&self) -> u32 {
        self.kinds.values().sum()
    }

    fn new(other: NodeId, references: &[(NodeId, RefKind)]) -> Relation {
        let mut kinds = BTreeMap::new();
        let mut ends: BTreeMap<NodeId, u32> = BTreeMap::new();
        for &(end, kind) in references {
            *kinds.entry(kind).or_default() += 1;
            *ends.entry(end).or_default() += 1;
        }
        let mut ends: Vec<(NodeId, u32)> = ends.into_iter().collect();
        ends.sort_by_key(|&(_, count)| Reverse(count));
        Relation { other, kinds, ends: ends.into_iter().map(|(end, _)| end).collect() }
    }

    /// Types that are made from others come first, because they are the other half of them. Whoever
    /// only imports something comes last: what they do with it is a relation of its own.
    fn rank(&self) -> impl Ord + use<> {
        let is_import = self.kinds.keys().all(|&kind| kind == RefKind::Import);
        let is_family = |kind| self.kinds.contains_key(&kind);
        let is_family = is_family(RefKind::Implements) || is_family(RefKind::Extends);
        (!is_family, is_import, Reverse(self.count()), self.other)
    }
}

/// The relations of a block. The most important ones come first.
pub(crate) fn relations(graph: &Graph, references: &[Reference], id: NodeId) -> Relations {
    // Containers come before their contents.
    let mut is_inside: Vec<bool> = Vec::new();
    for each in graph.ids() {
        let parent = graph.node(each).parent;
        is_inside.push(each == id || parent.is_some_and(|parent| is_inside[parent.index()]));
    }
    let mut used_by: BTreeMap<NodeId, Vec<(NodeId, RefKind)>> = BTreeMap::new();
    let mut uses = used_by.clone();
    for &Reference { from, to, kind } in references {
        match (is_inside[from.index()], is_inside[to.index()]) {
            (false, true) => used_by.entry(from).or_default().push((to, kind)),
            (true, false) => uses.entry(to).or_default().push((from, kind)),
            _ => {}
        }
    }
    let ranked = |sides: BTreeMap<NodeId, Vec<(NodeId, RefKind)>>| {
        let relations = sides.iter().map(|(&other, references)| Relation::new(other, references));
        let mut relations: Vec<Relation> = relations.collect();
        relations.sort_by_key(Relation::rank);
        relations
    };
    Relations { used_by: ranked(used_by), uses: ranked(uses) }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use proptest::sample::Index;

    use super::*;
    use crate::references::{contains, tree};
    use crate::wires;

    proptest! {
        /// Whoever follows a wire on the map finds each of its references in the lists of both
        /// ends.
        #[test]
        fn lists_say_the_same_as_wires(
            graph in tree(),
            ends in prop::collection::vec(any::<(Index, Index, bool)>(), 0..60),
        ) {
            let blocks = graph.ids().count();
            let block = |index: Index| NodeId(index.index(blocks) as u32);
            let kind = |is_call| if is_call { RefKind::Call } else { RefKind::Import };
            let references = ends.into_iter().map(|(from, to, is_call)| {
                Reference { from: block(from), to: block(to), kind: kind(is_call) }
            });
            let references = references.filter(|reference| reference.from != reference.to);
            let references: Vec<Reference> = references.collect();

            let count = |relations: &[Relation], inside: NodeId| -> u32 {
                let relations = relations.iter();
                let fitting = relations.filter(|relation| contains(&graph, inside, relation.other));
                fitting.map(Relation::count).sum()
            };
            let mut on_the_map = 0;
            for wire in wires(&graph, &references).into_values().flatten() {
                let [from, to] = [wire.from, wire.to].map(|id| relations(&graph, &references, id));
                prop_assert_eq!(count(&from.uses, wire.to), wire.count);
                prop_assert_eq!(count(&to.used_by, wire.from), wire.count);
                on_the_map += wire.count;
            }
            // All others lead from a block to something around it, or inside it.
            let is_nested = |reference: &&Reference| {
                let Reference { from, to, .. } = **reference;
                contains(&graph, from, to) || contains(&graph, to, from)
            };
            let nested = references.iter().filter(is_nested).count();
            prop_assert_eq!(on_the_map as usize + nested, references.len());

            for id in graph.ids() {
                let Relations { used_by, uses } = relations(&graph, &references, id);
                for relation in used_by.iter().chain(&uses) {
                    prop_assert!(!contains(&graph, id, relation.other));
                    prop_assert!(relation.ends.iter().all(|&end| contains(&graph, id, end)));
                }
            }
        }
    }
}

//! What uses a block, and what it uses.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use plat_model::{NodeId, NodeKind, RefKind};

use crate::references::{is_override, overrides};
use crate::{Graph, Reference};

/// What one type or member can do with another one to be more than its user.
const FAMILY: [RefKind; 3] = [RefKind::Implements, RefKind::Extends, RefKind::Override];

/// What a block has to do with those outside of it. References that stay inside do not count.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Relations {
    /// Blocks that refer to it, or to something inside it.
    pub used_by: Vec<Relation>,
    /// Blocks that implement, extend or override it, or something inside it. Of a popular interface
    /// there are so many that nobody would find its users among them.
    pub behind: Vec<Relation>,
    /// Blocks that refer to what it implements or overrides, or to what something inside it does.
    /// Nobody can tell from the code which of all implementations they end up in.
    pub through: Vec<Relation>,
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

    fn new(other: NodeId, Tally { kinds, ends }: Tally) -> Relation {
        let mut ends: Vec<(NodeId, u32)> = ends.into_iter().collect();
        ends.sort_by_key(|&(_, count)| Reverse(count));
        Relation { other, kinds, ends: ends.into_iter().map(|(end, _)| end).collect() }
    }

    /// Types that are made from others come first, because they are the other half of them. Whoever
    /// only imports something comes last: what they do with it is a relation of its own.
    fn rank(&self) -> impl Ord + use<> {
        let is_import = self.kinds.keys().all(|&kind| kind == RefKind::Import);
        let is_family = FAMILY.iter().any(|kind| self.kinds.contains_key(kind));
        (!is_family, is_import, Reverse(self.count()), self.other)
    }
}

/// Counts the references between two blocks.
#[derive(Default)]
struct Tally {
    kinds: BTreeMap<RefKind, u32>,
    ends: BTreeMap<NodeId, u32>,
}

impl Tally {
    /// Several ends are possible if a reference can lead to any of them.
    fn add(&mut self, kind: RefKind, ends: &[NodeId]) {
        *self.kinds.entry(kind).or_default() += 1;
        for &end in ends {
            *self.ends.entry(end).or_default() += 1;
        }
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
    let is_inside = |id: NodeId| is_inside[id.index()];
    let bases = bases(graph, references, is_inside);
    let [mut used_by, mut behind, mut through, mut uses] =
        [const { BTreeMap::<NodeId, Tally>::new() }; 4];
    // `class Disk implements Store` says that some of its members implement others.
    let is_link = |it: &&Reference| FAMILY.contains(&it.kind) && !is_override(graph, it);
    let types: HashSet<(NodeId, NodeId)> =
        references.iter().filter(is_link).map(|it| (it.from, it.to)).collect();
    let is_implied = |reference: &Reference| {
        let ends = graph.container(reference.from).zip(graph.container(reference.to));
        is_override(graph, reference)
            && ends.is_some_and(|(from, to)| {
                types.contains(&(from, to)) && (is_inside(from) || is_inside(to))
            })
    };
    for reference in references {
        let &Reference { from, to, kind } = reference;
        match (is_inside(from), is_inside(to)) {
            _ if is_implied(reference) => {}
            (false, true) => {
                let list = if FAMILY.contains(&kind) { &mut behind } else { &mut used_by };
                list.entry(from).or_default().add(kind, &[to]);
            }
            (true, false) => uses.entry(to).or_default().add(kind, &[from]),
            _ => {}
        }
        // Other implementations do not use this one. For a function, `{ run: ... }` is one as well.
        let is_reached = |&member: &NodeId| {
            let is_function = matches!(graph.node(member).kind, NodeKind::Callable(_));
            !(is_function && kind == RefKind::Write)
        };
        if let Some(members) = bases.get(&to)
            && !is_inside(from)
            && !is_override(graph, reference)
        {
            let members: Vec<NodeId> = members.iter().copied().filter(is_reached).collect();
            if !members.is_empty() {
                through.entry(from).or_default().add(kind, &members);
            }
        }
    }
    let ranked = |sides: BTreeMap<NodeId, Tally>| {
        let relations = sides.into_iter().map(|(other, tally)| Relation::new(other, tally));
        let mut relations: Vec<Relation> = relations.collect();
        relations.sort_by_key(Relation::rank);
        relations
    };
    Relations {
        used_by: ranked(used_by),
        behind: ranked(behind),
        through: ranked(through),
        uses: ranked(uses),
    }
}

/// The members outside that some blocks implement or override, directly or not, each with those of
/// the blocks that do.
fn bases(
    graph: &Graph,
    references: &[Reference],
    is_inside: impl Fn(NodeId) -> bool,
) -> BTreeMap<NodeId, Vec<NodeId>> {
    let above = overrides(graph, references);
    let mut bases: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for (&member, _) in above.iter().filter(|(member, _)| is_inside(**member)) {
        let mut open = vec![member];
        while let Some(next) = open.pop() {
            for &base in above.get(&next).into_iter().flatten() {
                let members = bases.entry(base).or_default();
                if members.last() != Some(&member) {
                    members.push(member);
                    open.push(base);
                }
            }
        }
    }
    bases.retain(|&base, _| !is_inside(base));
    bases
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
                let Relations { used_by, uses, .. } = relations(&graph, &references, id);
                for relation in used_by.iter().chain(&uses) {
                    prop_assert!(!contains(&graph, id, relation.other));
                    prop_assert!(relation.ends.iter().all(|&end| contains(&graph, id, end)));
                }
            }
        }
    }
}

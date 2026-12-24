use std::collections::{BTreeMap, HashMap};

use plat_model::{LangId, Node, NodeId, NodeKind, RefKind, TypeFlavor};

use crate::{Answers, Folder, Graph};

/// A place in the code that refers to something on the map.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Reference {
    pub from: NodeId,
    pub to: NodeId,
    pub kind: RefKind,
}

/// All references from one block to another in the same scope, or from and to their contents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Wire {
    pub from: NodeId,
    pub to: NodeId,
    pub count: u32,
}

/// The wires in each scope, by its container.
pub type Wires = HashMap<NodeId, Vec<Wire>>;

/// Every reference that leads from one block to another, in an order that does not vary.
pub fn references(folder: &Folder, graph: &Graph, answers: &Answers) -> Vec<Reference> {
    let mut references = Vec::new();
    for (file, source) in &folder.sources {
        for (index, site) in source.facts.sites.iter().enumerate() {
            let Some(from) = graph.block(file, site.owner) else { continue };
            let targets = answers.targets(file, index, &folder.sources);
            let is_outside = targets.iter().any(|target| graph.target(target).is_none());
            let mut targets: Vec<_> = targets
                .iter()
                .filter_map(|target| graph.target(target))
                .filter(|&target| !(is_outside && can_add(graph, target)))
                .collect();
            // A name can stand for several things. Overloads of one function are a single block.
            targets.sort_unstable();
            targets.dedup();
            let elsewhere = targets.into_iter().filter(|&to| to != from);
            references.extend(elsewhere.map(|to| Reference { from, to, kind: site.kind }));
        }
    }
    references.sort_unstable();
    references
}

/// Whether a declaration can add to one that is somewhere else.
///
/// With `interface Window`, code extends the one that browsers have. The name still stands for
/// that, and not for the addition. But `const abs = Math.abs` is a thing of its own, even though
/// the server also names the function outside that a call of it ends up in.
///
/// Only in TypeScript. In C#, the other parts of a type are the same type.
fn can_add(graph: &Graph, id: NodeId) -> bool {
    let Node { key, kind, parent, .. } = graph.node(id);
    let is_inside_file = |parent| graph.node(parent).kind == NodeKind::Module;
    key.lang == LangId::TypeScript
        && match kind {
            NodeKind::Type(TypeFlavor::Interface) => true,
            // A namespace, as opposed to a file.
            NodeKind::Module => parent.is_some_and(is_inside_file),
            _ => false,
        }
}

/// Draws each reference once: in the scope where it leads from one block to another.
///
/// A reference between a block and something inside it stays within that block, so there is
/// no such scope.
pub fn wires(graph: &Graph, references: &[Reference]) -> Wires {
    let mut counts: BTreeMap<(NodeId, NodeId, NodeId), u32> = BTreeMap::new();
    for reference in references {
        if let Some(ends) = lift(graph, reference.from, reference.to) {
            *counts.entry(ends).or_default() += 1;
        }
    }
    let mut wires = Wires::new();
    for ((scope, from, to), count) in counts {
        wires.entry(scope).or_default().push(Wire { from, to, count });
    }
    wires
}

/// The innermost block around both, and the blocks directly inside it on the way to each.
fn lift(graph: &Graph, from: NodeId, to: NodeId) -> Option<(NodeId, NodeId, NodeId)> {
    let (mut a, mut b) = ((from, None), (to, None));
    // Containers come before their contents, so the later of two different blocks cannot contain
    // the earlier one.
    while a.0 != b.0 {
        let later = if a.0 > b.0 { &mut a } else { &mut b };
        *later = (graph.node(later.0).parent?, Some(later.0));
    }
    Some((a.0, a.1?, b.1?))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A tree, given for each block after the first how far before it its container comes.
    fn tree() -> impl Strategy<Value = Graph> {
        prop::collection::vec(any::<prop::sample::Index>(), 1..40).prop_map(|steps| {
            let parents = steps.iter().enumerate().map(|(index, step)| step.index(index + 1));
            Graph::with_parents(parents)
        })
    }

    fn contains(graph: &Graph, outer: NodeId, mut inner: NodeId) -> bool {
        while inner != outer {
            match graph.node(inner).parent {
                Some(parent) => inner = parent,
                None => return false,
            }
        }
        true
    }

    proptest! {
        #[test]
        fn a_wire_is_drawn_where_its_ends_part(
            graph in tree(),
            ends in any::<(prop::sample::Index, prop::sample::Index)>(),
        ) {
            let count = graph.ids().count();
            let (from, to) = (NodeId(ends.0.index(count) as u32), NodeId(ends.1.index(count) as u32));
            let nested = contains(&graph, from, to) || contains(&graph, to, from);
            let wires = wires(&graph, &[Reference { from, to, kind: RefKind::Call }]);
            prop_assert_eq!(wires.is_empty(), nested);
            for (scope, wires) in wires {
                let [Wire { from: start, to: end, count: 1 }] = wires[..] else {
                    panic!("one reference is one wire, not {wires:?}");
                };
                prop_assert_ne!(start, end);
                prop_assert_eq!(graph.node(start).parent, Some(scope));
                prop_assert_eq!(graph.node(end).parent, Some(scope));
                prop_assert!(contains(&graph, start, from) && contains(&graph, end, to));
            }
        }
    }
}

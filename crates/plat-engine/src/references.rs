use std::collections::{BTreeMap, HashMap};

use plat_model::{LangId, NodeId, NodeKind, RefKind, TypeFlavor};
use plat_syntax::{Site, SourceFile};

use crate::{Folder, Graph, Links};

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
pub fn references(folder: &Folder, graph: &Graph, links: &Links) -> Vec<Reference> {
    let mut references = Vec::new();
    for (file, targets) in links.iter() {
        let SourceFile { facts, text, .. } = &folder.sources[file];
        for (position, &(index, to)) in targets.iter().enumerate() {
            let site = &facts.sites[index as usize];
            // `Order.create()` is one reference to `create`, and not also one to the `Order` around
            // it. The same goes for `COLORS.red`, where both names lead to `COLORS`.
            let later = targets[position..].iter().skip_while(|(later, _)| *later == index);
            let mut next = later.take_while(|(next, _)| *next == index + 1);
            if next.any(|&(_, member)| is_inside(graph, member, to))
                && is_member(site, &facts.sites[index as usize + 1], text)
            {
                continue;
            }
            if let Some(from) = graph.block(file, site.owner).filter(|&from| from != to) {
                let kind = kind(site, text, graph, from, to);
                references.push(Reference { from, to, kind });
            }
        }
    }
    // If `Deep.run` overrides `Disk.run`, and that implements `Store.run`, the first one does so too.
    // Servers say all of it.
    let above = overrides(graph, &references);
    let leads = |from: &NodeId, to| above.get(from).is_some_and(|bases| bases.contains(&to));
    references.retain(|reference| {
        let Reference { from, to, .. } = *reference;
        let between = above.get(&from).filter(|_| is_override(graph, reference));
        !between.is_some_and(|between| between.iter().any(|base| leads(base, to)))
    });
    references.sort_unstable();
    references
}

/// Whether a member stands in for another one here, and not a type for another type.
pub(crate) fn is_override(graph: &Graph, reference: &Reference) -> bool {
    matches!(reference.kind, RefKind::Override | RefKind::Implements)
        && !matches!(graph.node(reference.from).kind, NodeKind::Type(_))
}

/// What each member implements or overrides.
pub(crate) fn overrides(graph: &Graph, references: &[Reference]) -> BTreeMap<NodeId, Vec<NodeId>> {
    let mut bases: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for reference in references.iter().filter(|reference| is_override(graph, reference)) {
        bases.entry(reference.from).or_default().push(reference.to);
    }
    bases
}

/// Whether a block is another one, or somewhere inside it.
fn is_inside(graph: &Graph, mut inner: NodeId, outer: NodeId) -> bool {
    // Containers come before their contents.
    while inner > outer {
        let Some(parent) = graph.node(inner).parent else { return false };
        inner = parent;
    }
    inner == outer
}

/// Whether the second name is that of a member of the first.
fn is_member(object: &Site, member: &Site, text: &str) -> bool {
    let between = text.get(object.span.end as usize..member.span.start as usize);
    matches!(between.map(str::trim), Some("." | "?." | "!."))
}

/// What a reference does, now that its target is known. The syntax tree cannot always tell.
fn kind(site: &Site, text: &str, graph: &Graph, from: NodeId, to: NodeId) -> RefKind {
    const INTERFACE: NodeKind = NodeKind::Type(TypeFlavor::Interface);
    const ALIAS: NodeKind = NodeKind::Type(TypeFlavor::Alias);
    let around = graph.container(to).map(|around| graph.node(around).kind);
    let (from, to) = (graph.node(from), graph.node(to));
    // Without the `<>` of a generic type.
    let is_named = || to.name.split('<').next() == Some(site.span.of(text));
    match (site.kind, to.kind) {
        // The class in `register(Order)`. With another name, it is a property without a block that
        // is somewhere inside the type.
        (RefKind::Read, NodeKind::Type(_)) if is_named() => RefKind::TypeUse,
        // A class overrides what it has already. An interface has nothing yet.
        (RefKind::Override, _) if matches!(around, Some(INTERFACE | ALIAS)) => RefKind::Implements,
        (kind, _) if to.key.lang != LangId::CSharp => kind,
        // The constant in `case OrderState.Open:`
        (RefKind::TypeUse, NodeKind::Field) => RefKind::Read,
        // `class Order : Entity` looks the same for a class and an interface.
        (RefKind::Extends, INTERFACE) if from.kind != INTERFACE => RefKind::Implements,
        (RefKind::Implements, NodeKind::Type(flavor)) if flavor != TypeFlavor::Interface => {
            RefKind::Extends
        }
        (kind, _) => kind,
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
pub(crate) use tests::{contains, tree};

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A tree, given for each block after the first how far before it its container comes.
    pub(crate) fn tree() -> impl Strategy<Value = Graph> {
        prop::collection::vec(any::<prop::sample::Index>(), 1..40).prop_map(|steps| {
            let parents = steps.iter().enumerate().map(|(index, step)| step.index(index + 1));
            Graph::with_parents(parents)
        })
    }

    pub(crate) fn contains(graph: &Graph, outer: NodeId, mut inner: NodeId) -> bool {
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

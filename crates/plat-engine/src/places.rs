use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

use plat_layout::{Place, Point};
use plat_model::{NodeId, Tile};
use plat_store::{Saved, SavedBlock};

use crate::Graph;

/// How many days the place of a missing block is kept, for example for one that only exists on
/// another branch.
const KEPT: u32 = 90;

/// Where blocks have been on the map.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Those that there is a block for.
    known: HashMap<NodeId, Known>,
    /// Those that there is none for any more. They refer to their containers by position in a list
    /// of all blocks of the graph, followed by these.
    gone: Vec<SavedBlock>,
}

#[derive(Clone, Copy, Debug)]
struct Known {
    at: Point,
    /// What the place is relative to, by position in the same list.
    container: u32,
    /// Whether the block was on the map last time, or had been gone before that.
    is_current: bool,
}

impl Places {
    /// Takes over what was saved. `nodes` has the block for each one that was saved, if it is
    /// still there.
    pub(crate) fn recall(saved: &Saved, graph: &Graph, nodes: &[Option<NodeId>]) -> Places {
        let mut places = Places::default();
        let blocks = graph.ids().count();
        // Where each saved block is in the list of all of them now. Containers come before their
        // contents there.
        let mut numbers: Vec<Option<u32>> = Vec::with_capacity(nodes.len());
        for (block, node) in saved.blocks.iter().zip(nodes) {
            let container =
                block.container.and_then(|container| *numbers.get(container as usize)?);
            let number = match (node, container) {
                (Some(node), container) => {
                    if let (Some((x, y)), Some(container)) = (block.place, container) {
                        let (at, is_current) = (Point { x, y }, block.gone.is_none());
                        places.known.insert(*node, Known { at, container, is_current });
                    }
                    Some(node.0)
                }
                (None, Some(_)) => {
                    let day = block.gone.unwrap_or(today());
                    let is_kept = today().saturating_sub(day) <= KEPT;
                    is_kept.then(|| {
                        places.gone.push(SavedBlock {
                            container,
                            gone: Some(day),
                            ..block.clone()
                        });
                        (blocks + places.gone.len() - 1) as u32
                    })
                }
                (None, None) => None,
            };
            numbers.push(number);
        }
        places
    }

    /// What is known about the contents of one container.
    ///
    /// Their places are of use only if they were relative to the same container. That is not always
    /// this one: if a package has a single folder, its files are shown without that folder around
    /// them. They stay where they are when a second folder is added.
    pub(crate) fn of(&self, contents: &[NodeId]) -> Vec<Place> {
        let known: Vec<Option<&Known>> = contents.iter().map(|id| self.known.get(id)).collect();
        let mut containers: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
        for known in known.iter().flatten() {
            let (current, all) = containers.entry(known.container).or_default();
            *current += usize::from(known.is_current);
            *all += 1;
        }
        let usual = containers.into_iter().max_by_key(|&(_, count)| count);
        let usual = usual.map(|(container, _)| container);
        let place = |known: Option<&Known>| match known {
            Some(known) if Some(known.container) == usual => match known.is_current {
                true => Place::Here(known.at),
                false => Place::Before(known.at),
            },
            _ => Place::New,
        };
        known.into_iter().map(place).collect()
    }

    /// The places of all blocks as they are shown now. New places count only if `is_final` says so.
    /// The others may be better next time.
    pub(crate) fn renewed(&self, tiles: &[Tile], is_final: impl Fn(NodeId) -> bool) -> Places {
        let mut places = self.clone();
        for tile in tiles {
            for block in &tile.blocks {
                let at = Point { x: block.x, y: block.y };
                let is_known = self.known.get(&block.id);
                let is_known = is_known.is_some_and(|known| known.is_current || known.at == at);
                if is_known || is_final(block.id) {
                    let known = Known { at, container: tile.id.0, is_current: true };
                    places.known.insert(block.id, known);
                }
            }
        }
        places
    }

    /// Forgets where these blocks are.
    pub(crate) fn without<'a>(&self, blocks: impl Iterator<Item = &'a NodeId>) -> Places {
        let mut places = self.clone();
        for id in blocks {
            places.known.remove(id);
        }
        places
    }

    /// For the store: all blocks in the order of the graph, followed by those that are gone.
    pub(crate) fn saved(&self, graph: &Graph) -> Vec<SavedBlock> {
        let block = |id| {
            let node = graph.node(id);
            let known = self.known.get(&id);
            SavedBlock {
                key: node.key.to_string(),
                container: node.parent.map(|parent| parent.0),
                place: known.map(|known| (known.at.x, known.at.y)),
                // It is back, but does not have its place again.
                gone: known.filter(|known| !known.is_current).map(|_| today()),
            }
        };
        graph.ids().map(block).chain(self.gone.iter().cloned()).collect()
    }
}

/// Counted from the start of 1970.
fn today() -> u32 {
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    (time.as_secs() / (24 * 60 * 60)) as u32
}

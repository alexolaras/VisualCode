//! Answers questions about the blocks on the map.

use std::iter::successors;

use plat_engine::{Graph, Relation};
use plat_model::{NodeId, NodeKind, RefKind};
use plat_syntax::Token;
use serde::Serialize;
use tauri::State;
use ts_rs::TS;

use crate::editor::{Editors, Position};
use crate::project::Current;

/// Lists are not longer than this. Nobody reads more, and a package can have thousands of users.
const LISTED: usize = 200;

/// A block in a list.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Listed {
    id: u32,
    name: String,
    /// What people call such a block, for example `method`.
    kind: &'static str,
    /// The names of the blocks around it, outermost first. Without groups, which the code knows
    /// nothing about.
    around: Vec<String>,
}

/// The beginning of a long list.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Listing<T> {
    items: Vec<T>,
    /// How many there are in all.
    total: usize,
}

/// A block that a selected one refers to, or the other way round.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Related {
    block: Listed,
    /// How it does that, such as `3 calls, 1 import`.
    how: String,
    /// The names of the blocks inside the selected one that this is about, unless it is about that
    /// one itself.
    ends: Listing<String>,
}

/// Everything about a selected block.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Details {
    name: String,
    kind: &'static str,
    /// What the code says after its name, such as `(id: string): Promise<User>`.
    signature: String,
    lines: u32,
    /// Where its code is, with one place for each file. Empty if [`read_code`] has nothing to show.
    positions: Vec<Position>,
    /// The names of the editors that can open it, the best one first.
    editors: Vec<&'static str>,
    /// The blocks around it, outermost first, this time with its group.
    around: Vec<Around>,
    used_by: Listing<Related>,
    /// Blocks that implement, extend or override it.
    behind: Listing<Related>,
    /// What to call that list, such as `Implemented by`.
    behind_title: &'static str,
    /// Blocks that use what it implements or overrides, and may end up in it that way.
    through: Listing<Related>,
    uses: Listing<Related>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Around {
    id: u32,
    name: String,
}

/// The blocks whose names fit a query, the best ones first. Like all others here, this is about the
/// version of the map that the view shows.
#[tauri::command(async)]
pub(crate) fn find_blocks(
    query: String,
    version: u32,
    current: State<'_, Current>,
) -> Result<Listing<Listed>, String> {
    let map = current.map(Some(version))?;
    let found = map.find(&query, LISTED);
    let items = found.blocks.iter().map(|&id| Listed::new(map.graph(), id));
    Ok(Listing { items: items.collect(), total: found.total })
}

/// `None` if there is no such block, because the map is a new one.
#[tauri::command(async)]
pub(crate) fn look_at(
    id: u32,
    version: u32,
    current: State<'_, Current>,
    editors: State<'_, Editors>,
) -> Result<Option<Details>, String> {
    let map = current.map(Some(version))?;
    let graph = map.graph();
    let Some(id) = graph.ids().nth(id as usize) else { return Ok(None) };
    let relations = map.relations(id);
    let node = graph.node(id);
    let around = successors(node.parent, |&id| graph.node(id).parent);
    let around = around.filter(|&id| id != NodeId::WORKSPACE);
    let around = around.map(|id| Around { id: id.0, name: graph.node(id).name.to_string() });
    let mut around: Vec<Around> = around.collect();
    around.reverse();
    let list = |relations: &[Relation]| {
        Listing::new(relations, LISTED, |relation| Related::new(graph, id, relation))
    };
    Ok(Some(Details {
        name: node.name.to_string(),
        kind: graph.kind(id),
        signature: node.signature.to_string(),
        lines: node.lines,
        positions: map.positions(id).into_iter().map(Position::from).collect(),
        editors: editors.names(node.key.lang),
        around,
        used_by: list(&relations.used_by),
        behind: list(&relations.behind),
        behind_title: behind_title(&relations.behind),
        through: list(&relations.through),
        uses: list(&relations.uses),
    }))
}

/// References of a selected block on a part of their way.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Traced {
    /// The container that the wire is in.
    scope: u32,
    /// Its position among the wires there.
    wire: u32,
    /// How many of its references begin or end in the block.
    count: u32,
    /// Whether they lead to the block, and not away from it.
    is_in: bool,
}

/// The wires between a block and whatever uses it or is used by it, on their whole way. There are
/// none for a block that is not on the map any more.
#[tauri::command(async)]
pub(crate) fn trace(
    id: u32,
    version: u32,
    current: State<'_, Current>,
) -> Result<Vec<Traced>, String> {
    let map = current.map(Some(version))?;
    let id = map.graph().ids().nth(id as usize);
    let traced = id.map(|id| map.trace(id)).unwrap_or_default();
    let traced = traced.into_iter().map(|it| Traced {
        scope: it.scope.0,
        wire: it.wire,
        count: it.count,
        is_in: it.is_in,
    });
    Ok(traced.collect())
}

/// Some lines of a file.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub(crate) struct Excerpt {
    file: String,
    /// The number of its first line.
    line: u32,
    pieces: Vec<Piece>,
}

/// Some code that all has the same color.
#[derive(Serialize, TS)]
#[ts(export)]
pub(crate) struct Piece {
    #[ts(type = "'comment' | 'keyword' | 'type' | 'function' | 'string' | 'number' | null")]
    token: Option<Token>,
    text: String,
}

impl From<plat_engine::Piece> for Piece {
    fn from(plat_engine::Piece { token, text }: plat_engine::Piece) -> Piece {
        Piece { token, text }
    }
}

/// The code of some blocks, as it was when the folder was read. Those that are only on the map have
/// none.
#[tauri::command(async)]
pub(crate) fn read_code(
    ids: Vec<u32>,
    version: u32,
    current: State<'_, Current>,
) -> Result<Vec<Vec<Excerpt>>, String> {
    let code = current.map(Some(version))?.code(&ids.into_iter().map(NodeId).collect::<Vec<_>>());
    let excerpt = |excerpt: plat_engine::Excerpt| Excerpt {
        file: excerpt.file.to_string(),
        line: excerpt.line,
        pieces: excerpt.pieces.into_iter().map(Piece::from).collect(),
    };
    Ok(code.into_iter().map(|excerpts| excerpts.into_iter().map(excerpt).collect()).collect())
}

impl Listed {
    fn new(graph: &Graph, id: NodeId) -> Listed {
        let around = successors(graph.container(id), |&id| graph.container(id));
        let around = around.filter(|&id| graph.node(id).kind != NodeKind::Workspace);
        let mut around: Vec<String> = around.map(|id| graph.node(id).name.to_string()).collect();
        around.reverse();
        Listed { id: id.0, name: graph.node(id).name.to_string(), kind: graph.kind(id), around }
    }
}

impl<T> Listing<T> {
    fn new<S>(all: &[S], limit: usize, item: impl Fn(&S) -> T) -> Listing<T> {
        Listing { items: all.iter().take(limit).map(item).collect(), total: all.len() }
    }
}

impl Related {
    fn new(graph: &Graph, selected: NodeId, relation: &Relation) -> Related {
        let ends = match relation.ends[..] {
            [only] if only == selected => &[],
            _ => &relation.ends[..],
        };
        // What someone does with a block says more than that they import it.
        let mut kinds: Vec<(RefKind, u32)> = relation.kinds.clone().into_iter().collect();
        kinds.sort_by_key(|&(kind, _)| kind == RefKind::Import);
        let kinds = kinds.into_iter().map(|(kind, count)| how(kind, count));
        Related {
            block: Listed::new(graph, relation.other),
            how: kinds.collect::<Vec<_>>().join(", "),
            ends: Listing::new(ends, 3, |&end| graph.node(end).name.to_string()),
        }
    }
}

fn behind_title(relations: &[Relation]) -> &'static str {
    let has = |kind| relations.iter().any(|relation| relation.kinds.contains_key(&kind));
    if has(RefKind::Implements) {
        "Implemented by"
    } else if has(RefKind::Extends) {
        "Extended by"
    } else {
        "Overridden by"
    }
}

/// Says what some references do. It has to fit both ends of them.
fn how(kind: RefKind, count: u32) -> String {
    let noun = match kind {
        RefKind::Import => "import",
        RefKind::Call => "call",
        RefKind::Render => "render",
        RefKind::TypeUse => "type use",
        RefKind::Read => "read",
        RefKind::Write => "write",
        RefKind::Macro => "macro call",
        RefKind::Decorate => "decorator",
        RefKind::Instantiate | RefKind::Implements | RefKind::Extends | RefKind::Override => {
            let keyword = match kind {
                RefKind::Instantiate => "new",
                RefKind::Implements => "implements",
                RefKind::Override => "overrides",
                _ => "extends",
            };
            return if count == 1 { keyword.into() } else { format!("{count} × {keyword}") };
        }
    };
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{ending}")
}

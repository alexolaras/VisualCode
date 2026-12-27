use plat_layout::quality::crossings;
use plat_layout::{Ends, GRID, Layout, Line, Pins, Point, Routes, Size, anchored, route, seed};
use plat_model::{Name, Node, NodeId, NodeKind, Tile, TileBlock, TileLine, TileWire, TypeFlavor};
use rayon::prelude::*;

use crate::{Graph, Places, Wires};

/// How a block looks. `ui/src/map/palette.ts` has a color for each, in the same order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockStyle {
    Package = 1,
    Folder,
    File,
    Type,
    Callable,
    Field,
    Value,
    Group,
}

impl BlockStyle {
    fn of(kind: NodeKind) -> BlockStyle {
        match kind {
            NodeKind::Workspace | NodeKind::Package | NodeKind::External => BlockStyle::Package,
            NodeKind::Folder => BlockStyle::Folder,
            NodeKind::Module => BlockStyle::File,
            NodeKind::Type(_) => BlockStyle::Type,
            NodeKind::Callable(_) | NodeKind::Macro => BlockStyle::Callable,
            NodeKind::Field => BlockStyle::Field,
            NodeKind::Value => BlockStyle::Value,
            NodeKind::Group => BlockStyle::Group,
        }
    }
}

/// Places all blocks and returns one tile per container, each before those inside it.
///
/// Blocks that have a place already keep it, and new ones are put around them. Every scope is laid
/// out on its own and then scaled to fit its container. So what happens in one scope never moves a
/// block in another, unless the container changes its size.
pub fn scene(graph: &Graph, wires: &Wires, places: &Places) -> Vec<Tile> {
    let mut tiles = Vec::new();
    Scope::place(graph, wires, places, NodeId::WORKSPACE).pack(graph, wires, None, &mut tiles);
    tiles
}

/// The containers whose contents would be much easier to read if they were laid out anew. That
/// happens over time, because blocks keep their places while the code around them changes.
pub(crate) fn untidy(tiles: &[Tile]) -> Vec<NodeId> {
    let is_untidy = |tile: &&Tile| {
        let size = |block: &TileBlock| Size { width: block.width, height: block.height };
        let sizes: Vec<Size> = tile.blocks.iter().map(size).collect();
        let at = |block: &TileBlock| Point { x: block.x, y: block.y };
        let positions: Vec<Point> = tile.blocks.iter().map(at).collect();
        let between = |wire: &TileWire| Some((wire.from? as usize, wire.to? as usize));
        let ends: Vec<_> = tile.wires.iter().filter_map(between).collect();
        let now = crossings(&sizes, &positions, &ends);
        // Nobody minds a few.
        now > TIDY && now > TIDY + 2 * crossings(&sizes, &seed(&sizes, &ends).positions, &ends)
    };
    tiles.par_iter().filter(is_untidy).map(|tile| tile.id).collect()
}

/// Both sides count in the same units.
const _: () = assert!(plat_layout::FINE == TileLine::FINE);

/// This many crossings are fine in any scope.
const TIDY: usize = 10;

/// A container with its contents in place.
struct Scope {
    id: NodeId,
    /// The container itself. Nobody sees that of the workspace.
    frame: Frame,
    frames: Vec<Frame>,
    layout: Layout,
    /// For the wires of the scope, in their order.
    routes: Routes,
    /// The contents of each block, if it has any.
    contents: Vec<Option<Scope>>,
}

/// Where a scope lies in the one around it.
struct Inset {
    parent: NodeId,
    x: f64,
    y: f64,
    scale: f64,
}

impl Scope {
    fn place(graph: &Graph, wires: &Wires, places: &Places, id: NodeId) -> Scope {
        let children = graph.children(id);
        let contents: Vec<Option<Scope>> = children
            .par_iter()
            .map(|&child| {
                let full = !graph.children(child).is_empty();
                full.then(|| Scope::place(graph, wires, places, child))
            })
            .collect();
        let frame = |(&child, contents): (&NodeId, &Option<Scope>)| match contents {
            Some(scope) => scope.frame,
            None => Frame::empty(graph.node(child)),
        };
        let frames: Vec<Frame> = children.iter().zip(&contents).map(frame).collect();
        let sizes: Vec<Size> = frames.iter().map(|frame| frame.size).collect();
        let ends: Vec<Ends> = scope_wires(graph, wires, id).map(|(ends, _)| ends).collect();
        // What happens outside must not move anything in here.
        let between: Vec<_> = ends.iter().filter_map(|&(from, to)| from.zip(to)).collect();
        let layout = anchored(&sizes, &places.of(children), &between);
        let frame = Frame::around(graph.node(id), layout.size);
        let pins = match graph.node(id).parent {
            Some(_) => frame.pins(layout.size),
            None => Pins::beside(layout.size),
        };
        let routes = route(&sizes, &layout.positions, &pins, &ends);
        Scope { id, frame, layout, routes, frames, contents }
    }

    fn pack(self, graph: &Graph, wires: &Wires, inset: Option<Inset>, out: &mut Vec<Tile>) {
        let Scope { id, frames, layout, routes, contents, .. } = self;
        let block = |((&id, frame), at): ((&NodeId, &Frame), &Point)| {
            let node = graph.node(id);
            TileBlock {
                x: at.x,
                y: at.y,
                width: frame.size.width,
                height: frame.size.height,
                title: frame.title,
                style: BlockStyle::of(node.kind) as u32,
                id,
                name: node.name.clone(),
                signature: signature(graph, id),
            }
        };
        let blocks = graph.children(id).iter().zip(&frames).zip(&layout.positions).map(block);
        let line = |&Line { start, end, before }: &Line| TileLine {
            ends: [start.x, start.y, end.x, end.y],
            before,
        };
        let wires_here = scope_wires(graph, wires, id).zip(routes.wires);
        let position = |end: Option<usize>| end.map(|block| block as u32);
        let wires_here = wires_here.filter_map(|(((from, to), count), line)| {
            Some(TileWire { from: position(from), to: position(to), count, line: line? })
        });
        out.push(Tile {
            id,
            parent: inset.as_ref().map(|inset| inset.parent),
            x: inset.as_ref().map_or(0.0, |inset| inset.x),
            y: inset.as_ref().map_or(0.0, |inset| inset.y),
            scale: inset.as_ref().map_or(1.0, |inset| inset.scale),
            width: layout.size.width,
            height: layout.size.height,
            blocks: blocks.collect(),
            wires: wires_here.collect(),
            lines: routes.lines.iter().map(line).collect(),
        });
        for ((scope, frame), at) in contents.into_iter().zip(&frames).zip(&layout.positions) {
            if let Some(scope) = scope {
                let (x, y, scale) = frame.fit(scope.layout.size);
                let (x, y) = (f64::from(at.x) + x, f64::from(at.y) + y);
                scope.pack(graph, wires, Some(Inset { parent: id, x, y, scale }), out);
            }
        }
    }
}

/// What to write on a block besides its name. The contents of an object type are blocks inside it,
/// so there is no need to say what it consists of.
fn signature(graph: &Graph, id: NodeId) -> Name {
    let is_shown =
        graph.node(id).kind == NodeKind::Type(TypeFlavor::Alias) && !graph.children(id).is_empty();
    if is_shown { Name::default() } else { graph.node(id).signature.clone() }
}

/// The wires of a scope: their ends, as positions among its blocks, and what they stand for.
fn scope_wires(graph: &Graph, wires: &Wires, id: NodeId) -> impl Iterator<Item = (Ends, u32)> {
    let children = graph.children(id);
    let position = |id| children.binary_search(&id).expect("wires connect blocks of one scope");
    let wires = wires.get(&id).into_iter().flatten();
    wires.map(move |wire| ((wire.from.map(position), wire.to.map(position)), wire.count))
}

/// The outside of a block.
#[derive(Clone, Copy)]
struct Frame {
    size: Size,
    title: i32,
}

/// Space between the edge of a container and its contents.
const MARGIN: i32 = 8;
const MIN_TITLE: i32 = 32;
const MAX_TITLE: i32 = 128;
/// Contents are never drawn larger than this, or their names would rival the container's.
const MAX_SCALE: f64 = 0.7;

/// Side lengths for containers, a quarter apart. With so few of them, a container keeps its size
/// while its contents change a little.
const SIDES: [i32; 18] = [
    96, 120, 152, 192, 240, 304, 384, 480, 608, 768, 960, 1216, 1536, 1920, 2432, 3072, 3840, 4864,
];

/// Shapes for containers: up to which width per 100 of height to use it, and the resulting width
/// and height per 100 of the side.
const SHAPES: [(i64, i32, i32); 7] = [
    (42, 59, 168),
    (60, 71, 141),
    (85, 84, 119),
    (120, 100, 100),
    (170, 119, 84),
    (240, 141, 71),
    (i64::MAX, 168, 59),
];

impl Frame {
    /// A block without contents. Longer code gets a higher block, but only slowly.
    fn empty(node: &Node) -> Frame {
        let height = MIN_TITLE + 16 * (node.lines.max(1).ilog2() as i32 - 1).clamp(0, 6);
        Frame { size: Size { width: name_width(node, MIN_TITLE, 320), height }, title: MIN_TITLE }
    }

    /// A block around contents of the given size.
    fn around(node: &Node, contents: Size) -> Frame {
        // The side grows with the 3/4 power of the contents: more code takes more room, yet a
        // package with a thousand files does not dwarf one with ten. This is
        // `side >= 2 * area.powf(3 / 8)`, in whole numbers so that every machine agrees.
        let area = contents.width.max(1) as u128 * contents.height.max(1) as u128;
        let fits = |side: &&i32| (**side as u128 / 2).pow(8) >= area.pow(3);
        let side = *SIDES.iter().find(fits).unwrap_or(&SIDES[SIDES.len() - 1]);

        let aspect = i64::from(contents.width) * 100 / i64::from(contents.height.max(1));
        let (_, width, height) =
            SHAPES.into_iter().find(|&(limit, ..)| aspect < limit).unwrap_or(SHAPES[3]);
        let title = up_to_grid(side / 8).clamp(MIN_TITLE, MAX_TITLE);
        let width = up_to_grid(side * width / 100) + 2 * MARGIN;
        let height = up_to_grid(side * height / 100) + title + MARGIN;
        let width = width.max(name_width(node, title, side * 3 / 2));
        Frame { size: Size { width, height }, title }
    }

    /// Where contents of the given size go, and how much smaller they are drawn: as large as
    /// fits below the title, and centered there.
    fn fit(&self, contents: Size) -> (f64, f64, f64) {
        let [width, height] = [contents.width, contents.height].map(f64::from);
        let room = (
            f64::from(self.size.width - 2 * MARGIN),
            f64::from(self.size.height - self.title - MARGIN),
        );
        let scale = (room.0 / width).min(room.1 / height).min(MAX_SCALE);
        let x = f64::from(MARGIN) + (room.0 - scale * width) / 2.0;
        let y = f64::from(self.title) + (room.1 - scale * height) / 2.0;
        // The height where wires arrive has to be a whole number for the contents as well. That
        // moves them down by less than one of their units.
        let door = self.door();
        let y = y.max(door - scale * ((door - y) / scale).floor());
        (x, y, scale)
    }

    /// The height where wires arrive and leave.
    fn door(&self) -> f64 {
        f64::from(self.size.height / 2)
    }

    /// Where wires pass through its sides, as its contents see it.
    fn pins(&self, contents: Size) -> Pins {
        let (x, y, scale) = self.fit(contents);
        let y = ((self.door() - y) / scale).round() as i32;
        let left = -(x / scale).ceil() as i32;
        let right = ((f64::from(self.size.width) - x) / scale).ceil() as i32;
        Pins { left: Point { x: left, y }, right: Point { x: right, y } }
    }
}

/// How wide a block has to be to show its name. Letters are half as high as the title, and a bit
/// more than half as wide as they are high.
fn name_width(node: &Node, title: i32, limit: i32) -> i32 {
    let letters = node.name.chars().count().min(200) as i32;
    up_to_grid(letters * title * 10 / 32 + title * 5 / 8).clamp(120, limit.max(120))
}

fn up_to_grid(length: i32) -> i32 {
    (length + GRID - 1).div_euclid(GRID) * GRID
}

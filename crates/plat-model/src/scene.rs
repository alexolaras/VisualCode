use crate::{Name, NodeId};

/// One scope as the map view receives it: the blocks inside a container and
/// the wires between them.
///
/// A big repository has thousands of scopes, and the view asks only for those
/// it is about to show. `ui/src/map/tile.ts` is the reader for [`Tile::encode`].
#[derive(Clone, PartialEq, Debug)]
pub struct Tile {
    /// The container.
    pub id: NodeId,
    /// The scope in which the container is one of the blocks.
    pub parent: Option<NodeId>,
    /// Where the inner canvas lies in the coordinates of the parent scope, and
    /// how much smaller it is drawn. Double precision, because nesting
    /// multiplies the scales.
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    /// Size of the inner canvas, in its own coordinates.
    pub width: i32,
    pub height: i32,
    pub blocks: Vec<TileBlock>,
    pub wires: Vec<TileWire>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct TileBlock {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Height of the strip at the top that holds the name.
    pub title: i32,
    /// Selects the color. The view has the palette.
    pub style: u32,
    /// If the block has contents, they are in the tile with the same id.
    pub id: NodeId,
    pub name: Name,
}

/// All references from one block to another, drawn as one wire.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TileWire {
    /// Positions in [`Tile::blocks`].
    pub from: u32,
    pub to: u32,
    pub count: u32,
}

impl Tile {
    const MAGIC: u32 = u32::from_le_bytes(*b"PLT2");
    const HEADER: usize = 64;

    /// Appends the packed form. Tiles can be sent several in one message, since
    /// each one says how long it is.
    ///
    /// Everything is little-endian and aligned to four bytes, so the view can
    /// use the arrays in place:
    ///
    /// ```text
    ///  0  magic, total length, id, parent (all ones if none)    4 x u32
    /// 16  x, y, scale                                           3 x f64
    /// 40  width, height                                         2 x i32
    /// 48  number of blocks, number of wires, bytes of text, 0   4 x u32
    /// 64  x, y, width, height of each block                     i32
    ///     title height of each block                            i32
    ///     style of each block                                   u32
    ///     id of each block                                      u32
    ///     where the name of each block ends in the text         u32
    ///     from, to, count of each wire                          u32
    ///     names as UTF-8, padded with zeros
    /// ```
    pub fn encode(&self, out: &mut Vec<u8>) {
        let text: usize = self.blocks.iter().map(|block| block.name.len()).sum();
        let length = Self::HEADER
            + self.blocks.len() * 32
            + self.wires.len() * 12
            + text.next_multiple_of(4);
        out.reserve(length);
        let start = out.len();
        let words = |out: &mut Vec<u8>, words: &[u32]| {
            words.iter().for_each(|word| out.extend(word.to_le_bytes()))
        };

        let parent = self.parent.map_or(u32::MAX, |parent| parent.0);
        words(out, &[Self::MAGIC, length as u32, self.id.0, parent]);
        [self.x, self.y, self.scale].iter().for_each(|number| out.extend(number.to_le_bytes()));
        words(out, &[self.width as u32, self.height as u32]);
        words(out, &[self.blocks.len() as u32, self.wires.len() as u32, text as u32, 0]);
        for block in &self.blocks {
            words(out, &[block.x, block.y, block.width, block.height].map(|number| number as u32));
        }
        self.blocks.iter().for_each(|block| words(out, &[block.title as u32]));
        self.blocks.iter().for_each(|block| words(out, &[block.style]));
        self.blocks.iter().for_each(|block| words(out, &[block.id.0]));
        let mut end = 0;
        for block in &self.blocks {
            end += block.name.len() as u32;
            words(out, &[end]);
        }
        self.wires.iter().for_each(|wire| words(out, &[wire.from, wire.to, wire.count]));
        self.blocks.iter().for_each(|block| out.extend(block.name.as_bytes()));
        out.resize(start + length, 0);
    }
}

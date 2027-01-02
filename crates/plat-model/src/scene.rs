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
    /// Sorted by their ends, with those that come in from the outside first.
    pub wires: Vec<TileWire>,
    /// What the wires consist of. Each comes after the one it continues.
    pub lines: Vec<TileLine>,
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
    /// What the code says after the name. Empty if there is nothing to show.
    pub signature: Name,
}

/// All references from one block to another, drawn as one wire.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TileWire {
    /// Positions in [`Tile::blocks`]. `None` stands for whatever is outside of the container. The
    /// wire then ends at the side of that, where another one goes on in the scope around it.
    pub from: Option<u32>,
    pub to: Option<u32>,
    pub count: u32,
    /// The last of its lines, by its position in [`Tile::lines`]. The others are those that it
    /// continues.
    pub line: u32,
}

/// A straight part of one or more wires.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TileLine {
    /// x and y of both ends, in units of 1 / [`TileLine::FINE`].
    pub ends: [i32; 4],
    /// The line that ends where this one starts. `None` if a block is there.
    pub before: Option<u32>,
}

impl TileLine {
    /// Wires can be closer together than whole units allow.
    pub const FINE: i32 = 8;
}

impl Tile {
    const MAGIC: u32 = u32::from_le_bytes(*b"PLT5");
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
    /// 48  number of blocks, wires, bytes of text, lines         4 x u32
    /// 64  x, y, width, height of each block                     i32
    ///     title height of each block                            i32
    ///     style of each block                                   u32
    ///     id of each block                                      u32
    ///     where the name of each block ends in the text         u32
    ///     where the signature of each block ends in the text    u32
    ///     from, to, count, last line of each wire               u32
    ///         (from or to is all ones if that is outside)
    ///     x, y of the start and the end of each line            i32
    ///     the line before each line (all ones if none)          u32
    ///     all names and then all signatures as UTF-8, padded with zeros
    /// ```
    pub fn encode(&self, out: &mut Vec<u8>) {
        let names = self.blocks.iter().map(|block| &block.name);
        let texts = names.chain(self.blocks.iter().map(|block| &block.signature));
        let text: usize = texts.clone().map(|text| text.len()).sum();
        let length = Self::HEADER
            + self.blocks.len() * 36
            + self.wires.len() * 16
            + self.lines.len() * 20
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
        let lengths = [self.blocks.len(), self.wires.len(), text, self.lines.len()];
        words(out, &lengths.map(|length| length as u32));
        for block in &self.blocks {
            words(out, &[block.x, block.y, block.width, block.height].map(|number| number as u32));
        }
        self.blocks.iter().for_each(|block| words(out, &[block.title as u32]));
        self.blocks.iter().for_each(|block| words(out, &[block.style]));
        self.blocks.iter().for_each(|block| words(out, &[block.id.0]));
        let mut end = 0;
        for text in texts.clone() {
            end += text.len() as u32;
            words(out, &[end]);
        }
        for TileWire { from, to, count, line } in &self.wires {
            let [from, to] = [from, to].map(|end| end.unwrap_or(u32::MAX));
            words(out, &[from, to, *count, *line]);
        }
        self.lines.iter().for_each(|line| words(out, &line.ends.map(|end| end as u32)));
        self.lines.iter().for_each(|line| words(out, &[line.before.unwrap_or(u32::MAX)]));
        texts.for_each(|text| out.extend(text.as_bytes()));
        out.resize(start + length, 0);
    }
}

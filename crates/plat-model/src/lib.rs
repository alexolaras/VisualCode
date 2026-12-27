//! The vocabulary shared by every other crate: symbol keys, nodes, reference
//! kinds, hashes and text positions.
//!
//! Nothing here does I/O or knows about a particular programming language.

mod hash;
mod key;
mod node;
mod reference;
mod scene;
mod text;

pub use hash::{H128, Hasher128};
pub use key::{DescKind, Descriptor, LangId, Name, ParseKeyError, SymbolKey};
pub use node::{CallFlavor, DeclHashes, Node, NodeId, NodeKind, TypeFlavor};
pub use reference::{RefKind, Why};
pub use scene::{Tile, TileBlock, TileLine, TileWire};
pub use text::{LineCol, LineIndex, Span};

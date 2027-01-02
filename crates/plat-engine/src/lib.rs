//! Turns a folder with source code into a map.
//!
//! 1. [`Folder`] reads the files.
//! 2. [`Graph`] makes blocks of packages, folders or namespaces, files and declarations.
//! 3. [`resolve()`] asks language servers where the references in the code lead.
//! 4. [`Links`] are what is left of the answers: which reference leads to which block.
//! 5. [`wires`] draws each reference in the scope where it connects two blocks, and in the containers
//!    around its ends.
//! 6. [`scene`] places the blocks and packs everything for the view.
//!
//! A [`Map`] does all of this, and takes over what was saved about the folder the last time. It also
//! answers questions about the blocks: which ones have a certain name, what uses them, what
//! their code is, and where to find it. [`Live`] keeps it up to date while the code changes.
//!
//! The first two only read files, so they are safe with any folder. The third runs language
//! servers, which may run code from the folder. Never do that before the user trusts it.

mod answers;
mod code;
mod doubts;
mod find;
mod folder;
mod graph;
mod groups;
mod health;
mod heritage;
mod imports;
mod leads;
mod links;
mod live;
mod map;
mod overrides;
mod packages;
mod places;
mod references;
mod relations;
mod resolve;
mod scene;
mod setup;
mod trace;
mod watch;
mod words;

pub use answers::Answers;
pub use code::{Excerpt, Piece, Position};
pub use find::Found;
pub use folder::{Folder, Omission};
pub use graph::Graph;
pub use health::Health;
pub use links::Links;
pub use live::{Live, Servers, State, Wish};
pub use map::Map;
pub use places::Places;
pub use references::{Reference, Wire, Wires, references, wires};
pub use relations::{Relation, Relations};
pub use resolve::{LanguageServer, Progress, ResolveError, Sessions, resolve};
pub use scene::{BlockStyle, scene};
pub use trace::Traced;

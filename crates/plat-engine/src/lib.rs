//! Turns a folder with source code into a map.
//!
//! 1. [`Folder`] reads the files.
//! 2. [`Graph`] makes blocks of packages, folders, files and declarations.
//! 3. [`resolve`] asks a language server where the references in the code lead.
//! 4. [`wires`] draws each reference in the one scope where it connects two blocks.
//! 5. [`scene`] places the blocks and packs everything for the view.
//!
//! The first two only read files, so they are safe with any folder. The third runs a language
//! server, which may run code from the folder. Never do that before the user trusts it.

mod folder;
mod graph;
mod health;
mod packages;
mod references;
mod resolve;
mod scene;

pub use folder::{Folder, Omission};
pub use graph::Graph;
pub use health::Health;
pub use references::{Reference, Wire, Wires, references, wires};
pub use resolve::{Answers, Progress, ResolveError, resolve};
pub use scene::{BlockStyle, scene};

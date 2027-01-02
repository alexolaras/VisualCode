//! Turns one source file into facts: what it declares and what it refers to.
//!
//! This crate knows where a reference is and what kind it is. It never says
//! what a reference points to; that is a language server's job.

mod extract;
mod grammar;
mod hashing;
mod locals;
mod signature;
mod source;
mod surroundings;
mod tokens;
mod vue;

pub use extract::{Alias, Decl, FileFacts, ImplHeader, NumberedPath, Site, extract};
pub use grammar::Grammar;
pub use source::SourceFile;
pub use tokens::Token;

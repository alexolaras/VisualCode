//! Asks language servers what references point to.
//!
//! The rules that keep wires from vanishing silently live here:
//!
//! - An error is not "no definition". Transient errors are retried, and what
//!   still fails is reported as a failure.
//! - A bounded number of requests is in flight at once, because servers reject
//!   what they cannot queue.
//! - Documents never change while a query is running.
//! - Every batch names the version of the file it was made from, and answers
//!   about any other version are discarded.

mod client;
mod codec;
mod join;
mod protocol;
mod server;
mod workspace;

pub use client::{
    Answer, Batch, Change, Client, Event, Failure, Limits, Location, Readiness, Settings, Stale,
    StartError, Status,
};
pub use join::{Joined, Sources, join};
pub use server::{Server, ServerSpec};
pub use workspace::{Place, RelPath, Workspace};

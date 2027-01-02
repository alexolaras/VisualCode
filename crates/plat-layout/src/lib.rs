//! Places the blocks of one scope.
//!
//! A scope is a container with its direct children. Every scope is laid out on
//! its own, so no layout ever has more than a few hundred blocks.
//!
//! All arithmetic is on whole numbers and nothing is random, so the same input
//! gives the same map on every machine.

mod anchored;
mod coordinates;
mod cycles;
mod layering;
mod ordering;
pub mod quality;
mod routing;
mod seed;
mod tracks;

pub use anchored::{Place, anchored};
pub use routing::{Ends, FINE, Line, Pins, Routes, route};
pub use seed::{Layout, seed};

/// Block sizes and positions are multiples of this.
pub const GRID: i32 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// The top left corner of a block, relative to its container.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

fn up_to_grid(length: i32) -> i32 {
    (length + GRID - 1).div_euclid(GRID) * GRID
}

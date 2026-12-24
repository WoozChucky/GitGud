//! Commit graph engine — pure, no I/O.
//!
//! [`layout`] assigns every commit and every line between commits to a lane,
//! for the feed of the web interface and the CLI.
//!
//! The native interface reads whole histories, so it has a compact
//! [`model`] that the [`builder`] extends commit by commit with the same lanes.
//! [`geometry`] holds the measures of the graph column and [`paint`] says what
//! to draw for the visible rows, without knowing any interface toolkit.

pub mod builder;
pub mod geometry;
pub mod layout;
pub mod model;
pub mod paint;
#[cfg(test)]
mod samples;

pub use builder::{LaneBuilder, ModelBuilder, NewCommit};
pub use layout::{assign_lanes, Edge, GraphCommit, LaneLayout};
pub use model::{GraphModel, Oid};

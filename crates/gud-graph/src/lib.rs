//! Commit graph engine — pure, no I/O.
//!
//! Assigns every commit and every line between commits to a lane.

pub mod layout;

pub use layout::{assign_lanes, Edge, GraphCommit, LaneLayout};

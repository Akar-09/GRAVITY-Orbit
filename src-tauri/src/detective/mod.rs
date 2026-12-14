#![forbid(unsafe_code)]

pub mod diff_engine;

pub use diff_engine::{compare_snapshot_trees, inspect_snapshot_diff_folder};

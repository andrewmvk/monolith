pub mod apply;
pub mod engine;
pub mod first_run;
pub mod journal;
pub mod merge;
pub mod model;
pub mod plan;
pub mod sidecar;
pub mod snapshot;
pub mod text;
pub mod undo;
pub mod workspace;

#[cfg(test)]
pub(crate) mod testing;

pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
pub const MAX_BASELINE_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TRACKED_FILES: usize = 5_000;
pub const MAX_WALK_DEPTH: usize = 12;
pub const MAX_READ_BYTES_PER_RECONCILE: u64 = 64 * 1024 * 1024;
pub const MAX_BINARY_HASH_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_MERGE_LINES: usize = 20_000;
pub const MAX_EDIT_DISTANCE: usize = 4_000;
pub const MAX_CONFLICT_HUNKS: usize = 50;
pub const MAX_RECORDS: usize = 5_000;
pub const MAX_VALUE_BYTES: usize = 4 * 1024;
pub const MAX_HUNK_LINES: usize = 40;
pub const MAX_HUNK_BYTES: usize = 4 * 1024;
pub const MAX_PREVIEW_PATHS: usize = 200;

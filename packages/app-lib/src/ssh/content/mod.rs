//! The content of a user-owned server: mods, plugins and data packs found
//! over SFTP, the flags kept for them and the manifest mirrored to the
//! server.
pub mod inspect;
pub mod manifest;
pub mod model;
pub mod ops;
pub mod pack;
pub mod pack_io;
pub mod progress;
pub mod reconcile;
pub mod scan;
pub mod sync;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pack_tests;

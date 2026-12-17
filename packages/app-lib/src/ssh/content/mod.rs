//! The content of a user-owned server: mods, plugins and data packs found
//! over SFTP, what is remembered about them and the manifest on the server
//! that keeps their flags.
pub mod inspect;
pub mod manifest;
pub mod model;
pub mod ops;
pub mod pack;
pub mod pack_io;
pub mod progress;
pub mod publish;
pub mod reconcile;
pub mod scan;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pack_tests;

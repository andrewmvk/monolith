//! Backups of a user-owned server as zip archives on this computer.
//!
//! There is no shell on the host, so nothing is zipped there: the files are
//! streamed over SFTP into a zip next to the app's data, and restoring
//! streams its entries back. [`rules`] says what goes in, [`plan`] finds it,
//! and the archive itself is written and read by the SFTP client.
pub mod plan;
pub mod restore;
pub mod rules;

#[cfg(test)]
mod tests;

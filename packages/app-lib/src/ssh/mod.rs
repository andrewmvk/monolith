//! A thin layer over `russh` and `russh-sftp` for user-owned SSH servers.
//!
//! Remote paths are POSIX strings and are never converted to `PathBuf`.
pub mod backup;
pub mod connection;
pub mod content;
pub mod crypto;
pub mod fingerprint;
pub mod install;
pub mod log_tail;
pub mod manager;
pub mod metrics;
pub mod properties;
pub mod rcon;
pub mod remote_path;
pub mod sftp;
pub mod validation;

#[cfg(test)]
mod modpack_fixture;
#[cfg(test)]
mod modpack_history_tests;
#[cfg(test)]
mod modpack_sync_tests;
#[cfg(test)]
mod modpack_update_tests;
#[cfg(test)]
mod sftp_tests;
#[cfg(test)]
mod test_sftp;
#[cfg(test)]
mod tests;

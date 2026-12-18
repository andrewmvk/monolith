//! Putting the server jar of a loader on a server over SFTP.
//!
//! Installing a single jar means downloading it here, checking it and writing
//! it with the same atomic replace the other file operations use. Forge,
//! NeoForge and Quilt ship an installer instead; it is downloaded into the
//! server folder, and a `start.sh` runs it the first time the server starts.
//! See [`source::target_for`].
pub mod installer;
pub mod resolve;
pub mod run;
pub mod source;
pub mod start_script;

#[cfg(test)]
mod installer_tests;
#[cfg(test)]
mod tests;

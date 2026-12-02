//! Putting the server jar of a loader on a server over SFTP, and working out
//! what a server already runs.
//!
//! There is no shell on the host, so installing means downloading the jar
//! here, checking it and writing it with the same atomic replace the other
//! file operations use. The loaders that need their installer run are not
//! installable; see [`source::platform_for`].
pub mod detect;
pub mod resolve;
pub mod run;
pub mod source;

#[cfg(test)]
mod tests;

//! Invites to a self-hosted server and the updates of them.
//!
//! An invite is a player-only `.mrpack` with one more entry at its top,
//! [`manifest::MANIFEST_ENTRY`], that says which server it is for. The owner
//! may publish an `update.json` to the update service of the build, signed
//! with a key that only the owner's computer holds, and the players who joined
//! fetch it to get newer revisions of the pack. None of this involves an
//! account: the only network access is to the update service the build was
//! made with and to the hosts the pack's files are on.
pub mod base;
pub mod compose;
pub mod config_bundle;
pub mod config_publication;
pub mod config_sync;
pub mod delta;
pub mod diff;
pub mod manifest;
pub mod read;
pub mod service;
pub mod stage;
pub mod tree;
pub mod update;

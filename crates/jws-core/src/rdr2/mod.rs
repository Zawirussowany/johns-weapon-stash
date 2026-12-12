//! The game's own files, read straight from its RPF8 archives.
//!
//! The archives are encrypted with keys that only exist in the running game, so the stash's game
//! plugin reads them once (see `plugin/`) and the app keeps them in the player's stash folder.

pub mod crypto;
pub mod game;
pub mod ids;
pub mod meta;
pub mod rpf;
pub mod ytd;

pub use crypto::Keys;
pub use rpf::{Archive, Entry};

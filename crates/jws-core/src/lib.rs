//! John's Weapon Stash engine: turns RDR2 weapon *replacement* mods into *add-on* weapons that sit
//! next to the original guns, installed as one Lenny's Mod Loader (LML) mod.

pub mod ai;
pub mod debug;
pub mod family;
pub mod hash;
pub mod keyread;
pub mod lines;
pub mod lml;
pub mod modpkg;
pub mod recipe;
pub mod stash;
pub mod rdr2;
pub mod text;
pub mod vanilla;
pub mod xml;

pub use recipe::{build, Build, FileData, GunSpec, Packaging, SharedSources};

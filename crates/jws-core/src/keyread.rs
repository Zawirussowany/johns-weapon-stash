//! Reading the game's archive keys, once per PC.
//!
//! The cipher tables and one key are in RDR2.exe; the other keys only exist while the game runs. The
//! app puts a small plugin (`JohnsWeaponStash.asi`, see `app/plugin`) next to the game and writes the
//! 32 bytes every key starts with to `JohnsWeaponStash/key-prefix.bin`. While the game starts, the
//! plugin copies every block of memory that begins with them to `JohnsWeaponStash/found-keys.bin`.
//! The app keeps only blocks that match a known key fingerprint and, once they open the files it
//! needs, stores them in the stash and takes the plugin away again. Nothing leaves the PC.

use crate::rdr2::crypto::{self, Keys};
use crate::rdr2::game::GameArchives;
use crate::vanilla::{keys_file, WANTED};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

const PLUGIN_NAME: &str = "JohnsWeaponStash.asi";

/// The plugin, built by `app/plugin/build.sh`. On Windows it ships as its own file next to the app:
/// a program with another program inside it looks like a dropper to antivirus scanners, which
/// flagged 0.2.0's exe (the plugin alone is a few kilobytes and easy to check).
#[cfg(all(not(windows), jws_plugin))]
fn plugin_bytes() -> Result<Vec<u8>> {
    Ok(include_bytes!(env!("JWS_PLUGIN")).to_vec())
}

/// A build from the source without the plugin built first (build.rs).
#[cfg(all(not(windows), not(jws_plugin)))]
fn plugin_bytes() -> Result<Vec<u8>> {
    bail!("this build of the app has no game plugin: build it with plugin/build.sh (needs MinGW-w64), then build the app again")
}

#[cfg(windows)]
fn plugin_bytes() -> Result<Vec<u8>> {
    let exe = std::env::current_exe().context("finding the app's folder")?;
    let p = exe.with_file_name(PLUGIN_NAME);
    std::fs::read(&p).with_context(|| {
        format!(
            "reading {}: it comes with the app and must stay next to it. Unpack the whole download again \
             (if it's missing right after unpacking, your antivirus may have taken it: allow it, the app \
             takes it out of the game folder again once the keys are read)",
            p.display()
        )
    })
}
/// The plugin's folder in the game folder (not the LML mod folder, which is `lml/JohnsWeaponStash`).
const PLUGIN_DIR: &str = "JohnsWeaponStash";
const PREFIX_LEN: usize = 32;

fn plugin_dir(game: &Path) -> PathBuf {
    game.join(PLUGIN_DIR)
}

fn exe_secrets(stash_dir: &Path) -> PathBuf {
    stash_dir.join("exe-secrets.bin")
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KeyState {
    /// the stash has keys that open the files it needs
    pub have_keys: bool,
    /// keys known (of 166)
    pub keys: usize,
    /// the plugin is waiting for the game to start
    pub waiting: bool,
    /// the plugin is still in the game folder
    pub plugin_installed: bool,
    /// the plugin's last log line
    pub last_log: String,
}

pub fn state(game: Option<&Path>, stash_dir: &Path) -> KeyState {
    let keys = std::fs::read(keys_file(stash_dir)).ok().map_or(0, |d| crypto::count_store(&d).keys);
    let mut s = KeyState { have_keys: keys > 0, keys, ..Default::default() };
    if let Some(game) = game {
        s.waiting = plugin_dir(game).join("key-prefix.bin").is_file();
        s.plugin_installed = game.join(PLUGIN_NAME).is_file();
        s.last_log = std::fs::read_to_string(plugin_dir(game).join("plugin.log"))
            .ok()
            .and_then(|t| t.lines().last().map(str::to_owned))
            .unwrap_or_default();
    }
    s
}

/// Get ready: keep the secrets RDR2.exe holds, and put the plugin and its request in the game folder.
/// The player then starts the game once.
pub fn start(game: &Path, stash_dir: &Path) -> Result<()> {
    let exe_path = game.join("RDR2.exe");
    let exe = std::fs::read(&exe_path).with_context(|| format!("reading {}", exe_path.display()))?;
    let found = crypto::find_secrets(&exe, &crypto::all_ids());
    let key_ids: std::collections::HashSet<[u8; 16]> =
        crate::rdr2::ids::KEY_IDS.iter().map(|i| crypto::decode_id(i)).collect();
    let Some(key) = found.iter().find(|b| key_ids.contains(&crypto::fingerprint(b))) else {
        bail!("this RDR2.exe doesn't look like the version the app knows (no archive key in it)");
    };
    let c = crypto::count_store(&crypto::store_bytes(&found));
    if c.tables < 565 || !c.iv {
        bail!("this RDR2.exe doesn't look like the version the app knows (cipher tables missing)");
    }
    std::fs::create_dir_all(stash_dir)?;
    std::fs::write(exe_secrets(stash_dir), crypto::store_bytes(&found))?;
    let dir = plugin_dir(game);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for old in ["found-keys.bin", "found-keys.tmp", "plugin.log"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    let asi = game.join(PLUGIN_NAME);
    let plugin = plugin_bytes()?;
    if std::fs::read(&asi).ok() != Some(plugin.clone()) {
        std::fs::write(&asi, &plugin).with_context(|| format!("writing {}", asi.display()))?;
    }
    std::fs::write(dir.join("key-prefix.bin"), &key[..PREFIX_LEN])?;
    Ok(())
}

/// How far the plugin got.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// keys known so far (of 166)
    pub keys: usize,
    /// the keys open every file the app needs; they are kept now
    pub done: bool,
}

/// Look at what the plugin found. Once the keys open every file the app needs, they are kept in the
/// stash and the plugin's request is removed (the plugin itself goes once the game is closed).
pub fn check(game: &Path, stash_dir: &Path) -> Result<Progress> {
    let found = match std::fs::read(plugin_dir(game).join("found-keys.bin")) {
        Ok(d) => d,
        Err(_) => return Ok(Progress { keys: 0, done: false }),
    };
    let mut all = std::fs::read(exe_secrets(stash_dir)).context("start reading the keys again")?;
    all.extend(found);
    let store = crypto::store_bytes(&crypto::find_secrets_in_store(&all));
    let keys = crypto::count_store(&store).keys;
    let Ok(k) = Keys::from_store(&store) else { return Ok(Progress { keys, done: false }) };
    let files = GameArchives::open(game, k)?.read_all(&WANTED)?;
    if files.iter().any(Option::is_none) {
        return Ok(Progress { keys, done: false });
    }
    std::fs::write(keys_file(stash_dir), &store)?;
    let _ = std::fs::remove_file(exe_secrets(stash_dir));
    let _ = cleanup(game);
    Ok(Progress { keys, done: true })
}

/// Take the plugin and its files out of the game folder. The plugin can only go while the game is
/// closed; returns whether everything is gone.
pub fn cleanup(game: &Path) -> Result<bool> {
    let dir = plugin_dir(game);
    if dir.is_dir() {
        for f in ["key-prefix.bin", "found-keys.bin", "found-keys.tmp", "plugin.log"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let _ = std::fs::remove_dir(&dir);
    }
    let asi = game.join(PLUGIN_NAME);
    if asi.is_file() {
        if crate::stash::game_running() {
            return Ok(false);
        }
        std::fs::remove_file(&asi).with_context(|| format!("removing {}", asi.display()))?;
    }
    Ok(!dir.exists() && !asi.exists())
}

/// Stop waiting for the game: same as cleaning up.
pub fn cancel(game: &Path) -> Result<bool> {
    cleanup(game)
}

//! The game's own copies of the files the add-on is merged into, so no other mod has to provide
//! them. They are read from the game's archives with the keys captured from the running game,
//! converted to XML once, and kept in the stash (`game/`) until the game's archives change.

use crate::hash::{joaat, joaat_literal};
use crate::rdr2::game::{top_hashes, archive_path, GameArchives};
use crate::rdr2::{meta, Keys};
use crate::recipe::game_path;
use crate::text::{decode, read_text, write_text};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Bumped whenever the conversion changes, so copies made by an older version are made again.
/// 5: the update packs' weapon part files, the packs' weapon files by game path, and the names of the
/// update guns' models for the catalogue.
const FORMAT: u32 = 5;

/// The weapon wheel's icons, one texture per gun named after it (`weapon_rifle_springfield`).
pub const WHEEL_ICONS: &str = "multiwheel_weapons.ytd";
/// Map icons the app's screens use.
const MAP_ICONS: (&str, &[&str]) = ("blips.ytd", &["blip_chest", "blip_shop_gunsmith"]);

/// The game's texture dictionary chain (a reference for the base gun's texture links).
pub const TXDCHAIN: &str = "platform:/packs/base/data/weapontxdchain.ymt";
/// The game's weapon wheel slots (a reference for the base gun's places on the wheel).
pub const QS_SLOTS: &str = "update:/x64/packs/base/data/ai/quickselectslots.ymt";

/// Weapon info files larger than this aren't looked at when searching for the game's other weapon
/// info files (they hold one to a few guns each and are far smaller).
const WEAPON_INFO_MAX: u64 = 1 << 20;

/// The update packs' weapon part files the app can read: the parts of the Navy Revolver, the
/// M1899 Pistol, the Evans Repeater, the LeMat Revolver and the Elephant Rifle are defined there
/// (seen with `jws rpf find`, game build of December 2026).
pub const PACK_COMPONENTS: [&str; 5] = [
    "update:/pack_patch/mp006/common/data/ai/weaponcomponents.meta",
    "update:/pack_patch/dlc_content_extra/common/data/ai/weaponcomponents.meta",
    "update:/pack_patch/dlc_content_extra/common/data/ai/003_weaponcomponents.meta",
    "update:/pack_patch/dlc_content_extra/common/data/ai/004_weaponcomponents.meta",
    "update:/pack_patch/mp007/common/data/ai/weaponcomponents.meta",
];

/// Update packs whose weapon files are looked for by name (`update:/x64/pack_patch/<pack>/data/ai/
/// <weapon>.ymt`): the guns from the updates are in mp006, mp007 and dlc_content_extra.
const PACKS: &[&str] = &[
    "dlc_content_extra", "mp001", "mp002", "mp003", "mp004", "mp005", "mp006", "mp007", "mp008", "mp009", "mp010", "mp011",
    "mp012",
];

static PART_MODEL_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^(?i)(w_[a-z]+_[a-z0-9]+?[0-9]{2})_[a-z0-9_]+$").unwrap());

/// Names of models no readable file spells out, for the catalogue: the update guns' main models
/// (`W_PISTOL_M189902`, only named in their packs' archetypes) from their parts' names
/// (`W_PISTOL_M189902_BARREL01`), and the usual names for the game's guns.
fn model_names(texts: &[&str]) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for t in texts {
        for w in meta::identifiers(t) {
            if let Some(c) = PART_MODEL_RE.captures(w) {
                out.insert(c[1].to_uppercase());
            }
        }
    }
    for (weapon, _) in crate::stash::KNOWN_GUNS {
        let mut parts = weapon.splitn(3, '_').skip(1);
        if let (Some(class), Some(family)) = (parts.next(), parts.next()) {
            for n in 1..=4 {
                out.insert(format!("W_{class}_{family}{n:02}"));
            }
        }
    }
    out.into_iter().collect()
}

/// The game path of an update pack's weapon file, from the hash of its name in the archive and the
/// weapons it defines (each update gun's file is named after the gun).
fn pack_weapon_path(hash: u32, xml: &str) -> Option<String> {
    let names = crate::recipe::weapon_names(xml);
    for n in names {
        let n = n.to_lowercase();
        for pack in PACKS {
            let p = format!("x64/pack_patch/{pack}/data/ai/{n}");
            if joaat(&p) == hash {
                return Some(format!("update:/{p}.ymt"));
            }
        }
    }
    None
}

/// The files we read, text and RBF ones first: they name the models and parts, which lets the PSO
/// files that follow show those names instead of hashes.
pub const WANTED: [&str; 7] = [
    game_path::ARCHETYPES,
    game_path::COMPONENTS,
    game_path::QS_ITEMS,
    QS_SLOTS,
    TXDCHAIN,
    game_path::WEAPONS,
    game_path::CATALOG,
];

/// The archive keys haven't been captured from the game yet.
#[derive(Debug)]
pub struct NeedKeys;

impl std::fmt::Display for NeedKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the app hasn't read the game's archive keys yet (start the game once with the app's key reader)")
    }
}

impl std::error::Error for NeedKeys {}

/// Where the captured keys are kept.
pub fn keys_file(stash_dir: &Path) -> PathBuf {
    stash_dir.join("game-keys.bin")
}

/// The captured keys, if the app has them.
pub fn load_keys(stash_dir: &Path) -> Result<Keys> {
    let f = keys_file(stash_dir);
    let data = std::fs::read(&f).map_err(|_| anyhow::Error::new(NeedKeys))?;
    Keys::from_store(&data).with_context(|| format!("reading {}", f.display()))
}

/// The converted copies.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Copies {
    /// normalised game path -> converted copy
    pub files: BTreeMap<String, PathBuf>,
    /// the game's other weapon info files (their wheel order numbers are taken)
    pub weapon_infos: Vec<PathBuf>,
    /// the weapon wheel's icons as PNG files named after the guns (`weapon_rifle_springfield.png`)
    #[serde(default)]
    pub icons: Option<PathBuf>,
}

impl Copies {
    pub fn get(&self, game_path: &str) -> Option<&Path> {
        self.files.get(&crate::lml::norm_game_path(game_path)).map(PathBuf::as_path)
    }

    /// The game's wheel icon for a gun (`WEAPON_RIFLE_SPRINGFIELD`) or a map icon (`blip_chest`), as
    /// a PNG file.
    pub fn icon(&self, weapon: &str) -> Option<PathBuf> {
        let p = self.icons.as_ref()?.join(format!("{}.png", weapon.to_lowercase()));
        p.is_file().then_some(p)
    }

    fn all_exist(&self) -> bool {
        self.files.values().chain(&self.weapon_infos).all(|p| p.is_file())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Stamp {
    format: u32,
    /// (archive, size, modified seconds)
    archives: Vec<(String, u64, u64)>,
    /// size of the keys file
    keys: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    stamp: Stamp,
    copies: Copies,
}

fn stamp(game: &Path, stash_dir: &Path) -> Result<Stamp> {
    let mut archives = vec![];
    for e in std::fs::read_dir(game).with_context(|| format!("reading {}", game.display()))?.flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        archives.push((e.file_name().to_string_lossy().into_owned(), m.len(), mtime));
    }
    archives.sort();
    let keys = std::fs::metadata(keys_file(stash_dir)).map_or(0, |m| m.len());
    Ok(Stamp { format: FORMAT, archives, keys })
}

/// The folder the copies are kept in.
pub fn copies_dir(stash_dir: &Path) -> PathBuf {
    stash_dir.join("game")
}

/// The game's copies, made now if the stash has none for this version of the game. Fails with
/// [`NeedKeys`] if the keys haven't been captured.
pub fn copies(game: &Path, stash_dir: &Path) -> Result<Copies> {
    let dir = copies_dir(stash_dir);
    let now = stamp(game, stash_dir)?;
    if let Ok(t) = read_text(&dir.join("index.json"))
        && let Ok(ix) = serde_json::from_str::<Index>(&t)
        && ix.stamp == now
        && ix.copies.all_exist()
    {
        return Ok(ix.copies);
    }
    let keys = load_keys(stash_dir)?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("clearing {}", dir.display()))?;
    }
    let copies = extract(game, keys, &dir)?;
    let ix = Index { stamp: now, copies: copies.clone() };
    write_text(&dir.join("index.json"), &serde_json::to_string_pretty(&ix)?)?;
    Ok(copies)
}

/// Read, convert and write the game's files into `dir`.
pub fn extract(game: &Path, keys: Keys, dir: &Path) -> Result<Copies> {
    let ga = GameArchives::open(game, keys)?;
    let wanted: Vec<&str> = WANTED.iter().chain(PACK_COMPONENTS.iter()).copied().collect();
    let found = ga.read_all(&wanted)?;
    let mut names = meta::Names::new();
    // text and RBF first, for the names
    let mut xml: Vec<Option<String>> = vec![None; wanted.len()];
    for (k, f) in found.iter().enumerate() {
        let Some(f) = f else { continue };
        if meta::is_rbf(&f.data) {
            xml[k] = Some(meta::rbf_to_xml(&f.data).with_context(|| format!("converting {}", wanted[k]))?);
        } else if !meta::is_pso(&f.data) {
            xml[k] = Some(decode(&f.data));
        }
        if let Some(x) = &xml[k] {
            names.add_values(meta::identifiers(x));
        }
    }
    let texts: Vec<&str> = xml.iter().flatten().map(String::as_str).collect();
    let models = model_names(&texts);
    names.add_values(models.iter().map(String::as_str));
    for (k, f) in found.iter().enumerate() {
        let Some(f) = f else { continue };
        if meta::is_pso(&f.data) {
            xml[k] = Some(meta::pso_to_xml(&f.data, Some(ga.keys()), &mut names).with_context(|| format!("converting {}", wanted[k]))?);
        }
    }
    drop(found);
    let mut copies = Copies::default();
    for (gp, x) in wanted.iter().zip(xml) {
        let Some(x) = x else { continue };
        let out = dir.join(archive_path(gp));
        write_text(&out, &x)?;
        copies.files.insert(crate::lml::norm_game_path(gp), out);
    }

    // the game's other weapon info files: their wheel order numbers are taken too
    let blob = joaat_literal("CWeaponInfoBlob");
    let skip = top_hashes(&archive_path(game_path::WEAPONS));
    let infos = ga.scan(
        |e| e.ext_id() == 11 && !e.is_resource() && e.size() <= WEAPON_INFO_MAX && !skip.contains(&e.name_hash()),
        |d| meta::is_pso(d) && meta::Pso::parse(d, None).ok().and_then(|p| p.root_type()) == Some(blob),
    )?;
    for (h, f) in infos {
        let Ok(x) = meta::pso_to_xml(&f.data, Some(ga.keys()), &mut names) else { continue };
        let out = dir.join("weapon-info").join(format!("{h:08X}.ymt"));
        write_text(&out, &x)?;
        // the update guns' own files, which a new gun based on one of them is merged into
        if let Some(gp) = pack_weapon_path(h, &x) {
            copies.files.insert(crate::lml::norm_game_path(&gp), out.clone());
        }
        copies.weapon_infos.push(out);
    }
    drop(names);

    // the wheel icons, for the app's screens
    if let Some(f) = ga.find_streamed(WHEEL_ICONS)? {
        let icons = dir.join("icons");
        std::fs::create_dir_all(&icons)?;
        let y = crate::rdr2::ytd::Ytd::parse(&f.data)?;
        for t in &y.textures {
            if let Ok(png) = y.png_trimmed(t) {
                std::fs::write(icons.join(format!("{}.png", t.name.to_lowercase())), png)?;
            }
        }
        if let Some(f) = ga.find_streamed(MAP_ICONS.0)? {
            let y = crate::rdr2::ytd::Ytd::parse(&f.data)?;
            for name in MAP_ICONS.1 {
                if let Some(png) = y.get(name).and_then(|t| y.png(t).ok()) {
                    std::fs::write(icons.join(format!("{name}.png")), png)?;
                }
            }
        }
        copies.icons = Some(icons);
    }
    Ok(copies)
}

/// The file the game uses for `game_path`: the active mod's copy, or the game's own.
pub fn active_or_game(game: &Path, stash_dir: &Path, exclude: &[&str], gp: &str) -> Result<PathBuf> {
    let (active, _) = crate::lml::active_replacements(&game.join("lml"), exclude)?;
    if let Some(p) = active.get(&crate::lml::norm_game_path(gp)) {
        return Ok(p.file.clone());
    }
    let c = copies(game, stash_dir)?;
    c.get(gp).map(Path::to_path_buf).with_context(|| format!("the game's {gp} couldn't be read from its archives"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_looked_up_by_game_path() {
        let mut c = Copies::default();
        c.files.insert(crate::lml::norm_game_path(game_path::WEAPONS), PathBuf::from("w.ymt"));
        assert_eq!(c.get("Update:\\x64\\packs\\base\\data\\ai\\weapons.ymt"), Some(Path::new("w.ymt")));
        assert!(c.get(game_path::CATALOG).is_none());
    }
}

//! Finding the game's own copy of a file in its archives.
//!
//! Entries are named by the hash of their path inside the archive, without the extension when it is
//! one the archive format knows: `update_4.rpf` holds `x64/packs/base/data/ai/weapons` for
//! `update:/x64/packs/base/data/ai/weapons.ymt`, `packs_0.rpf` holds `packs/base/data/ai/weapons`,
//! and some files sit alone in an archive named after them (`x64/data/itemdatabase/catalog_sp.rpf`
//! holding `catalog_sp`). The update archives are searched first, newest first, as the game
//! prefers their copies.

use super::crypto::Keys;
use super::rpf::{Archive, Entry};
use crate::hash::joaat;
use anyhow::Result;
use std::path::{Path, PathBuf};

/// Extensions the archive stores as a type id instead of in the name.
const KNOWN_EXT: &[&str] = &[
    "rpf", "ymf", "ydr", "yft", "ydd", "ytd", "ybn", "ybd", "ypd", "ybs", "ysd", "ymt", "ysc", "ycs", "mrf", "cut", "gfx",
    "ycd", "yld", "ypmd", "ypm", "yed", "ypt", "ymap", "ytyp", "ych", "yldb", "yjd", "yad", "ynv", "yhn", "ypl", "ynd", "yvr",
    "ywr", "ynh", "yfd", "yas",
];

pub struct GameArchives {
    keys: Keys,
    tops: Vec<PathBuf>,
}

/// A file read from the archives.
pub struct GameFile {
    /// where it came from, e.g. `update_4.rpf`
    pub source: String,
    pub data: Vec<u8>,
}

/// `update:/x64/packs/base/data/ai/weapons.ymt` -> `x64/packs/base/data/ai/weapons.ymt`
pub fn archive_path(game_path: &str) -> String {
    let p = game_path.trim().replace('\\', "/").to_lowercase();
    let (dev, rest) = p.split_once(":/").unwrap_or(("", &p));
    let rest = rest.trim_start_matches('/');
    match dev {
        "platform" => format!("x64/{rest}"),
        "common" => format!("common/{rest}"),
        _ => rest.to_owned(),
    }
}

fn without_known_ext(p: &str) -> Option<&str> {
    let (stem, ext) = p.rsplit_once('.')?;
    (!ext.contains('/') && KNOWN_EXT.contains(&ext)).then_some(stem)
}

/// Hashes the entry for `path` may have at the top of an archive.
pub fn top_hashes(path: &str) -> Vec<u32> {
    let mut forms = vec![path.to_owned()];
    if let Some((_, rest)) = path.split_once('/') {
        forms.push(rest.to_owned());
    }
    let mut out = vec![];
    for f in forms {
        if let Some(s) = without_known_ext(&f) {
            out.push(joaat(s));
        }
        out.push(joaat(&f));
    }
    out.dedup();
    out
}

/// Hashes of an archive named after the file (`x64/data/itemdatabase/catalog_sp` for the catalog).
fn own_archive_hashes(path: &str) -> Vec<u32> {
    let stem = path.rsplit_once('.').map_or(path, |(s, _)| s);
    let mut out = vec![joaat(stem)];
    if let Some((_, rest)) = stem.split_once('/') {
        out.push(joaat(rest));
    }
    out
}

/// Hashes of the file inside an archive named after it.
fn inner_hashes(path: &str) -> Vec<u32> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let mut out = vec![];
    if let Some(s) = without_known_ext(file) {
        out.push(joaat(s));
    }
    out.push(joaat(file));
    out
}

impl GameArchives {
    pub fn open(game: &Path, keys: Keys) -> Result<GameArchives> {
        let mut tops: Vec<PathBuf> = std::fs::read_dir(game)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")) && p.is_file())
            .collect();
        // update_4, update_3 … first, then the base archives
        let update_no = |p: &PathBuf| -> Option<u32> {
            let n = p.file_stem()?.to_str()?.to_lowercase();
            n.strip_prefix("update").map(|r| r.trim_start_matches('_').parse().unwrap_or(0))
        };
        tops.sort_by(|a, b| match (update_no(a), update_no(b)) {
            (Some(x), Some(y)) => y.cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        });
        Ok(GameArchives { keys, tops })
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// The archives, in the order they are searched.
    pub fn archives(&self) -> &[PathBuf] {
        &self.tops
    }

    /// The game's copies of several files, in one pass over the archives. `None` where no archive we
    /// can open holds the file.
    pub fn read_all(&self, game_paths: &[&str]) -> Result<Vec<Option<GameFile>>> {
        let paths: Vec<String> = game_paths.iter().map(|p| archive_path(p)).collect();
        let mut out: Vec<Option<GameFile>> = paths.iter().map(|_| None).collect();
        for top in &self.tops {
            if out.iter().all(Option::is_some) {
                break;
            }
            let Ok(a) = Archive::open(top, Some(&self.keys)) else { continue };
            let label = top.file_name().unwrap_or_default().to_string_lossy().into_owned();
            for (k, path) in paths.iter().enumerate() {
                if out[k].is_some() {
                    continue;
                }
                let direct = top_hashes(path)
                    .into_iter()
                    .find_map(|h| a.find(h).find(|(_, e)| e.ext_id() != 0).map(|(i, _)| i));
                if let Some(i) = direct {
                    out[k] = Some(GameFile { source: label.clone(), data: a.read(i, Some(&self.keys))? });
                    continue;
                }
                for h in own_archive_hashes(path) {
                    let Some((i, _)) = a.find(h).find(|(_, e)| e.ext_id() == 0) else { continue };
                    let Ok(inner) = a.open_nested(i, Some(&self.keys)) else { continue };
                    let hit = inner_hashes(path).into_iter().find_map(|h| inner.find(h).next().map(|(j, _)| j));
                    if let Some(j) = hit {
                        out[k] = Some(GameFile { source: label.clone(), data: inner.read(j, Some(&self.keys))? });
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// A streamed file (`multiwheel_weapons.ytd`): streamed files are named by their bare file name and
    /// sit at the top of an archive or in an archive inside it. The first archive in priority order
    /// that has it wins.
    pub fn find_streamed(&self, file_name: &str) -> Result<Option<GameFile>> {
        let lower = file_name.to_lowercase();
        let (stem, ext) = lower.rsplit_once('.').unwrap_or((&lower, ""));
        let want = joaat(stem);
        let ext_id = (0u8..=255).find(|i| super::rpf::extension(*i) == ext && !ext.is_empty());
        let matches = |e: &Entry| e.name_hash() == want && ext_id.is_none_or(|x| e.ext_id() == x);
        for top in &self.tops {
            let Ok(a) = Archive::open(top, Some(&self.keys)) else { continue };
            let label = top.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if let Some(i) = a.entries.iter().position(&matches) {
                return Ok(Some(GameFile { source: label, data: a.read(i, Some(&self.keys))? }));
            }
            for (i, e) in a.entries.iter().enumerate() {
                if e.ext_id() != 0 || e.compressor() != 0 || !self.keys.has_key(e.key_tag()) {
                    continue;
                }
                let Ok(inner) = a.open_nested(i, Some(&self.keys)) else { continue };
                if let Some(j) = inner.entries.iter().position(&matches) {
                    return Ok(Some(GameFile { source: label, data: inner.read(j, Some(&self.keys))? }));
                }
            }
        }
        Ok(None)
    }

    /// Every file stored directly in the archives (not in nested ones) that `pick` selects by its
    /// entry and `keep` accepts by its contents, with the hash of its name. Archives are searched in
    /// priority order and a name already found isn't read again.
    pub fn scan(&self, pick: impl Fn(&Entry) -> bool, keep: impl Fn(&[u8]) -> bool) -> Result<Vec<(u32, GameFile)>> {
        let mut out: Vec<(u32, GameFile)> = vec![];
        let mut seen = std::collections::HashSet::new();
        for top in &self.tops {
            let Ok(a) = Archive::open(top, Some(&self.keys)) else { continue };
            let label = top.file_name().unwrap_or_default().to_string_lossy().into_owned();
            for (i, e) in a.entries.iter().enumerate() {
                if !pick(e) || !self.keys.has_key(e.key_tag()) || !seen.insert(e.name_hash()) {
                    continue;
                }
                let Ok(data) = a.read(i, Some(&self.keys)) else { continue };
                if keep(&data) {
                    out.push((e.name_hash(), GameFile { source: label.clone(), data }));
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_names() {
        assert_eq!(archive_path("update:/x64/packs/base/data/ai/weapons.ymt"), "x64/packs/base/data/ai/weapons.ymt");
        assert_eq!(archive_path("platform:/data/itemdatabase/catalog_sp.ymt"), "x64/data/itemdatabase/catalog_sp.ymt");
        assert_eq!(archive_path("update:\\common\\packs\\base\\data\\weaponarchetypes.meta"), "common/packs/base/data/weaponarchetypes.meta");
        // what the archives were seen to hold (rpf find, game build of December 2026)
        let w = top_hashes("x64/packs/base/data/ai/weapons.ymt");
        assert!(w.contains(&0x132A_7590)); // update_4.rpf
        assert!(w.contains(&0xBA3D_5EA9)); // packs_0.rpf
        let a = top_hashes("common/packs/base/data/weaponarchetypes.meta");
        assert!(a.contains(&0xB989_E952)); // update_1.rpf
        assert!(a.contains(&0xB202_22C2)); // common_0.rpf
        let c = "x64/data/itemdatabase/catalog_sp.ymt";
        assert!(own_archive_hashes(c).contains(&0x67AD_7529)); // update_4.rpf
        assert!(own_archive_hashes(c).contains(&0x24FC_2E88)); // data_0.rpf
        assert!(inner_hashes(c).contains(&0xCF8D_A776));
    }
}

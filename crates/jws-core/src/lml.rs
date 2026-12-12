//! Lenny's Mod Loader: which mod's file is active for a game path.
//!
//! `lml/mods.xml` lists the mods and their load order; the last enabled mod that replaces a game path
//! wins (that is how our add-on, installed last, overrides the files it merged). Each mod's
//! `install.xml` says what it replaces. Both are read leniently, like LML does, because mod authors
//! write them by hand.

use crate::recipe::{game_path, SharedSources};
use crate::text::read_text;
use crate::vanilla::Copies;
use anyhow::{anyhow, Result};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone)]
pub struct ModEntry {
    /// folder under `lml/` (may contain `/`)
    pub folder: String,
    pub name: String,
    pub enabled: bool,
    pub disabled_groups: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Install {
    /// (game path, file path relative to the mod folder)
    pub replacements: Vec<(String, String)>,
    /// (type attribute, file path)
    pub data_files: Vec<(String, String)>,
    pub streaming: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Provider {
    pub mod_folder: String,
    pub file: PathBuf,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}
re!(COMMENT_RE, r"(?s)<!--.*?-->");
re!(MOD_RE, r#"(?s)<Mod\s+folder="([^"]*)"\s*>(.*?)</Mod>"#);
re!(LOAD_ORDER_RE, r"(?s)<LoadOrder>(.*?)</LoadOrder>");
re!(LO_MOD_RE, r"<Mod>([^<]*)</Mod>");
re!(DISABLED_RE, r"(?s)<DisabledGroups>(.*?)</DisabledGroups>");
re!(INNER_TEXT_RE, r"<[^>/!?][^>]*>([^<]+)</");
re!(GROUPS_RE, r"(?s)<ResourceGroups\b.*?</ResourceGroups>");
re!(RESOURCE_RE, r"(?s)<Resource\b([^>]*)>(.*?)</Resource>");
re!(ATTR_RE, r#"([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"([^"]*)""#);
re!(FR_RE, r"(?s)<FileReplacement\b[^>]*>(.*?)</FileReplacement>");
re!(GAME_PATH_RE, r"(?s)<GamePath>(.*?)</GamePath>");
re!(FILE_PATH_RE, r"(?s)<FilePath>(.*?)</FilePath>");
re!(DATA_FILE_RE, r"(?s)<DataFile\b([^>]*)>(.*?)</DataFile>");
re!(STREAM_RE, r"(?s)<StreamingFiles\b[^>]*>(.*?)</StreamingFiles>");
re!(WEAPON_INFO_PATH_RE, r"/data/ai/weapon[^/]*\.ymt$");
re!(COMPONENTS_PATH_RE, r"/data/ai/[^/]*weaponcomponents\.meta$");

fn unescape(s: &str) -> String {
    s.trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn tag_text(body: &str, tag: &str) -> Option<String> {
    let re = Regex::new(&format!(r"(?s)<{tag}>(.*?)</{tag}>")).unwrap();
    re.captures(body).map(|c| unescape(&c[1]))
}

/// Normalised game path: lowercase, forward slashes.
pub fn norm_game_path(p: &str) -> String {
    p.trim().replace('\\', "/").to_lowercase()
}

/// The mods in load order (later entries win).
pub fn read_mods(lml: &Path) -> Result<Vec<ModEntry>> {
    let t = read_text(&lml.join("mods.xml"))?;
    let t = COMMENT_RE.replace_all(&t, "");
    let mut mods: Vec<ModEntry> = MOD_RE
        .captures_iter(&t)
        .map(|c| {
            let body = &c[2];
            ModEntry {
                folder: unescape(&c[1]),
                name: tag_text(body, "Name").unwrap_or_default(),
                enabled: tag_text(body, "Enabled").is_none_or(|v| v.eq_ignore_ascii_case("true")),
                disabled_groups: DISABLED_RE
                    .captures(body)
                    .map(|d| INNER_TEXT_RE.captures_iter(&d[1]).map(|g| unescape(&g[1])).collect())
                    .unwrap_or_default(),
            }
        })
        .collect();
    if let Some(lo) = LOAD_ORDER_RE.captures(&t) {
        let order: Vec<String> = LO_MOD_RE.captures_iter(&lo[1]).map(|c| unescape(&c[1])).collect();
        // stable: mods missing from <LoadOrder> keep their <Mods> order, after the listed ones
        mods.sort_by_key(|m| order.iter().position(|o| *o == m.folder).unwrap_or(usize::MAX));
    }
    Ok(mods)
}

/// What a mod's install.xml loads, skipping resource groups the player switched off.
pub fn read_install(mod_dir: &Path, disabled_groups: &[String]) -> Result<Install> {
    let path = resolve_ci(mod_dir, "install.xml").ok_or_else(|| anyhow!("no install.xml in {}", mod_dir.display()))?;
    let t = read_text(&path)?;
    let t = COMMENT_RE.replace_all(&t, "");
    let t = GROUPS_RE.replace_all(&t, "");
    let mut out = Install::default();
    for r in RESOURCE_RE.captures_iter(&t) {
        let off = ATTR_RE.captures_iter(&r[1]).any(|a| {
            (&a[1] == "name" || &a[1] == "scriptName") && disabled_groups.contains(&unescape(&a[2]))
        });
        if off {
            continue;
        }
        let body = &r[2];
        for f in FR_RE.captures_iter(body) {
            if let (Some(g), Some(p)) = (GAME_PATH_RE.captures(&f[1]), FILE_PATH_RE.captures(&f[1])) {
                out.replacements.push((unescape(&g[1]), unescape(&p[1]).replace('\\', "/")));
            }
        }
        for d in DATA_FILE_RE.captures_iter(body) {
            let ty = ATTR_RE
                .captures_iter(&d[1])
                .find(|a| a[1].eq_ignore_ascii_case("type"))
                .map(|a| unescape(&a[2]))
                .unwrap_or_default();
            out.data_files.push((ty, unescape(&d[2]).replace('\\', "/")));
        }
        for s in STREAM_RE.captures_iter(body) {
            out.streaming.push(unescape(&s[1]).replace('\\', "/"));
        }
    }
    Ok(out)
}

/// Game path (normalised) -> the file that wins: the last enabled mod in load order that replaces it.
/// `exclude` lists mod folders to ignore (our own add-on folder, so we never merge into our output).
pub fn active_replacements(lml: &Path, exclude: &[&str]) -> Result<(BTreeMap<String, Provider>, Vec<String>)> {
    let mut active = BTreeMap::new();
    let mut warnings = vec![];
    for m in read_mods(lml)? {
        if !m.enabled || exclude.iter().any(|e| e.eq_ignore_ascii_case(&m.folder)) {
            continue;
        }
        let Some(dir) = resolve_ci(lml, &m.folder).filter(|d| d.is_dir()) else {
            warnings.push(format!("{}: folder not found, skipped", m.folder));
            continue;
        };
        if !resolve_ci(&dir, "install.xml").is_some_and(|p| p.is_file()) {
            warnings.push(format!("{}: no install.xml, skipped", m.folder));
            continue;
        }
        let inst = match read_install(&dir, &m.disabled_groups) {
            Ok(i) => i,
            Err(e) => {
                warnings.push(format!("{}: {e:#}", m.folder));
                continue;
            }
        };
        for (gp, fp) in inst.replacements {
            let Some(file) = resolve_ci(&dir, &fp).filter(|f| f.is_file()) else {
                warnings.push(format!("{}: {fp} is missing", m.folder));
                continue;
            };
            active.insert(norm_game_path(&gp), Provider { mod_folder: m.folder.clone(), file });
        }
    }
    Ok((active, warnings))
}

/// `base/rel`, matching each part of `rel` without regard to case when the exact name doesn't exist.
/// The game runs under Wine on Linux, where LML finds `x64/Mp009/content.xml` in a folder named
/// `mp009`, so we must too. `None` if a part is missing or `rel` tries to leave `base`.
pub fn resolve_ci(base: &Path, rel: &str) -> Option<PathBuf> {
    let exact = base.join(rel);
    if exact.exists() {
        return Some(exact);
    }
    let mut cur = base.to_path_buf();
    for part in rel.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            return None;
        }
        let next = cur.join(part);
        if next.exists() {
            cur = next;
            continue;
        }
        let want = part.to_lowercase();
        cur = std::fs::read_dir(&cur).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == want)?.path();
    }
    Some(cur)
}

/// A copy of a data file (by name) under `lml/` or `lml-disabled/` that mentions `needle`. Used for
/// vanilla entries (texture links, wheel slots) when the game's own copy can't be read.
pub fn find_reference(game: &Path, file_name: &str, needle: &str, exclude: &[&str]) -> Option<PathBuf> {
    let needle = needle.to_lowercase();
    for root in ["lml", "lml-disabled"] {
        let root = game.join(root);
        let walker = walkdir::WalkDir::new(&root).follow_links(true).sort_by_file_name().into_iter().filter_map(|e| e.ok());
        for e in walker {
            if !e.file_type().is_file() || !e.file_name().to_string_lossy().eq_ignore_ascii_case(file_name) {
                continue;
            }
            let rel = e.path().strip_prefix(&root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            if exclude.iter().any(|x| rel.to_lowercase().starts_with(&format!("{}/", x.to_lowercase()))) {
                continue;
            }
            if read_text(e.path()).is_ok_and(|t| t.to_lowercase().contains(&needle)) {
                return Some(e.path().to_path_buf());
            }
        }
    }
    None
}

/// The active shared files for a build: each file from the last enabled mod that replaces it, or the
/// game's own copy (`game_copies`) when no mod does. `bases` are the base guns' weapon names (e.g.
/// `WEAPON_RIFLE_SPRINGFIELD`); a mod's copy of a reference file must list all of them.
pub fn shared_sources(
    game: &Path,
    exclude: &[&str],
    bases: &[&str],
    game_copies: Option<&Copies>,
) -> Result<(SharedSources, Vec<String>)> {
    let lml = game.join("lml");
    let (active, warnings) = active_replacements(&lml, exclude)?;
    let need = |gp: &str| -> Result<PathBuf> {
        if let Some(p) = active.get(gp) {
            return Ok(p.file.clone());
        }
        match game_copies {
            Some(c) => c.get(gp).map(Path::to_path_buf).ok_or_else(|| anyhow!("the game's {gp} couldn't be read from its archives")),
            None => Err(anyhow!("no enabled mod provides {gp}, and the app can't read the game's own copy yet")),
        }
    };
    let weapons = need(game_path::WEAPONS)?;
    let mut others: Vec<PathBuf> = active
        .iter()
        .filter(|(gp, _)| gp.as_str() != game_path::WEAPONS && WEAPON_INFO_PATH_RE.is_match(gp))
        .map(|(_, p)| p.file.clone())
        .collect();
    others.sort();
    let mut order_sources = vec![weapons.clone()];
    order_sources.extend(others);
    if let Some(c) = game_copies {
        order_sources.extend(c.weapon_infos.iter().cloned());
    }

    let weapon_files = other_weapon_files(&active, game_copies);
    // the update packs' part files, the same way
    let mut pack_components: BTreeMap<String, PathBuf> = BTreeMap::new();
    if let Some(c) = game_copies {
        for gp in crate::vanilla::PACK_COMPONENTS {
            if let Some(p) = c.get(gp) {
                pack_components.insert(norm_game_path(gp), p.to_path_buf());
            }
        }
    }
    for (gp, p) in &active {
        if gp.as_str() != game_path::COMPONENTS && COMPONENTS_PATH_RE.is_match(gp) {
            pack_components.insert(gp.clone(), p.file.clone());
        }
    }

    // the game's own chain and wheel-slot files are the best references; without them a mod's copy
    // will do, and without that the recipe generates both
    let find_ref = |name: &str, needle: &dyn Fn(&str) -> String| -> Option<PathBuf> {
        let path = find_reference(game, name, &needle(bases.first()?), exclude)?;
        let text = read_text(&path).ok()?.to_lowercase();
        bases.iter().all(|b| text.contains(&needle(b).to_lowercase())).then_some(path)
    };
    let game_ref = |gp: &str| game_copies.and_then(|c| c.get(gp)).map(Path::to_path_buf);
    let txdchain_ref = game_ref(crate::vanilla::TXDCHAIN).or_else(|| find_ref("weapontxdchain.ymt", &|b: &str| base_token_of(b)));
    let qs_slots_ref = game_ref(crate::vanilla::QS_SLOTS).or_else(|| find_ref("quickselectslots.ymt", &|b: &str| format!("<Id>{b}</Id>")));
    Ok((
        SharedSources {
            weapons,
            weapon_files: weapon_files.into_iter().collect(),
            order_sources,
            archetypes: need(game_path::ARCHETYPES)?,
            components: need(game_path::COMPONENTS)?,
            pack_components: pack_components.into_values().collect(),
            qs_items: need(game_path::QS_ITEMS)?,
            catalog: need(game_path::CATALOG)?,
            txdchain_ref,
            qs_slots_ref,
        },
        warnings,
    ))
}

/// The weapons files other than weapons.ymt by game path, the active copy of each: a mod's, else the
/// game's own (the update guns' files).
fn other_weapon_files(active: &BTreeMap<String, Provider>, game_copies: Option<&Copies>) -> BTreeMap<String, PathBuf> {
    let mut out: BTreeMap<String, PathBuf> = BTreeMap::new();
    if let Some(c) = game_copies {
        for (gp, p) in &c.files {
            if gp.as_str() != game_path::WEAPONS && WEAPON_INFO_PATH_RE.is_match(gp) {
                out.insert(gp.clone(), p.clone());
            }
        }
    }
    for (gp, p) in active {
        if gp.as_str() != game_path::WEAPONS && WEAPON_INFO_PATH_RE.is_match(gp) {
            out.insert(gp.clone(), p.file.clone());
        }
    }
    out
}

/// Every weapons file the game loads, the active copy of each, weapons.ymt first: where to look up a
/// gun's entry (an update gun's is in its pack's own file).
pub fn weapon_files(game: &Path, exclude: &[&str], game_copies: Option<&Copies>) -> Result<Vec<PathBuf>> {
    let (active, _) = active_replacements(&game.join("lml"), exclude)?;
    let mut out = vec![];
    if let Some(p) = active.get(game_path::WEAPONS) {
        out.push(p.file.clone());
    } else if let Some(p) = game_copies.and_then(|c| c.get(game_path::WEAPONS)) {
        out.push(p.to_path_buf());
    }
    out.extend(other_weapon_files(&active, game_copies).into_values());
    Ok(out)
}

/// `WEAPON_RIFLE_SPRINGFIELD` -> `springfield` (the last part of the name).
pub fn base_token_of(weapon: &str) -> String {
    weapon.rsplit('_').next().unwrap_or(weapon).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_whatever_their_case() {
        let root = std::env::temp_dir().join(format!("jws-ci-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Mod/x64/mp009")).unwrap();
        std::fs::write(root.join("Mod/x64/mp009/Content.xml"), "x").unwrap();
        let found = resolve_ci(&root, "mod/X64/Mp009/content.xml").expect("found");
        assert!(found.ends_with("Mod/x64/mp009/Content.xml"), "{}", found.display());
        assert!(resolve_ci(&root, "Mod/x64/mp010/content.xml").is_none());
        assert!(resolve_ci(&root, "Mod/../../etc/passwd").is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

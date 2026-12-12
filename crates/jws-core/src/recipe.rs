//! The add-on weapon recipe ("selective clone"), ported from the POC generator whose output was
//! verified in game (MODLOG.md, "FULL ADD-ON WEAPON WORKS").
//!
//! A replacement mod changes an existing gun (the *base*, e.g. the Springfield). The recipe makes a
//! new gun instead: a copy of the base's weapon entry carrying the mod's stats, the mod's models under
//! new names, and clones of the parts whose models the mod ships. Everything is merged into the files
//! that are active in the player's install, as pure insertions, so no other mod loses anything.

use crate::family::{Family, HEX_RE};
use crate::hash::joaat;
use crate::lines::{first_tag, is_space};
use crate::rdr2::meta;
use crate::xml;
use crate::text::{decode, encode, split_lines};
use anyhow::{anyhow, bail, Context, Result};
use regex::{Captures, NoExpand, Regex};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Game paths of the shared files the recipe merges into.
pub mod game_path {
    pub const WEAPONS: &str = "update:/x64/packs/base/data/ai/weapons.ymt";
    pub const ARCHETYPES: &str = "update:/common/packs/base/data/weaponarchetypes.meta";
    pub const COMPONENTS: &str = "update:/common/packs/base/data/ai/weaponcomponents.meta";
    pub const QS_ITEMS: &str = "update:/x64/packs/base/data/ai/quickselectitems.ymt";
    pub const CATALOG: &str = "platform:/data/itemdatabase/catalog_sp.ymt";
}

/// The files the add-on is merged into (the active copies) plus references for vanilla entries.
#[derive(Debug, Clone)]
pub struct SharedSources {
    /// active weapons.ymt
    pub weapons: PathBuf,
    /// the other weapon info files the game loads, by game path, each the active copy (a mod's or
    /// the game's own). The guns that came with updates (Navy, LeMat, M1899, Evans, Elephant…) are
    /// defined in files of their own rather than in weapons.ymt, and a new gun's entry goes into the
    /// file that defines its base gun, next to the settings the base gun's entry refers to.
    pub weapon_files: Vec<(String, PathBuf)>,
    /// every active weapon info file whose SlotNavigateOrder numbers are taken (weapons.ymt first)
    pub order_sources: Vec<PathBuf>,
    pub archetypes: PathBuf,
    pub components: PathBuf,
    /// the active copies of the update packs' weapon part files, where the parts of the guns that
    /// came with updates are defined
    pub pack_components: Vec<PathBuf>,
    pub qs_items: PathBuf,
    pub catalog: PathBuf,
    /// a copy of the game's weapontxdchain.ymt with the base gun's texture links (generated if none)
    pub txdchain_ref: Option<PathBuf>,
    /// a copy of the game's quickselectslots.ymt with the base gun's wheel slots (generated if none)
    pub qs_slots_ref: Option<PathBuf>,
}

/// One replacement mod to turn into a new gun.
#[derive(Debug, Clone)]
pub struct GunSpec {
    /// the base gun's family token, e.g. `springfield`
    pub base_token: String,
    /// other family names the base gun's models and parts use, when they aren't named after the gun
    /// (`pumpaction` for the Varmint Rifle, whose models are `w_repeater_pumpaction01…`)
    pub extra_tokens: Vec<String>,
    /// e.g. `WEAPON_RIFLE_SPRINGFIELD`
    pub base_weapon: String,
    /// the new gun's family token, e.g. `tommygun`
    pub new_token: String,
    /// name shown in game, e.g. `Tommy Gun`
    pub label: String,
    /// the mod's weapon info file, when it changes the gun's stats (its copy of the base gun's entry
    /// carries them); without one the new gun starts from the base gun's active entry
    pub mod_weapons: Option<PathBuf>,
    /// the mod's .ydr/.ytd/.yft files
    pub models: Vec<PathBuf>,
    /// the mod's copy of the weapon wheel's icon dictionary, holding the gun's own icon
    pub wheel_icons: Option<PathBuf>,
    /// the player's handling changes
    pub tune: Tune,
}

/// The player's changes to how a gun handles (TUNE IT). The default leaves the gun as the mod made it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tune {
    /// how many times as fast it fires (1 = as the mod made it)
    pub fire_rate: f64,
    /// how many times as fast it reloads (1 = as the mod made it)
    pub reload_rate: f64,
    /// another gun whose animations it uses (`WEAPON_REPEATER_CARBINE`); none = the base gun's
    pub animations: Option<String>,
}

impl Default for Tune {
    fn default() -> Self {
        Tune { fire_rate: 1.0, reload_rate: 1.0, animations: None }
    }
}

impl Tune {
    pub const FIRE_RATES: [f64; 5] = [1.0, 1.25, 1.5, 2.0, 3.0];
    pub const RELOAD_RATES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

    pub fn is_tuned(&self) -> bool {
        *self != Tune::default()
    }

    /// The tune with its numbers limited to the choices the app offers.
    pub fn checked(mut self) -> Tune {
        let near = |v: f64, opts: &[f64]| *opts.iter().min_by(|a, b| (*a - v).abs().total_cmp(&(*b - v).abs())).expect("options");
        self.fire_rate = if self.fire_rate.is_finite() { near(self.fire_rate, &Self::FIRE_RATES) } else { 1.0 };
        self.reload_rate = if self.reload_rate.is_finite() { near(self.reload_rate, &Self::RELOAD_RATES) } else { 1.0 };
        self.animations = self.animations.map(|a| a.trim().to_uppercase()).filter(|a| a.starts_with("WEAPON_"));
        self
    }
}

/// How the LML mod folder is labelled and laid out.
#[derive(Debug, Clone)]
pub struct Packaging {
    pub name: String,
    pub author: String,
    pub version: String,
    /// folder for the add-on's own data files
    pub data_dir: String,
    /// path of the names file (.gxt2 text)
    pub strings_file: String,
    /// put the guns in the gunsmiths' stock and catalogues, next to the guns they're based on
    pub sell_at_gunsmiths: bool,
}

pub enum FileData {
    Text(String),
    Copy(PathBuf),
}

impl FileData {
    pub fn bytes(&self) -> Result<Vec<u8>> {
        match self {
            FileData::Text(s) => Ok(encode(s)),
            FileData::Copy(p) => std::fs::read(p).with_context(|| format!("reading {}", p.display())),
        }
    }
}

/// A finished LML mod folder, held in memory: relative path -> contents.
pub struct Build {
    pub files: BTreeMap<String, FileData>,
    pub report: Value,
}

impl Build {
    /// Write the mod folder into `dir`, which must not exist yet.
    pub fn write_new(&self, dir: &Path) -> Result<()> {
        if dir.exists() {
            bail!("{} already exists", dir.display());
        }
        for (rel, data) in &self.files {
            let p = dir.join(rel);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
            }
            match data {
                FileData::Text(s) => std::fs::write(&p, encode(s)),
                FileData::Copy(src) => std::fs::copy(src, &p).map(|_| ()),
            }
            .with_context(|| format!("writing {}", p.display()))?;
        }
        Ok(())
    }
}

static WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Za-z0-9_]+\b").unwrap());
static KEY_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"key="([^"]*)""#).unwrap());
static VALUE_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bvalue\s*=\s*"[^"]*""#).unwrap());
static TXD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<parent>([^<]*)</parent>\s*<child>([^<]*)</child>").unwrap());

/// Which of the base gun's parts get their own copy, and the names that change.
struct Parts {
    /// catalog component names (uppercase, sorted) whose models the mod ships
    cloned: Vec<String>,
    /// old name (uppercase) -> new name
    rmap: HashMap<String, String>,
    /// joaat(old name) -> new name
    hmap: HashMap<u32, String>,
}

struct Gun<'a> {
    spec: &'a GunSpec,
    fam: Family,
    new_weapon: String,
    new_slot: String,
    order: i64,
    parts: Parts,
    block: String,
    /// the weapons file its entry goes into (an index into the homes)
    home: usize,
    /// (original, new) lowercase names of the models (drawables) the add-on ships for it
    drawables: Vec<(String, String)>,
}

/// Marks every addition in the files the add-on merges into, so players who merge by hand can find
/// them ("WEAPON STASH MOD" was asked for on Nexus).
pub const MARK: &str = "WEAPON STASH MOD";
/// The add-on's folder of merge notes: what it added to each shared file, and where.
pub const MERGE_HELP_DIR: &str = "merge-help";

/// A text added to a shared file.
struct Ins {
    at: usize,
    /// the new gun it belongs to (`WEAPON_RIFLE_TOMMYGUN`)
    gun: String,
    /// what it is, for the markers and the merge notes
    what: String,
    text: String,
}

impl Ins {
    fn new(at: usize, gun: &str, what: impl Into<String>, text: String) -> Ins {
        Ins { at, gun: gun.to_owned(), what: what.into(), text }
    }
}

/// One addition, as the merge notes describe it.
struct Added {
    place: String,
    gun: String,
    what: String,
    text: String,
}

/// The leading whitespace of a text's first line.
fn lead(s: &str) -> &str {
    &s[..s.len() - s.trim_start_matches([' ', '\t']).len()]
}

/// `t` with the additions in place, each between two marker comments, and a note at the top saying
/// how to find them. The additions are recorded in `notes` for the merge notes.
fn apply(t: &str, ins: Vec<Ins>, notes: &mut Vec<Added>) -> String {
    let nl = xml::newline(t);
    let ins: Vec<Ins> = ins.into_iter().filter(|i| !i.text.trim().is_empty()).collect();
    if ins.is_empty() {
        return t.to_owned();
    }
    let places = xml::places(t, &ins.iter().map(|i| i.at).collect::<Vec<_>>());
    let mut out = vec![];
    for (i, place) in ins.into_iter().zip(places) {
        let ind = lead(&i.text);
        let wrapped = format!(
            "{ind}<!-- {MARK}: {} {} -->{nl}{}{ind}<!-- {MARK} end: {} -->{nl}",
            i.gun,
            i.what,
            ensure_nl(i.text.clone(), nl),
            i.gun
        );
        notes.push(Added { place, gun: i.gun, what: i.what, text: i.text });
        out.push((i.at, wrapped));
    }
    // after the XML declaration, before the root element (once: the catalogue gets two rounds)
    let note = format!("<!-- {MARK}: John's Weapon Stash added its guns to this file. Search for \"{MARK}\" to find each addition. -->");
    if !t.contains(&note) {
        let top = if t.trim_start().starts_with("<?") { t.find("?>").map_or(0, |k| t[k..].find('\n').map_or(t.len(), |n| k + n + 1)) } else { 0 };
        out.push((top, format!("{note}{nl}")));
    }
    xml::insert_all(t, out)
}

/// The merge notes for one shared file.
fn merge_notes(game_path: &str, notes: &[Added]) -> String {
    let mut out = format!(
        "John's Weapon Stash: what it added to {game_path}\r\n\r\n\
         The stash merges its guns into the copy of this file your other mods use (or the game's own), so\r\n\
         nothing else is lost. If you'd rather merge by hand (into another mod's copy), paste each block\r\n\
         below where it says. In the installed file every block sits between two comments that start with\r\n\
         \"{MARK}\".\r\n"
    );
    for a in notes {
        out += &format!("\r\n==== {} {}\r\nGoes {}\r\n\r\n", a.gun, a.what, a.place);
        for l in a.text.lines() {
            out += l.trim_end_matches('\r');
            out += "\r\n";
        }
    }
    out
}

/// A weapon info file a new gun's entry can go into.
struct Home {
    game_path: String,
    path: PathBuf,
    text: String,
}

/// Texts of data files: XML as it is, and the binary (PSO or RBF) files some mods ship converted to
/// XML, with names for their hashes taken from the other files. `None` for files that can't be read.
fn read_all(paths: &[&Path]) -> Vec<Result<String>> {
    let raw: Vec<Result<Vec<u8>>> = paths.iter().map(|p| std::fs::read(p).with_context(|| format!("reading {}", p.display()))).collect();
    let mut out: Vec<Result<String>> = raw
        .iter()
        .map(|r| match r {
            Ok(d) if meta::is_pso(d) => Ok(String::new()),
            Ok(d) if meta::is_rbf(d) => meta::rbf_to_xml(d),
            Ok(d) => Ok(decode(d)),
            Err(e) => Err(anyhow!("{e:#}")),
        })
        .collect();
    let mut names: Option<meta::Names> = None;
    for (k, r) in raw.iter().enumerate() {
        let Ok(d) = r else { continue };
        if !meta::is_pso(d) {
            continue;
        }
        let n = names.get_or_insert_with(|| {
            let mut n = meta::Names::new();
            for t in out.iter().flatten() {
                n.add_values(meta::identifiers(t));
            }
            n
        });
        out[k] = meta::pso_to_xml(d, None, n).with_context(|| format!("{} is a binary file the app couldn't read", paths[k].display()));
    }
    out
}

fn read_one(p: &Path) -> Result<String> {
    read_all(&[p]).pop().expect("one")
}

/// Where a weapon info file's merged copy goes in the add-on: `merged/weapons.ymt` for the main one,
/// `merged/<pack>/<name>` for an update pack's own file.
fn merged_name(game_path: &str) -> String {
    let p = crate::lml::norm_game_path(game_path);
    let file = p.rsplit('/').next().unwrap_or(&p).to_owned();
    match p.split("pack_patch/").nth(1).and_then(|r| r.split('/').next()) {
        Some(pack) if !pack.is_empty() => format!("merged/{pack}/{file}"),
        _ => format!("merged/{file}"),
    }
}

/// Build the add-on mod folder for `guns` on top of the active files in `src`.
pub fn build(src: &SharedSources, guns: &[GunSpec], pkg: &Packaging) -> Result<Build> {
    if guns.is_empty() {
        bail!("nothing to build: no guns");
    }
    // text files first in each batch: they name what the binary files in it hash
    let mut shared: Vec<&Path> = vec![&src.archetypes, &src.components, &src.qs_items, &src.catalog, &src.weapons];
    shared.extend(src.txdchain_ref.as_deref());
    shared.extend(src.qs_slots_ref.as_deref());
    let mut texts = read_all(&shared).into_iter();
    let mut next = || texts.next().expect("one text per file");
    let arch = next()?;
    let comp = next()?;
    let qsi = next()?;
    let cat = next()?;
    let weapons = next()?;
    let txd = src.txdchain_ref.as_ref().map(|_| next()).transpose()?;
    let qss = src.qs_slots_ref.as_ref().map(|_| next()).transpose()?;
    let pack_comp: Vec<String> = read_all(&src.pack_components.iter().map(PathBuf::as_path).collect::<Vec<_>>()).into_iter().flatten().collect();
    let order_texts: Vec<String> = read_all(&src.order_sources.iter().map(PathBuf::as_path).collect::<Vec<_>>()).into_iter().flatten().collect();
    let orders = used_slot_orders(&order_texts);
    drop(order_texts);

    // the weapons files a new gun's entry can go into: weapons.ymt, then the update packs' own
    let mut homes = vec![Home { game_path: game_path::WEAPONS.into(), path: src.weapons.clone(), text: weapons }];
    let others: Vec<&(String, PathBuf)> = src
        .weapon_files
        .iter()
        .filter(|(gp, _)| crate::lml::norm_game_path(gp) != crate::lml::norm_game_path(game_path::WEAPONS))
        .collect();
    let other_texts = read_all(&others.iter().map(|(_, p)| p.as_path()).collect::<Vec<_>>());
    for ((gp, p), t) in others.into_iter().zip(other_texts) {
        if let Ok(text) = t {
            homes.push(Home { game_path: gp.clone(), path: p.clone(), text });
        }
    }

    let mut files: BTreeMap<String, FileData> = BTreeMap::new();
    let mut report = Map::new();
    let mut taken = HashSet::new();
    let mut plan: Vec<Gun> = Vec::new();

    for spec in guns {
        // the catalogue is where the gunsmiths and the game find a gun's parts: no item, no gun
        if !catalog_has(&cat, &spec.base_weapon)? {
            bail!(
                "{} isn't in the single-player catalogue your game uses, so there's no catalogue entry to copy for the new gun. \
                 It's one of the guns from Red Dead Online: install a mod that brings it to single player ({} does), then \
                 install again.",
                spec.base_weapon,
                crate::stash::online_gun_mod(&spec.base_weapon)
            );
        }
        let home = homes
            .iter()
            .position(|h| matches!(find_weapon_info(&h.text, &spec.base_weapon), Ok(Some(_))))
            .ok_or_else(|| anyhow!("none of the weapons files your game loads defines {}", spec.base_weapon))?;
        let mod_weapons = match &spec.mod_weapons {
            Some(p) => Some(read_one(p).with_context(|| format!("reading {}", p.display()))?),
            None => None,
        };
        // 1) the mod's models under the new names
        let mut tokens = vec![spec.base_token.clone()];
        tokens.extend(spec.extra_tokens.iter().cloned());
        let mut fam = Family::new(&tokens, &spec.new_token);
        let mut drawables = vec![];
        for p in &spec.models {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| anyhow!("unusable model file name {}", p.display()))?;
            let lower = name.to_lowercase();
            let Some(stem) = model_stem(&lower) else { continue };
            let new = fam.rename(name);
            let key = format!("stream/{new}");
            if files.insert(key.clone(), FileData::Copy(p.clone())).is_some() {
                bail!("two model files would both become {key}");
            }
            let new_stem = fam.rename(&stem);
            if lower.ends_with(".ytd") {
                fam.textures.insert(new_stem);
            } else {
                fam.provided.insert(new_stem.clone());
                drawables.push((stem, new_stem));
            }
        }
        drawables.sort();
        drawables.dedup();
        let model_names: String = drawables.iter().map(|(o, _)| format!("{o}\n")).collect();
        for t in [mod_weapons.as_ref(), Some(&homes[home].text), Some(&arch), Some(&comp), txd.as_ref(), Some(&qsi), qss.as_ref(), Some(&cat), Some(&model_names)]
            .into_iter()
            .flatten()
            .chain(pack_comp.iter())
        {
            fam.learn(t);
        }

        // 2) the new gun's names, slot and weapon entry
        let new_weapon = fam.rename(&spec.base_weapon);
        if new_weapon == spec.base_weapon {
            bail!("{} doesn't contain the base token '{}'", spec.base_weapon, spec.base_token);
        }
        // the mod's stats if it has its own copy of the base gun's entry, else the active entry
        let base_block = match mod_weapons.as_deref().map(|t| cweaponinfo_block(t, &spec.base_weapon)) {
            Some(Ok(b)) => b,
            _ => cweaponinfo_block(&homes[home].text, &spec.base_weapon).with_context(|| format!("in {}", homes[home].path.display()))?,
        };
        let base_slot = base_slot_name(&base_block, &spec.base_weapon, &fam)?;
        let mut new_slot = fam.rename(&base_slot);
        if new_slot == base_slot {
            new_slot = format!("slot_{}", strip_weapon_prefix(&new_weapon.to_lowercase()));
        }
        let order = free_order_after(&orders, &base_slot, &taken)?;
        taken.insert(order);
        let parts = parts_plan(&fam, &cat, &spec.base_weapon, &new_weapon)?;
        let block = weapon_info_block(&base_block, &spec.base_weapon, &new_weapon, &new_slot, &parts)?;
        let tune = spec.tune.clone().checked();
        let anims = match tune.animations.as_deref() {
            Some(w) if !w.eq_ignore_ascii_case(&spec.base_weapon) => {
                let found = homes.iter().find_map(|h| anim_source(&h.text, w).ok());
                Some(found.ok_or_else(|| anyhow!("TUNE IT: the game has no {w} to borrow animations from"))?)
            }
            _ => None,
        };
        let block = tuned(block, &tune, anims.as_ref())?;

        let mut models: Vec<&String> = fam.provided.iter().chain(fam.textures.iter()).collect();
        models.sort();
        models.dedup();
        report.insert(
            new_weapon.clone(),
            json!({ "models": models, "known_family_names": fam.hashes.len(), "slot_order": order,
                    "merged_parts_components": parts.cloned.len(), "tuned": tune.is_tuned(),
                    "weapons_file": homes[home].game_path }),
        );
        plan.push(Gun { spec, fam, new_weapon, new_slot, order, parts, block, home, drawables });
    }

    // 3) shared files, merged as pure insertions
    let mut notes: Vec<(String, Vec<Added>)> = vec![];
    let mut replaced: Vec<(String, String)> = vec![];
    for (k, h) in homes.iter().enumerate() {
        let mine: Vec<&Gun> = plan.iter().filter(|g| g.home == k).collect();
        if mine.is_empty() {
            continue;
        }
        let mut n = vec![];
        let merged = apply(&h.text, weapons_inserts(&h.text, &mine)?, &mut n);
        let name = merged_name(&h.game_path);
        files.insert(name.clone(), FileData::Text(merged));
        replaced.push((h.game_path.clone(), name));
        notes.push((h.game_path.clone(), n));
    }
    let (arch_ins, arch_lines, arch_made) = archetypes_inserts(&arch, &plan)?;
    let mut n = vec![];
    files.insert("merged/weaponarchetypes.meta".into(), FileData::Text(apply(&arch, arch_ins, &mut n)));
    notes.push((game_path::ARCHETYPES.into(), n));
    let mut n = vec![];
    files.insert("merged/weaponcomponents.meta".into(), FileData::Text(apply(&comp, components_inserts(&comp, &pack_comp, &plan)?, &mut n)));
    notes.push((game_path::COMPONENTS.into(), n));
    let (qsi_ins, qsi_from) = qs_items_inserts(&qsi, &plan)?;
    let mut n = vec![];
    files.insert("merged/quickselectitems.ymt".into(), FileData::Text(apply(&qsi, qsi_ins, &mut n)));
    notes.push((game_path::QS_ITEMS.into(), n));
    let (cat_ins, cat_reps) = catalog_inserts(&cat, &plan)?;
    let mut n = vec![];
    let mut cat_m = apply(&cat, cat_ins, &mut n);
    let shop_reps = if pkg.sell_at_gunsmiths {
        let (ins, reps) = shops_inserts(&cat_m, &plan)?;
        let mut n2 = vec![];
        cat_m = apply(&cat_m, ins, &mut n2);
        n.extend(n2);
        reps
    } else {
        vec![json!({ "sold": false }); plan.len()]
    };
    files.insert("catalog/catalog_sp.ymt".into(), FileData::Text(cat_m));
    notes.push((game_path::CATALOG.into(), n));
    for g in &plan {
        if let Some(icons) = &g.spec.wheel_icons {
            files.insert(format!("stream/{}.ytd", wheel_dict(g)), FileData::Copy(icons.clone()));
        }
    }

    // 4) the add-on's own data files
    let d = &pkg.data_dir;
    let (txd_x, txd_links) = txdchain_xml(txd.as_deref(), &plan);
    files.insert(format!("{d}/weapontxdchain.ymt"), FileData::Text(txd_x));
    let (qss_x, wheel_slots) = qs_slots_xml(qss.as_deref(), &plan);
    files.insert(format!("{d}/quickselectslots.ymt"), FileData::Text(qss_x));
    let names: String = plan.iter().map(|g| format!("{} = {}\r\n", g.new_weapon, one_line(&g.spec.label))).collect();
    files.insert(pkg.strings_file.clone(), FileData::Text(names));
    files.insert("install.xml".into(), FileData::Text(install_xml(pkg, &replaced)));
    for (gp, n) in &notes {
        if !n.is_empty() {
            let file = crate::lml::norm_game_path(gp).rsplit('/').next().unwrap_or_default().to_owned();
            files.insert(format!("{MERGE_HELP_DIR}/{file}.txt"), FileData::Text(merge_notes(gp, n)));
        }
    }

    for (k, g) in plan.iter().enumerate() {
        let r = report.get_mut(&g.new_weapon).and_then(Value::as_object_mut).expect("inserted above");
        r.insert("archetype_lines".into(), json!(arch_lines[k]));
        r.insert("archetypes_made".into(), json!(arch_made[k]));
        r.insert("txd_links".into(), json!(txd_links[k]));
        r.insert("wheel_slots".into(), json!(wheel_slots[k]));
        r.insert("wheel_item_from".into(), json!(qsi_from[k]));
        for (key, v) in cat_reps[k].as_object().expect("object") {
            r.insert(format!("catalog_{key}"), v.clone());
        }
        for (key, v) in shop_reps[k].as_object().expect("object") {
            r.insert(format!("shops_{key}"), v.clone());
        }
    }
    Ok(Build { files, report: Value::Object(report) })
}

/// `w_rifle_tommygun01+hi.ytd` -> `w_rifle_tommygun01`; `None` for files that aren't models or
/// textures, or whose names the game wouldn't load (a mod's spare copy like `…barrel02--Snub--.ydr`).
pub fn model_stem(lower: &str) -> Option<String> {
    let base = [".ydr", ".ytd", ".yft"].iter().find_map(|e| lower.strip_suffix(e))?;
    let stem = base.strip_suffix("+hi").unwrap_or(base);
    (!stem.is_empty() && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then(|| stem.to_owned())
}

fn strip_weapon_prefix(s: &str) -> &str {
    s.strip_prefix("weapon_").unwrap_or(s)
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_owned()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Rename only the names in `rmap` (whole words, any case) and the hashes in `hmap`.
fn selective(text: &str, p: &Parts) -> String {
    let t = WORD_RE.replace_all(text, |c: &Captures| {
        p.rmap.get(&c[0].to_uppercase()).cloned().unwrap_or_else(|| c[0].to_owned())
    });
    HEX_RE
        .replace_all(&t, |c: &Captures| {
            let h = u32::from_str_radix(&c[1], 16).expect("8 hex digits");
            p.hmap.get(&h).cloned().unwrap_or_else(|| c[0].to_owned())
        })
        .into_owned()
}

/// Base components get their own copy when the mod ships their catalog model. (Whether a part file
/// defines them doesn't matter: the game-verified build copied the Springfield's ivory grip, which
/// none of the files it read defines, and the game took it.)
fn parts_plan(fam: &Family, cat: &str, base_weapon: &str, new_weapon: &str) -> Result<Parts> {
    let token = fam.upper_pattern();
    let key_re = Regex::new(&format!(r"^COMPONENT_[A-Z0-9_]*{token}[A-Z0-9_]*$")).unwrap();
    let mut cloned = BTreeSet::new();
    for it in catalog_items(cat)? {
        let key = fam.unhash(xml::attr(cat, it, "key").unwrap_or_default()).to_uppercase();
        if !key_re.is_match(&key) {
            continue;
        }
        if let Some(m) = xml::child_text_h(cat, it, "model")? {
            let m = fam.unhash(m);
            if fam.model_ref(&m) != m {
                cloned.insert(key);
            }
        }
    }
    let mut rmap = HashMap::from([(base_weapon.to_owned(), new_weapon.to_owned())]);
    for c in &cloned {
        rmap.insert(c.clone(), fam.rename(c));
    }
    let model_re = Regex::new(&format!(r"W_[A-Z]+_{token}[A-Z0-9_]*")).unwrap();
    // model names the catalogue spells out, and those it only has as hashes (the game's own catalogue
    // names few of the update guns' part models) that the family knows from elsewhere
    let whole = Regex::new(&format!(r"^(?i)W_[A-Z]+_{token}[A-Z0-9_]*$")).unwrap();
    let mut names: BTreeSet<String> = model_re.find_iter(cat).map(|m| m.as_str().to_owned()).collect();
    names.extend(fam.hashes.values().filter(|n| whole.is_match(n)).map(|n| n.to_uppercase()));
    for name in names {
        let r = fam.model_ref(&name);
        if r != name {
            rmap.insert(name, r);
        }
    }
    let hmap = rmap.iter().map(|(k, v)| (joaat(k), v.clone())).collect();
    Ok(Parts { cloned: cloned.into_iter().collect(), rmap, hmap })
}

/// The catalogue's items (`catalog/items/item`).
pub(crate) fn catalog_items(cat: &str) -> Result<Vec<xml::El>> {
    let root = xml::root(cat)?;
    let items = xml::child_h(cat, root, "catalog")?
        .map(|c| xml::child_h(cat, c, "items"))
        .transpose()?
        .flatten()
        .ok_or_else(|| anyhow!("not found: <catalog>/<items> in catalog_sp.ymt"))?;
    xml::children(cat, items)
}

/// Whether the catalogue has an item for `weapon` (its key may be written as a hash).
pub(crate) fn catalog_has(cat: &str, weapon: &str) -> Result<bool> {
    let want = joaat(weapon);
    Ok(catalog_items(cat)?.into_iter().any(|it| xml::attr(cat, it, "key").is_some_and(|k| xml::value_hash(k) == want)))
}

/// The `<Item type="CWeaponInfo">` element that defines `weapon` (its name may be written as a hash).
pub(crate) fn find_weapon_info(text: &str, weapon: &str) -> Result<Option<xml::El>> {
    let want = joaat(weapon);
    let mut from = 0;
    while let Some(k) = text[from..].find("\"CWeaponInfo\"") {
        let p = from + k;
        let s = text[..p].rfind('<').ok_or_else(|| anyhow!("weapons file: stray CWeaponInfo"))?;
        let el = xml::element_at(text, s)?;
        if xml::child_text_h(text, el, "Name")?.is_some_and(|n| xml::value_hash(n) == want) {
            return Ok(Some(el));
        }
        from = el.end.max(p + 1);
    }
    Ok(None)
}

/// The names of the guns a weapons file defines (`WEAPON_REVOLVER_NAVY`), as written.
pub(crate) fn weapon_names(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(k) = text[from..].find("\"CWeaponInfo\"") {
        let p = from + k;
        let Some(s) = text[..p].rfind('<') else { break };
        let Ok(el) = xml::element_at(text, s) else { break };
        if let Ok(Some(n)) = xml::child_text_h(text, el, "Name") {
            out.push(n.to_owned());
        }
        from = el.end.max(p + 1);
    }
    out
}

/// The `<Item type="CWeaponInfo">` block that defines `weapon`, as whole lines.
pub(crate) fn cweaponinfo_block(text: &str, weapon: &str) -> Result<String> {
    let el = find_weapon_info(text, weapon)?.ok_or_else(|| anyhow!("{weapon} is not in this weapons file"))?;
    let (s, e) = xml::line_span(text, el);
    Ok(text[s..e].to_owned())
}

/// The base gun's wheel slot name (`slot_rifle_springfield`), resolved if the file stores a hash.
fn base_slot_name(block: &str, base_weapon: &str, fam: &Family) -> Result<String> {
    let el = xml::root(block)?;
    let guess = format!("slot_{}", strip_weapon_prefix(&base_weapon.to_lowercase()));
    // the game's own files leave it empty for some guns (the LeMat Revolver, the Elephant Rifle):
    // their wheel order then names the slot after the gun (slot_revolver_lemat)
    let Some(raw) = xml::child_text_h(block, el, "Slot")?.filter(|s| !s.is_empty()).map(str::to_owned) else {
        return Ok(guess);
    };
    let Some(hex) = raw.strip_prefix("0x") else { return Ok(raw.to_lowercase()) };
    let h = u32::from_str_radix(hex, 16).with_context(|| format!("slot {raw}"))?;
    if joaat(&guess) == h {
        return Ok(guess);
    }
    fam.hashes
        .get(&h)
        .map(|n| n.to_lowercase())
        .ok_or_else(|| anyhow!("can't name the slot {raw} of {base_weapon}"))
}

/// Set the text of the block's member `member` (by name or hash), if it has one.
fn set_member(block: &str, member: &str, value: &str) -> Result<String> {
    let el = xml::root(block)?;
    Ok(match xml::child_h(block, el, member)? {
        Some(c) => xml::replace_text(block, c, value),
        None => block.to_owned(),
    })
}

/// The new gun's weapon entry: the mod's stats with our name and slot, the base gun's animations,
/// icon and unlock, and the cloned parts in its attach points.
///
/// The unlock stays the base gun's (`UnlockWeaponHash`), the way the game's dual-wield copies of a
/// gun point at the gun: the game never unlocks a weapon it doesn't know, so pointing it at the new
/// gun left it locked in the catalogue (reported on Nexus; MODLOG.md already had UNLOCK_IS_UNLOCKED
/// at 0 for the new gun and 1 for the Springfield).
fn weapon_info_block(base_block: &str, base_weapon: &str, new_weapon: &str, new_slot: &str, parts: &Parts) -> Result<String> {
    let mut b = set_member(base_block, "Name", new_weapon)?;
    b = set_member(&b, "Slot", new_slot)?;
    b = set_member(&b, "AnimationLookupHash", base_weapon)?;
    // icon and model display (emptying it lost both in game test 7b)
    b = set_member(&b, "UNK_MEMBER_0x239BF1C9", base_weapon)?;
    let el = xml::root(&b)?;
    let ap = xml::child_h(&b, el, "AttachPoints")?.ok_or_else(|| anyhow!("{base_weapon} has no <AttachPoints>"))?;
    Ok(format!("{}{}{}", &b[..ap.start], selective(&b[ap.start..ap.end], parts), &b[ap.end..]))
}

/// Another gun's animations for TUNE IT: the gun, and its sectioned reload (which names the parts of
/// its reload animation).
struct AnimSource {
    weapon: String,
    sectioned_reload: Option<String>,
}

fn anim_source(weapons: &str, weapon: &str) -> Result<AnimSource> {
    let el = find_weapon_info(weapons, weapon)?.ok_or_else(|| anyhow!("TUNE IT: the game has no {weapon} to borrow animations from"))?;
    let sectioned_reload = match xml::child_h(weapons, el, "WeaponReload")? {
        Some(r) => xml::child_text_h(weapons, r, "SectionedReloadInfo")?.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
        None => None,
    };
    Ok(AnimSource { weapon: weapon.to_owned(), sectioned_reload })
}

/// A `<X value="…"/>` member below the root, found by its path, with a new number.
fn scale_value(block: &str, path: &[&str], f: impl Fn(f64) -> f64) -> Result<String> {
    let mut el = xml::root(block)?;
    for name in path {
        match xml::child_h(block, el, name)? {
            Some(c) => el = c,
            None => return Ok(block.to_owned()),
        }
    }
    let Some(old) = xml::attr(block, el, "value").and_then(|v| v.trim().parse::<f64>().ok()) else { return Ok(block.to_owned()) };
    let tag = &block[el.start..el.open_end];
    let Some(m) = VALUE_ATTR_RE.find(tag) else { return Ok(block.to_owned()) };
    let (a, z) = (el.start + m.start(), el.start + m.end());
    Ok(format!("{}value=\"{:.8}\"{}", &block[..a], f(old), &block[z..]))
}

/// TUNE IT on top of the new gun's weapon entry.
fn tuned(block: String, tune: &Tune, anims: Option<&AnimSource>) -> Result<String> {
    let mut b = block;
    if tune.fire_rate != 1.0 {
        let r = tune.fire_rate;
        for m in ["TimeBetweenShotsMin", "TimeBetweenShotsMax"] {
            b = scale_value(&b, &["WeaponTimeBetweenShots", m], |v| if v > 0.0 { v / r } else { v })?;
        }
    }
    if tune.reload_rate != 1.0 {
        let r = tune.reload_rate;
        b = scale_value(&b, &["WeaponReload", "AnimReloadRate"], |v| if v > 0.0 { v * r } else { r })?;
    }
    if let Some(a) = anims {
        b = set_member(&b, "AnimationLookupHash", &a.weapon)?;
        if let Some(sr) = &a.sectioned_reload {
            let root = xml::root(&b)?;
            if let Some(r) = xml::child_h(&b, root, "WeaponReload")?
                && let Some(c) = xml::child_h(&b, r, "SectionedReloadInfo")?
            {
                b = xml::replace_text(&b, c, sr);
            }
        }
    }
    Ok(b)
}

/// OrderNumber -> slot entries over all active weapon info files, in first-seen order. Files that
/// can't be read as XML or have no order list are skipped.
fn used_slot_orders(texts: &[String]) -> Vec<(i64, Vec<String>)> {
    let mut used: Vec<(i64, Vec<String>)> = vec![];
    let mut index: HashMap<i64, usize> = HashMap::new();
    for t in texts {
        let Ok(root) = xml::root(t) else { continue };
        let Ok(Some(order)) = xml::child_h(t, root, "SlotNavigateOrder") else { continue };
        let Ok(Some(slots)) = xml::child_h(t, order, "WeaponSlots") else { continue };
        for it in xml::children(t, slots).unwrap_or_default() {
            let n = xml::child_h(t, it, "OrderNumber").ok().flatten().and_then(|o| xml::attr(t, o, "value")?.trim().parse::<i64>().ok());
            let entry = xml::child_text_h(t, it, "Entry").ok().flatten();
            let (Some(n), Some(entry)) = (n, entry) else { continue };
            let k = *index.entry(n).or_insert_with(|| {
                used.push((n, vec![]));
                used.len() - 1
            });
            used[k].1.push(entry.to_owned());
        }
    }
    used
}

/// Wheel order numbers of the game's weapon info files that sit in archives the app can't open (the
/// mp009 knives and lantern). Never handed out.
const UNREADABLE_ORDERS: &[i64] = &[819, 820, 881];

/// First free order number after the base gun's, so the new gun sits next to it on the wheel.
/// (Sharing a number with another slot corrupted memory in game test 5.)
fn free_order_after(used: &[(i64, Vec<String>)], base_slot: &str, taken: &HashSet<i64>) -> Result<i64> {
    let h = joaat(base_slot);
    let is_base = |e: &String| {
        e.to_lowercase() == base_slot
            || e.strip_prefix("0x").and_then(|x| u32::from_str_radix(x, 16).ok()) == Some(h)
    };
    let base = used
        .iter()
        .find(|(_, es)| es.iter().any(is_base))
        .map(|(n, _)| *n)
        .ok_or_else(|| anyhow!("{base_slot} has no SlotNavigateOrder entry"))?;
    let all: HashSet<i64> = used.iter().map(|(n, _)| *n).collect();
    let mut n = base + 1;
    while all.contains(&n) || taken.contains(&n) || UNREADABLE_ORDERS.contains(&n) {
        n += 1;
    }
    Ok(n)
}

/// A weapons file: each new gun's entry at the end of its base gun's group, its slot in the order list.
fn weapons_inserts(text: &str, guns: &[&Gun]) -> Result<Vec<Ins>> {
    let t = text;
    let nl = xml::newline(t);
    let root = xml::root(t)?;
    let infos = xml::child_h(t, root, "Infos")?.ok_or_else(|| anyhow!("not found: <Infos> in the weapons file"))?;
    let groups = xml::children(t, infos)?;
    let slots = xml::child_h(t, root, "SlotNavigateOrder")?
        .map(|o| xml::child_h(t, o, "WeaponSlots"))
        .transpose()?
        .flatten()
        .ok_or_else(|| anyhow!("not found: <SlotNavigateOrder>/<WeaponSlots> in the weapons file"))?;
    let slot_ind = xml::child_indent(t, slots)?;
    let step = slot_ind.strip_prefix(xml::indent_at(t, slots.start)).filter(|s| !s.is_empty()).unwrap_or("  ").to_owned();
    let mut ins = vec![];
    for g in guns {
        let base = find_weapon_info(t, &g.spec.base_weapon)?
            .ok_or_else(|| anyhow!("{} is not in the active weapons file", g.spec.base_weapon))?;
        let group = groups
            .iter()
            .find(|gr| gr.start <= base.start && base.end <= gr.end)
            .ok_or_else(|| anyhow!("weapons file: {} is outside the weapon groups", g.spec.base_weapon))?;
        let list = xml::child_h(t, *group, "Infos")?
            .filter(|l| l.start <= base.start && base.end <= l.end)
            .ok_or_else(|| anyhow!("weapons file: group of {} has no <Infos>", g.spec.base_weapon))?;
        let ind = xml::indent_at(t, base.start).to_owned();
        ins.push(Ins::new(xml::before_close(t, list), &g.new_weapon, "weapon entry", xml::reindent(&g.block, &ind, nl)));
        let slot = format!(
            "{slot_ind}<Item>{nl}{slot_ind}{step}<OrderNumber value=\"{}\" />{nl}{slot_ind}{step}<Entry>{}</Entry>{nl}{slot_ind}</Item>{nl}",
            g.order, g.new_slot
        );
        ins.push(Ins::new(xml::before_close(t, slots), &g.new_weapon, "weapon wheel order", slot));
    }
    Ok(ins)
}

/// The whole lines of an element.
fn el_lines(t: &str, el: xml::El) -> Vec<&str> {
    let (s, e) = xml::line_span(t, el);
    split_lines(&t[s..e])
}

/// Whole lines with the file's newline at the end (a last line may lack one).
fn ensure_nl(mut s: String, nl: &str) -> String {
    if !s.is_empty() && !s.ends_with('\n') {
        s.push_str(nl);
    }
    s
}

static MODEL_PARTS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^w_([a-z0-9]+)_([a-z0-9]+?)([0-9]*)(?:_([a-z0-9_]+))?$").unwrap());

/// `w_revolver_navy01_barrel01` -> (`revolver`, `w_revolver_navy01`, true): the gun class, the
/// main model and whether it's a part.
fn model_kind(lower: &str) -> Option<(String, String, bool)> {
    let c = MODEL_PARTS_RE.captures(lower)?;
    let main = format!("w_{}_{}{}", &c[1], &c[2], &c[3]);
    Some((c[1].to_owned(), main, c.get(4).is_some()))
}

/// An archetype to copy for a model of class `class` (a main model or a part) when the base gun's own
/// can't be read: the same kind of model of another gun of the class, or any gun's.
fn archetype_template(t: &str, kids: &[xml::El], class: &str, part: bool) -> Result<Option<xml::El>> {
    let mut any = None;
    for &k in kids {
        let Some(name) = xml::child_text_h(t, k, "modelName")? else { continue };
        let Some((c, _, p)) = model_kind(&name.to_lowercase()) else { continue };
        if p != part {
            continue;
        }
        if c == class {
            return Ok(Some(k));
        }
        any.get_or_insert(k);
    }
    Ok(any)
}

/// weaponarchetypes.meta: archetypes for the models the add-on ships, copied from the base gun's.
/// The guns that came with updates keep their archetypes in archives the app can't open: their
/// models get archetypes made from those of a gun of the same class. Returns the lines added and
/// the archetypes made, per gun.
fn archetypes_inserts(text: &str, guns: &[Gun]) -> Result<(Vec<Ins>, Vec<usize>, Vec<usize>)> {
    let t = text;
    let nl = xml::newline(t);
    let list = xml::path_h(t, &[xml::name(t, xml::root(t)?), "InitDatas"])?;
    let at = xml::before_close(t, list);
    let kids = xml::children(t, list)?;
    let (mut ins, mut counts, mut made) = (vec![], vec![], vec![]);
    for g in guns {
        let (mut block, mut n, mut m) = (String::new(), 0, 0);
        let mut covered = HashSet::new();
        for &k in &kids {
            let Some(name) = xml::child_text_h(t, k, "modelName")? else { continue };
            if !g.fam.mentions(name) {
                continue;
            }
            let new = g.fam.rename(name).to_lowercase();
            if g.fam.provided.contains(&new) {
                covered.insert(new);
                let lines = g.fam.clone_lines(&el_lines(t, k));
                n += lines.len();
                block = ensure_nl(block + &lines.concat(), nl);
            }
        }
        for (orig, new) in &g.drawables {
            if covered.contains(new) {
                continue;
            }
            let Some((class, main, part)) = model_kind(orig) else { continue };
            let Some(tpl) = archetype_template(t, &kids, &class, part)? else { continue };
            let txd = g.fam.txd_ref(&main.to_uppercase());
            let lines: Vec<String> = el_lines(t, tpl)
                .iter()
                .map(|l| match first_tag(l) {
                    Some(tag) if tag.eq_ignore_ascii_case("modelName") => replace_line_text(l, &new.to_uppercase()),
                    Some(tag) if tag.eq_ignore_ascii_case("txdName") => replace_line_text(l, &txd),
                    _ => (*l).to_owned(),
                })
                .collect();
            n += lines.len();
            m += 1;
            covered.insert(new.clone());
            block = ensure_nl(block + &lines.concat(), nl);
        }
        ins.push(Ins::new(at, &g.new_weapon, "model archetypes", block));
        counts.push(n);
        made.push(m);
    }
    Ok((ins, counts, made))
}

/// weaponcomponents.meta: copies of the parts whose models the add-on ships. The parts of the guns
/// that came with updates are defined in the packs' own part files (`pack`); their copies go into
/// the main file all the same.
fn components_inserts(text: &str, pack: &[String], guns: &[Gun]) -> Result<Vec<Ins>> {
    let t = text;
    let nl = xml::newline(t);
    let list = xml::path_h(t, &[xml::name(t, xml::root(t)?), "Infos"]).context("in weaponcomponents.meta")?;
    let at = xml::before_close(t, list);
    let ind = xml::child_indent(t, list)?;
    let mut sources: Vec<(&str, Vec<xml::El>)> = vec![(t, xml::children(t, list)?)];
    for p in pack {
        let Ok(root) = xml::root(p) else { continue };
        let Ok(Some(infos)) = xml::child_h(p, root, "Infos") else { continue };
        sources.push((p.as_str(), xml::children(p, infos).unwrap_or_default()));
    }
    let mut ins = vec![];
    for g in guns {
        let mut block = String::new();
        let mut done = HashSet::new();
        for (n, (src, kids)) in sources.iter().enumerate() {
            for &k in kids {
                let Some(name) = xml::child_text_h(src, k, "Name")? else { continue };
                let name = g.fam.unhash(name).to_uppercase();
                // a part the main file defines isn't copied again from a pack's file
                let fresh = done.insert(name.clone()) || n == 0;
                if g.parts.cloned.binary_search(&name).is_ok() && fresh {
                    let lines: String = el_lines(src, k).iter().map(|l| selective(l, &g.parts)).collect();
                    // the main file's lines as they are; a pack file's at the main file's depth
                    let lines = if n == 0 { lines } else { xml::reindent(&lines, &ind, nl) };
                    block = ensure_nl(block + &lines, nl);
                }
            }
        }
        ins.push(Ins::new(at, &g.new_weapon, "parts", block));
    }
    Ok(ins)
}

/// Guns whose wheel entry a new gun can copy when its base gun has none (the guns from Red Dead
/// Online that a catalogue mod brings to single player without a wheel entry).
const WHEEL_TEMPLATES: &[&str] = &["WEAPON_REVOLVER_CATTLEMAN", "WEAPON_PISTOL_VOLCANIC", "WEAPON_RIFLE_SPRINGFIELD", "WEAPON_REPEATER_CARBINE"];

/// quickselectitems.ymt: the new gun's wheel entry, right after its base gun's (or a copy of a gun of
/// the same kind's, when its base gun has none). Returns the gun each entry was copied from.
fn qs_items_inserts(text: &str, guns: &[Gun]) -> Result<(Vec<Ins>, Vec<String>)> {
    let t = text;
    let nl = xml::newline(t);
    let entry = |weapon: &str| -> Result<Option<xml::El>> {
        Ok(xml::with_attr(t, "key", joaat(weapon))?.into_iter().find(|e| xml::name(t, *e).eq_ignore_ascii_case("item")))
    };
    let (mut ins, mut from) = (vec![], vec![]);
    for g in guns {
        let (base, src) = match entry(&g.spec.base_weapon)? {
            Some(e) => (e, g.spec.base_weapon.clone()),
            None => {
                let hand = is_handgun(&g.spec.base_weapon);
                let mut found = None;
                for w in WHEEL_TEMPLATES.iter().filter(|w| is_handgun(w) == hand) {
                    if let Some(e) = entry(w)? {
                        found = Some((e, (*w).to_owned()));
                        break;
                    }
                }
                found.ok_or_else(|| anyhow!("{} has no entry in quickselectitems.ymt", g.spec.base_weapon))?
            }
        };
        let mut lines: Vec<String> = el_lines(t, base).iter().map(|l| selective(l, &g.parts)).collect();
        if src != g.spec.base_weapon
            && let Some(first) = lines.first_mut()
        {
            *first = KEY_ATTR_RE.replacen(first, 1, NoExpand(&format!(r#"key="{}""#, g.new_weapon))).into_owned();
        }
        ins.push(Ins::new(xml::line_span(t, base).1, &g.new_weapon, "weapon wheel entry", ensure_nl(lines.concat(), nl)));
        from.push(src);
    }
    Ok((ins, from))
}

/// Whether a line starts with `<tag>` (`close`: `</tag>`), in any case: files exported by other
/// tools write the same elements in their own case.
fn starts_tag(line: &str, tag: &str, close: bool) -> bool {
    let t = line.trim_start_matches(is_space);
    let open = if close { "</" } else { "<" };
    t.len() > open.len() + tag.len()
        && t.starts_with(open)
        && t[open.len()..open.len() + tag.len()].eq_ignore_ascii_case(tag)
        && t[open.len() + tag.len()..].starts_with('>')
}

/// Catalog lines that stay the base gun's: shared categories, slots, tags and shop text.
fn sel_block(lines: &[&str], p: &Parts, weapon_item: bool) -> Vec<String> {
    let (mut in_ui, mut in_tags) = (false, false);
    lines
        .iter()
        .map(|l| {
            if starts_tag(l, "ui", false) {
                in_ui = true;
            }
            if starts_tag(l, "ui", true) {
                in_ui = false;
            }
            if starts_tag(l, "tags", false) {
                in_tags = true;
            }
            if starts_tag(l, "tags", true) {
                in_tags = false;
            }
            let tag = first_tag(l).unwrap_or("");
            let keep = matches!(tag, "category" | "slotid" | "flags")
                || in_tags
                || (in_ui && !(weapon_item && tag == "key"));
            if keep { (*l).to_owned() } else { selective(l, p) }
        })
        .collect()
}

/// The catalogue member that names an item's default-parts set.
const DEFAULTS_MEMBER: &str = "UNK_MEMBER_0x093520C7";
/// The catalogue map of default-parts sets.
const SETS_MEMBER: &str = "UNK_MEMBER_0xA14EADD4";

/// catalog_sp.ymt: the new gun's item, its parts' items and its default-parts set. New categories or
/// slot ids made GIVE fail in game, so the copies keep the base gun's.
fn catalog_inserts(text: &str, guns: &[Gun]) -> Result<(Vec<Ins>, Vec<Value>)> {
    let t = text;
    let nl = xml::newline(t);
    let root = xml::root(t)?;
    let sets = xml::child_h(t, root, SETS_MEMBER)?.ok_or_else(|| anyhow!("not found: the default parts sets in catalog_sp.ymt"))?;
    let items_el = xml::child_h(t, root, "catalog")?
        .map(|c| xml::child_h(t, c, "items"))
        .transpose()?
        .flatten()
        .ok_or_else(|| anyhow!("not found: <catalog>/<items> in catalog_sp.ymt"))?;
    let set_kids = xml::children(t, sets)?;
    let item_kids = xml::children(t, items_el)?;
    let defaults_h = xml::member_hash(DEFAULTS_MEMBER);
    let (mut ins, mut reps) = (vec![], vec![]);
    let (set_at, items_at) = (xml::before_close(t, sets), xml::before_close(t, items_el));
    for g in guns {
        let p = &g.parts;
        let base_h = joaat(&g.spec.base_weapon);
        let defaults_name = format!("{}_DEFAULT_PARTS", g.new_weapon);
        let (mut base_set, mut n_items) = (None, 0);
        let (mut ins_set, mut ins_items) = (String::new(), String::new());
        for &it in &item_kids {
            let Some(raw_key) = xml::attr(t, it, "key") else { continue };
            let key = g.fam.unhash(raw_key);
            if !g.fam.mentions(&key) && xml::value_hash(raw_key) != base_h {
                continue;
            }
            let lines = el_lines(t, it);
            let blk: Vec<String> = if xml::value_hash(raw_key) == base_h {
                base_set = xml::children(t, it)?
                    .into_iter()
                    .find(|c| xml::member_hash(xml::name(t, *c)) == defaults_h)
                    .map(|c| xml::inner(t, c).trim().to_owned());
                let mut blk: Vec<String> = sel_block(&lines, p, true)
                    .into_iter()
                    .map(|l| {
                        let is_defaults = first_tag(&l).is_some_and(|n| xml::member_hash(n) == defaults_h);
                        if is_defaults { replace_line_text(&l, &defaults_name) } else { l }
                    })
                    .collect();
                own_pictures(&mut blk, g);
                blk
            } else if p.cloned.binary_search(&key.to_uppercase()).is_ok() {
                sel_block(&lines, p, false)
            } else {
                continue;
            };
            ins_items = ensure_nl(ins_items + &blk.concat(), nl);
            n_items += 1;
        }
        let base_set = base_set.ok_or_else(|| anyhow!("{} has no default parts set in the catalog", g.spec.base_weapon))?;
        let set_h = xml::value_hash(&base_set);
        let found: Vec<&xml::El> = set_kids.iter().filter(|e| xml::attr(t, **e, "key").is_some_and(|k| xml::value_hash(k) == set_h)).collect();
        let &[&set] = found.as_slice() else {
            bail!("expected one default parts set {base_set} in the catalog, found {}", found.len());
        };
        let mut blk: Vec<String> = el_lines(t, set)
            .iter()
            .map(|l| if first_tag(l) == Some("slotid") { (*l).to_owned() } else { selective(l, p) })
            .collect();
        if let Some(first) = blk.first_mut() {
            *first = KEY_ATTR_RE.replacen(first, 1, NoExpand(&format!(r#"key="{defaults_name}""#))).into_owned();
        }
        if let Some(k) = blk.iter_mut().skip(1).find(|l| first_tag(l) == Some("key")) {
            *k = replace_line_text(k, &defaults_name);
        }
        ins_set = ensure_nl(ins_set + &blk.concat(), nl);
        ins.push(Ins::new(set_at, &g.new_weapon, "default parts", ins_set));
        ins.push(Ins::new(items_at, &g.new_weapon, "catalogue items", ins_items));
        reps.push(json!({ "cloned_components": p.cloned, "items": n_items, "default_sets": 1, "categories": 0 }));
    }
    Ok((ins, reps))
}

/// The name of the add-on's dictionary with a gun's own wheel icon (the mod's copy of the game's
/// `multiwheel_weapons`, under a name of its own so the game's icons stay as they are).
fn wheel_dict(g: &Gun) -> String {
    format!("jws_wheel_{}", g.spec.new_token.to_lowercase())
}

/// The text of a one-element line (`<tag>text</tag>`).
fn line_text(line: &str) -> Option<&str> {
    let body = line.trim();
    let open_end = body.find('>')? + 1;
    let close = body.rfind("</")?;
    (close >= open_end).then(|| body[open_end..close].trim())
}

/// The new gun's own pictures in its catalogue item: its wheel icon from the add-on's own icon
/// dictionary, and the pictures the mod ships as dictionaries named after the gun (the gunsmith
/// catalogue's `ui_weapon_…` page), which the add-on streams under the new gun's name.
fn own_pictures(lines: &mut [String], g: &Gun) {
    let wheel = joaat("multiwheel_weapons");
    let (mut in_textures, mut start) = (false, None);
    for i in 0..lines.len() {
        let t = lines[i].trim_start_matches(is_space).to_owned();
        if starts_tag(&t, "textures", false) {
            in_textures = true;
            continue;
        }
        if starts_tag(&t, "textures", true) {
            in_textures = false;
        }
        if !in_textures {
            continue;
        }
        // `<item>` here, `<Item>` in files other tools exported; an item that starts with a comment
        // (`<Item><!--…-->`) is one too
        let opens = t.get(..6).is_some_and(|h| h.eq_ignore_ascii_case("<item>"))
            && line_text(t[..t.find("<!--").unwrap_or(t.len())].trim_end()).is_none();
        if opens {
            start = Some(i);
        } else if starts_tag(&t, "item", true) {
            let Some(s0) = start.take() else { continue };
            let find = |name: &str| (s0..i).find(|&k| first_tag(&lines[k]).is_some_and(|n| n.eq_ignore_ascii_case(name)));
            let (id_at, dict_at) = (find("id"), find("dict"));
            let dict = dict_at.and_then(|k| line_text(&lines[k])).map(xml::value_hash);
            if dict == Some(wheel) {
                if let (Some(k), Some(_)) = (dict_at, &g.spec.wheel_icons) {
                    lines[k] = replace_line_text(&lines[k], &wheel_dict(g));
                }
            } else if let Some(k) = id_at {
                let Some(id) = line_text(&lines[k]).map(str::to_owned) else { continue };
                let renamed = g.fam.rename(&id);
                if renamed != id && g.fam.provided.contains(&renamed.to_lowercase()) {
                    lines[k] = replace_line_text(&lines[k], &renamed);
                }
            }
        }
    }
}

/// `0x1234ABCD`, as the converted files write hashes.
fn hex(h: u32) -> String {
    format!("0x{h:08X}")
}

/// Catalogue page layouts that hold one item per page (a gunsmith's page for a single gun) rather
/// than a list: every page with such a layout has at most one item.
fn single_item_layouts(t: &str, shops: &[xml::El]) -> Result<HashSet<u32>> {
    let mut most: HashMap<u32, usize> = HashMap::new();
    for &shop in shops {
        let Some(pages) = xml::child_h(t, shop, "pages")? else { continue };
        for page in xml::children(t, pages)? {
            let Some(layout) = xml::child_text_h(t, page, "layout")? else { continue };
            let n = match xml::child_h(t, page, "items")? {
                Some(items) => xml::children(t, items)?.len(),
                None => 0,
            };
            let m = most.entry(xml::value_hash(layout)).or_default();
            *m = (*m).max(n);
        }
    }
    Ok(most.into_iter().filter(|(_, n)| *n <= 1).map(|(l, _)| l).collect())
}

/// The `<pages>` entries under a shop's menus that list page `key`.
fn page_refs(t: &str, el: xml::El, key: u32, out: &mut Vec<xml::El>) -> Result<()> {
    for c in xml::children(t, el)? {
        if xml::name(t, c) == "pages" {
            for it in xml::children(t, c)? {
                if xml::child_text_h(t, it, "key")?.is_some_and(|k| xml::value_hash(k) == key) {
                    out.push(it);
                }
            }
        } else {
            page_refs(t, c, key, out)?;
        }
    }
    Ok(())
}

/// The text of a shop item's child, if it has one.
fn item_key(t: &str, it: xml::El, child: &str) -> Option<u32> {
    xml::child_text_h(t, it, child).ok().flatten().map(str::trim).filter(|k| !k.is_empty()).map(xml::value_hash)
}

/// A stock entry for the new gun: the base gun's with the new names, but what it requires stays the
/// base gun's (the requirement that the gun is unlocked names the gun, and the game never unlocks the
/// new one, so a renamed requirement kept it locked).
fn stock_lines(lines: &[&str], p: &Parts) -> String {
    let mut depth = 0usize;
    lines
        .iter()
        .map(|l| {
            if starts_tag(l, "requirements", false) {
                depth += 1;
            } else if starts_tag(l, "requirements", true) {
                depth = depth.saturating_sub(1);
                return (*l).to_owned();
            }
            if depth > 0 { (*l).to_owned() } else { selective(l, p) }
        })
        .collect()
}

/// catalog_sp.ymt: the gunsmiths sell each new gun wherever they sell the gun it's based on. Its
/// stock entries are copies of the base gun's (and of the parts it has its own copies of); in the
/// catalogue it gets a page of its own after the base gun's page, or a line after it in lists; and
/// its own copy of the base gun's shop, where the catalogue sends you to buy and customise a gun.
fn shops_inserts(text: &str, guns: &[Gun]) -> Result<(Vec<Ins>, Vec<Value>)> {
    let t = text;
    let nl = xml::newline(t);
    let root = xml::root(t)?;
    let shops = match xml::child_h(t, root, "cataloglayout")? {
        Some(l) => xml::children(t, l)?,
        None => vec![],
    };
    let inventories = match xml::child_h(t, root, "shopsinventories")? {
        Some(i) => xml::children(t, i)?,
        None => vec![],
    };
    let singles = single_item_layouts(t, &shops)?;
    let mut ins: Vec<Ins> = vec![];
    let mut reps = vec![];
    for g in guns {
        let p = &g.parts;
        let base_h = joaat(&g.spec.base_weapon);
        let id = g.new_weapon.to_lowercase();
        let (new_shop, new_page) = (joaat(&format!("jws_shop_{id}")), joaat(&format!("jws_page_{id}")));
        let (mut stock, mut pages, mut lines_added) = (0, 0, 0);
        let rename = |l: &str, base_shop: Option<u32>| -> String {
            if first_tag(l) == Some("linkshopid") && base_shop.is_some() && line_text(l).map(xml::value_hash) == base_shop {
                replace_line_text(l, &hex(new_shop))
            } else {
                selective(l, p)
            }
        };

        // the stock: the base gun's entries and those of the parts the new gun has copies of
        let stocked: HashSet<u32> = std::iter::once(base_h).chain(p.cloned.iter().map(|c| joaat(c))).collect();
        for &inv in &inventories {
            let Some(items) = xml::child_h(t, inv, "items")? else { continue };
            for it in xml::children(t, items)? {
                if !item_key(t, it, "item").is_some_and(|k| stocked.contains(&k)) {
                    continue;
                }
                let blk = stock_lines(&el_lines(t, it), p);
                ins.push(Ins::new(xml::line_span(t, it).1, &g.new_weapon, "gunsmith stock", ensure_nl(blk, nl)));
                stock += 1;
            }
        }

        // the base gun's own shop, where the catalogue links to
        let mut base_shop = None;
        'find: for &shop in &shops {
            let Some(pg) = xml::child_h(t, shop, "pages")? else { continue };
            for page in xml::children(t, pg)? {
                let Some(items) = xml::child_h(t, page, "items")? else { continue };
                for it in xml::children(t, items)? {
                    if item_key(t, it, "key") == Some(base_h)
                        && let Some(link) = item_key(t, it, "linkshopid")
                    {
                        base_shop = Some(link);
                        break 'find;
                    }
                }
            }
        }

        // the catalogues
        for &shop in &shops {
            let Some(pg) = xml::child_h(t, shop, "pages")? else { continue };
            for page in xml::children(t, pg)? {
                let Some(items) = xml::child_h(t, page, "items")? else { continue };
                let kids = xml::children(t, items)?;
                let Some(&base_it) = kids.iter().find(|&&it| item_key(t, it, "key") == Some(base_h)) else { continue };
                let single = item_key(t, page, "layout").is_some_and(|l| singles.contains(&l));
                if !single {
                    let blk: String = el_lines(t, base_it).iter().map(|l| rename(l, base_shop)).collect();
                    ins.push(Ins::new(xml::line_span(t, base_it).1, &g.new_weapon, "catalogue list line", ensure_nl(blk, nl)));
                    lines_added += 1;
                    continue;
                }
                let Some(page_key) = item_key(t, page, "key") else { continue };
                let mut first_key = true;
                let blk: String = el_lines(t, page)
                    .iter()
                    .map(|l| {
                        if first_key && first_tag(l) == Some("key") {
                            first_key = false;
                            replace_line_text(l, &hex(new_page))
                        } else {
                            rename(l, base_shop)
                        }
                    })
                    .collect();
                ins.push(Ins::new(xml::line_span(t, page).1, &g.new_weapon, "catalogue page", ensure_nl(blk, nl)));
                let mut refs = vec![];
                if let Some(menus) = xml::child_h(t, shop, "menus")? {
                    page_refs(t, menus, page_key, &mut refs)?;
                }
                for r in refs {
                    let blk: String = el_lines(t, r)
                        .iter()
                        .map(|l| if first_tag(l) == Some("key") { replace_line_text(l, &hex(new_page)) } else { (*l).to_owned() })
                        .collect();
                    ins.push(Ins::new(xml::line_span(t, r).1, &g.new_weapon, "catalogue page link", ensure_nl(blk, nl)));
                }
                pages += 1;
            }
        }

        // the new gun's own shop: a copy of the base gun's, with the new gun's parts
        let mut own_shop = false;
        if let Some(bs) = base_shop
            && let Some(&shop) = shops.iter().find(|&&s| item_key(t, s, "shopid") == Some(bs))
        {
            let mut first_id = true;
            let blk: String = el_lines(t, shop)
                .iter()
                .map(|l| {
                    if first_id && first_tag(l) == Some("shopid") {
                        first_id = false;
                        replace_line_text(l, &hex(new_shop))
                    } else {
                        selective(l, p)
                    }
                })
                .collect();
            ins.push(Ins::new(xml::line_span(t, shop).1, &g.new_weapon, "gunsmith shop", ensure_nl(blk, nl)));
            own_shop = true;
        }
        reps.push(json!({ "sold": true, "stock_entries": stock, "catalogue_pages": pages, "list_lines": lines_added, "own_shop": own_shop }));
    }
    Ok((ins, reps))
}

/// A one-element line (`  <tag>old</tag>` or `  <tag />`) with new text, keeping indent and newline.
fn replace_line_text(line: &str, text: &str) -> String {
    let body = line.trim_end_matches(['\r', '\n']);
    let end = &line[body.len()..];
    let ind = &body[..body.len() - body.trim_start_matches(is_space).len()];
    match first_tag(body) {
        Some(tag) => format!("{ind}<{tag}>{text}</{tag}>{end}"),
        None => line.to_owned(),
    }
}

fn is_handgun(weapon: &str) -> bool {
    let w = weapon.to_uppercase();
    w.contains("_REVOLVER_") || w.contains("_PISTOL_")
}

/// The game's own texture dictionary for a gun family (`WEAPON_RIFLE_SPRINGFIELD` -> `rifle_springfield`).
fn base_family_txd(weapon: &str) -> String {
    let parts: Vec<String> = weapon.to_lowercase().split('_').skip(1).map(str::to_owned).collect();
    let name = parts.join("_");
    match name.as_str() {
        "shotgun_pump" => "shotgun_pumpaction".into(),
        "sniperrifle_rollingblock" => "rifle_rollingblock".into(),
        "sniperrifle_carcano" => "rifle_carcano".into(),
        _ => name,
    }
}

/// Texture links built from the pattern every gun follows, for the dictionaries the mod ships:
/// `weapon_small|weapon_large -> family dictionary -> w_<model> dictionaries`.
fn generated_txd_links(g: &Gun) -> Vec<(String, String)> {
    let mut txds: Vec<String> = g
        .spec
        .models
        .iter()
        .filter_map(|p| p.file_name()?.to_str())
        .map(str::to_lowercase)
        .filter_map(|n| n.strip_suffix(".ytd").map(|s| s.strip_suffix("+hi").unwrap_or(s).to_owned()))
        .collect();
    txds.sort();
    txds.dedup();
    let top = if is_handgun(&g.spec.base_weapon) { "weapon_small" } else { "weapon_large" };
    let mut links = vec![];
    let family = txds.iter().find(|t| !t.starts_with("w_")).map(|t| g.fam.rename(t));
    let model_parent = match family {
        Some(f) => {
            links.push((top.to_owned(), f.clone()));
            f
        }
        None => base_family_txd(&g.spec.base_weapon), // keep using the game's family dictionary
    };
    for t in txds.iter().filter(|t| t.starts_with("w_")) {
        links.push((model_parent.clone(), g.fam.rename(t)));
    }
    links
}

/// The add-on's texture links, so its models find their shared textures. With a copy of the game's
/// chain file the base gun's links are reused for the dictionaries the mod ships (never touching
/// the game's own); without one, or for a gun whose links aren't in it (the guns that came with
/// updates keep theirs in their packs), they're built from the pattern.
fn txdchain_xml(reference: Option<&str>, guns: &[Gun]) -> (String, Vec<usize>) {
    let link = |p: &str, c: &str| format!("  <Item type=\"item\">\n   <parent>{p}</parent>\n   <child>{c}</child>\n  </Item>\n");
    let (mut out, mut counts) = (String::new(), vec![]);
    for g in guns {
        let mut n = 0;
        if let Some(r) = reference {
            for c in TXD_RE.captures_iter(r) {
                if !g.fam.mentions(&c[2]) {
                    continue;
                }
                let child = g.fam.txd_ref(&c[2]);
                if child == c[2] {
                    continue; // the mod doesn't ship this dictionary
                }
                out += &link(&g.fam.txd_ref(&c[1]), &child);
                n += 1;
            }
        }
        if n == 0 {
            for (p, c) in generated_txd_links(g) {
                out += &link(&p, &c);
                n += 1;
            }
        }
        counts.push(n);
    }
    let xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<WeaponTxds>\n <txds>\n{out} </txds>\n</WeaponTxds>\n");
    (xml, counts)
}

/// A gun's wheel slots with the game's usual layout for its class, when there's no copy of the
/// game's slot file or its base gun isn't in it: (slot, item).
fn generated_qs_slots(g: &Gun) -> Vec<(String, String)> {
    const LONG_GUN: &[(&str, i32, i32, i32, i32)] = &[("OFFHAND", -6, -15, 45, 35), ("WEAPONS_LONGARMS_AND_BOWS", -8, -2, 8, 18)];
    const SIDEARM: &[(&str, i32, i32, i32, i32)] =
        &[("WEAPONS_SIDEARMS_LEFT", 19, 15, 43, 15), ("WEAPONS_SIDEARMS_RIGHT", 38, 26, 43, 15)];
    let layout = if is_handgun(&g.spec.base_weapon) { SIDEARM } else { LONG_GUN };
    layout
        .iter()
        .map(|&(key, x, y, r, p)| {
            let item = format!(
                "    <Item>\n     <Id>{}</Id>\n     <Type>QUICK_SELECT_ITEM_TYPE_WEAPON</Type>\n     <PosOffset x=\"{x}\" y=\"{y}\" />\n     <Rotation value=\"{r}\" />\n     <Padding x=\"{p}\" y=\"{p}\" />\n    </Item>\n",
                g.new_weapon
            );
            (key.to_owned(), item)
        })
        .collect()
}

/// The add-on's wheel slots: copies of the base gun's slot entries from a copy of the game's slot
/// file, or the usual layout for a gun whose base gun isn't in it (or with no copy at all).
fn qs_slots_xml(reference: Option<&str>, guns: &[Gun]) -> (String, Vec<usize>) {
    let (mut slots, mut counts) = match reference.map(|r| ref_qs_slots(r, guns)) {
        Some(Ok(found)) => found,
        _ => (vec![], vec![0; guns.len()]),
    };
    for (k, g) in guns.iter().enumerate() {
        if counts[k] > 0 {
            continue;
        }
        for (key, item) in generated_qs_slots(g) {
            match slots.iter_mut().find(|(s, _)| *s == key) {
                Some((_, items)) => items.push_str(&item),
                None => slots.push((key, item)),
            }
            counts[k] += 1;
        }
    }
    let out: String = slots
        .iter()
        .map(|(k, items)| format!("  <Item key=\"{k}\">\n   <SlotItems>\n{items}   </SlotItems>\n  </Item>\n"))
        .collect();
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<uiQuickSelectSlotInfoCollection>\n <Slots>\n{out} </Slots>\n</uiQuickSelectSlotInfoCollection>\n"
    );
    (xml, counts)
}

/// Wheel slot entries, (slot, items), and the number of slots each gun got.
type QsSlots = (Vec<(String, String)>, Vec<usize>);

/// The base guns' slot entries in a copy of the game's slot file, renamed: (slot, items) in the
/// file's order, and the number of slots each gun got.
fn ref_qs_slots(t: &str, guns: &[Gun]) -> Result<QsSlots> {
    let slots = xml::path_h(t, &[xml::name(t, xml::root(t)?), "Slots"])?;
    let (mut out, mut counts) = (vec![], vec![0; guns.len()]);
    for slot in xml::children(t, slots)? {
        let key = xml::attr(t, slot, "key").ok_or_else(|| anyhow!("quickselectslots.ymt: slot without key"))?.to_owned();
        let Some(items) = xml::child_h(t, slot, "SlotItems")? else { continue };
        let mut hits = vec![];
        for (k, g) in guns.iter().enumerate() {
            let want = joaat(&g.spec.base_weapon);
            let before = hits.len();
            for it in xml::children(t, items)? {
                if xml::child_text_h(t, it, "Id")?.is_some_and(|id| xml::value_hash(id) == want) {
                    let lines: Vec<String> = g.fam.clone_lines(&el_lines(t, it));
                    hits.push(xml::reindent(&lines.concat(), "    ", "\n"));
                }
            }
            if hits.len() > before {
                counts[k] += 1;
            }
        }
        if !hits.is_empty() {
            out.push((key, hits.concat()));
        }
    }
    Ok((out, counts))
}

/// The add-on's install.xml. `weapons` are the weapons files it replaces with merged copies (game
/// path, file).
fn install_xml(pkg: &Packaging, weapons: &[(String, String)]) -> String {
    let fr = |game: &str, file: &str| {
        format!("      <FileReplacement>\n        <GamePath>{game}</GamePath>\n        <FilePath>{file}</FilePath>\n      </FileReplacement>\n")
    };
    let d = &pkg.data_dir;
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<EasyInstall>
  <Name>{name}</Name>
  <Author>{author}</Author>
  <Version>{version}</Version>
  <Link></Link>
  <Metadata></Metadata>
  <Resources>
    <Resource>
      <DataFile>{strings}</DataFile>
    </Resource>
    <Resource>
      <StreamingFiles isAddon="true">stream</StreamingFiles>
      <DataFile type="WEAPON_TXD_CHAIN_FILE">{d}/weapontxdchain.ymt</DataFile>
{arch}{comp}{qsi}{weapons}      <DataFile type="WHEEL_SLOT_FILE">{d}/quickselectslots.ymt</DataFile>
{cat}    </Resource>
  </Resources>
</EasyInstall>
"#,
        name = xml_escape(&pkg.name),
        author = xml_escape(&pkg.author),
        version = xml_escape(&pkg.version),
        strings = xml_escape(&pkg.strings_file),
        arch = fr(game_path::ARCHETYPES, "merged/weaponarchetypes.meta"),
        comp = fr(game_path::COMPONENTS, "merged/weaponcomponents.meta"),
        qsi = fr(game_path::QS_ITEMS, "merged/quickselectitems.ymt"),
        weapons = weapons.iter().map(|(gp, f)| fr(gp, f)).collect::<String>(),
        cat = fr(game_path::CATALOG, "catalog/catalog_sp.ymt"),
    )
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    #[test]
    fn additions_are_marked_and_described() {
        let t = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Blob>\n  <Infos>\n    <Item>\n      <Name>A</Name>\n    </Item>\n  </Infos>\n</Blob>\n";
        let at = xml::before_close(t, xml::child(t, xml::root(t).unwrap(), "Infos").unwrap().unwrap());
        let mut notes = vec![];
        let once = apply(t, vec![Ins::new(at, "WEAPON_B", "weapon entry", "    <Item>\n      <Name>B</Name>\n    </Item>\n".into())], &mut notes);
        // two around the block, and the note at the top, which names the marker twice
        assert_eq!(once.matches(MARK).count(), 4, "{once}");
        assert!(once.contains("    <!-- WEAPON STASH MOD: WEAPON_B weapon entry -->\n    <Item>\n      <Name>B</Name>"), "{once}");
        assert!(once.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- WEAPON STASH MOD: "), "{once}");
        assert_eq!(notes.len(), 1);
        assert!(notes[0].place.starts_with("inside <Blob> / <Infos>"), "{}", notes[0].place);
        // a second round on the same file doesn't repeat the note at the top
        let at = once.find("</Blob>").unwrap();
        let twice = apply(&once, vec![Ins::new(at, "WEAPON_C", "other", "  <C />\n".into())], &mut notes);
        assert_eq!(twice.matches("added its guns to this file").count(), 1);
        assert!(xml::root(&twice).is_ok());
        let help = merge_notes("update:/x64/packs/base/data/ai/weapons.ymt", &notes);
        assert!(help.contains("==== WEAPON_B weapon entry\r\nGoes inside <Blob> / <Infos>"), "{help}");
    }

    #[test]
    fn update_guns_files_keep_their_pack() {
        assert_eq!(merged_name("update:/x64/packs/base/data/ai/weapons.ymt"), "merged/weapons.ymt");
        assert_eq!(
            merged_name("update:/x64/pack_patch/mp006/data/ai/weapon_revolver_navy.ymt"),
            "merged/mp006/weapon_revolver_navy.ymt"
        );
    }

    #[test]
    fn weapon_names_of_a_file() {
        let t = "<CWeaponInfoBlob><Infos><Item><Infos>\n<Item type=\"CWeaponInfo\">\n<Name>WEAPON_A</Name>\n</Item>\n<Item type=\"CWeaponInfo\">\n<Name>WEAPON_B</Name>\n</Item>\n</Infos></Item></Infos></CWeaponInfoBlob>";
        assert_eq!(weapon_names(t), ["WEAPON_A", "WEAPON_B"]);
    }

    #[test]
    fn slot_names_written_every_way() {
        let fam = Family::new(&["lemat"], "pinfire");
        let block = |name: &str, slot: &str| format!("<Item type=\"CWeaponInfo\">\n<Name>{name}</Name>\n{slot}\n</Item>");
        // the game's own LeMat and Elephant Rifle entries leave it empty
        let b = block("WEAPON_REVOLVER_LEMAT", "<Slot />");
        assert_eq!(base_slot_name(&b, "WEAPON_REVOLVER_LEMAT", &fam).unwrap(), "slot_revolver_lemat");
        let b = block("WEAPON_REVOLVER_CATTLEMAN", "<Slot>SLOT_REVOLVER_CATTLEMAN</Slot>");
        assert_eq!(base_slot_name(&b, "WEAPON_REVOLVER_CATTLEMAN", &fam).unwrap(), "slot_revolver_cattleman");
        let b = block("WEAPON_PISTOL_M1899", "<Slot>0x2D208363</Slot>");
        assert_eq!(base_slot_name(&b, "WEAPON_PISTOL_M1899", &fam).unwrap(), "slot_pistol_m1899");
    }
}

#[cfg(test)]
mod tune_tests {
    use super::*;

    const BLOCK: &str = r#"<Item type="CWeaponInfo">
  <Name>WEAPON_REPEATER_NEWGUN</Name>
  <AnimationLookupHash>WEAPON_REPEATER_WINCHESTER</AnimationLookupHash>
  <WeaponTimeBetweenShots>
    <TimeBetweenShotsMin value="0.60000000" />
    <TimeBetweenShotsMax value="0.60000000" />
  </WeaponTimeBetweenShots>
  <WeaponReload>
    <AnimReloadRate value="1.10000000" />
    <SectionedReloadInfo>repeater_winchester</SectionedReloadInfo>
  </WeaponReload>
</Item>"#;

    #[test]
    fn untouched_unless_tuned() {
        assert_eq!(tuned(BLOCK.to_owned(), &Tune::default(), None).unwrap(), BLOCK);
        assert!(!Tune::default().is_tuned());
    }

    #[test]
    fn fire_reload_and_animations() {
        let t = Tune { fire_rate: 2.0, reload_rate: 1.5, animations: Some("WEAPON_REPEATER_CARBINE".into()) };
        let a = AnimSource { weapon: "WEAPON_REPEATER_CARBINE".into(), sectioned_reload: Some("repeater_carbine".into()) };
        let b = tuned(BLOCK.to_owned(), &t, Some(&a)).unwrap();
        assert!(b.contains(r#"<TimeBetweenShotsMin value="0.30000000" />"#), "{b}");
        assert!(b.contains(r#"<TimeBetweenShotsMax value="0.30000000" />"#));
        assert!(b.contains(r#"<AnimReloadRate value="1.65000000" />"#));
        assert!(b.contains("<AnimationLookupHash>WEAPON_REPEATER_CARBINE</AnimationLookupHash>"));
        assert!(b.contains("<SectionedReloadInfo>repeater_carbine</SectionedReloadInfo>"));
        assert!(b.contains("<Name>WEAPON_REPEATER_NEWGUN</Name>"));
    }

    #[test]
    fn only_offered_choices() {
        let t = Tune { fire_rate: 9.0, reload_rate: f64::NAN, animations: Some(" weapon_rifle_springfield ".into()) }.checked();
        assert_eq!(t.fire_rate, 3.0);
        assert_eq!(t.reload_rate, 1.0);
        assert_eq!(t.animations.as_deref(), Some("WEAPON_RIFLE_SPRINGFIELD"));
        assert_eq!(Tune { animations: Some("rm -rf".into()), ..Tune::default() }.checked().animations, None);
    }
}

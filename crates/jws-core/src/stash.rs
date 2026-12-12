//! The player's stash: the guns they converted, kept in the app's data folder (so the original
//! downloads aren't needed again), and installing all enabled guns into the game as one LML mod.

use crate::lml;
use crate::modpkg::{weapon_part, Detected};
use crate::recipe::{build, cweaponinfo_block, GunSpec, Packaging, Tune};
use crate::text::{decode, encode, read_text};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Our LML mod folder.
use crate::vanilla::WHEEL_ICONS;

pub const MOD_FOLDER: &str = "JohnsWeaponStash";
pub const MOD_NAME: &str = "John's Weapon Stash";
/// Shown as the mod's author in Lenny's Mod Loader.
pub const MOD_AUTHOR: &str = "kserezz";
/// Add-on builds made before the app (the proof of concept). Never merged into; they define the same
/// guns, so they must be switched off while the app's build is on.
pub const OLD_BUILDS: &[&str] = &["AddonWeapons_POC"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gun {
    /// family token, also the gun's id (`tommygun`)
    pub token: String,
    /// full name (`Thompson M1921`)
    pub name: String,
    /// name in the weapon wheel (`Tommy Gun`)
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub price: String,
    pub base_weapon: String,
    pub base_token: String,
    /// other family names of the base gun's models (`pumpaction` for the Varmint Rifle)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_tokens: Vec<String>,
    /// the file the player dropped
    pub source: String,
    pub enabled: bool,
    pub added: String,
    /// the mod changed the gun's stats (we keep its weapon info file, as weapons.ymt)
    pub has_stats: bool,
    /// model and texture file names, kept in guns/<token>/models
    pub models: Vec<String>,
    /// the player's handling changes (TUNE IT)
    #[serde(default)]
    pub tune: Tune,
    /// made from a copy of the mod that the AI helper fixed: what it changed, with whose leave
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_edition: Option<crate::ai::fix::AiEdition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub game_dir: Option<PathBuf>,
    /// "local", "hosted" or "off"
    pub ai_mode: String,
    pub ollama_model: String,
    pub auto_rebuild: bool,
    pub backup_saves: bool,
    /// the gunsmiths sell the guns (next to the guns they're based on)
    pub sell_at_gunsmiths: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            game_dir: None,
            ai_mode: "off".into(),
            ollama_model: String::new(),
            auto_rebuild: true,
            backup_saves: true,
            sell_at_gunsmiths: true,
        }
    }
}

/// What the last install was built from, to notice when other mods change.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastInstall {
    pub at: String,
    pub guns: Vec<String>,
    /// (file, size, modified seconds)
    pub sources: Vec<(PathBuf, u64, u64)>,
    /// the app version that built it (empty for builds older than 0.2)
    #[serde(default)]
    pub app_version: String,
    /// whether that build put the guns in the gunsmiths
    #[serde(default)]
    pub sold: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StashData {
    pub version: u32,
    pub guns: Vec<Gun>,
    pub settings: Settings,
    pub last_install: Option<LastInstall>,
    /// guns were added, removed or switched since the last install
    pub dirty: bool,
}

pub struct Stash {
    pub dir: PathBuf,
    pub data: StashData,
}

impl Stash {
    pub fn open(dir: &Path) -> Result<Stash> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let f = dir.join("stash.json");
        let data = if f.is_file() {
            serde_json::from_str(&read_text(&f)?).with_context(|| format!("reading {}", f.display()))?
        } else {
            StashData { version: 1, ..Default::default() }
        };
        Ok(Stash { dir: dir.to_path_buf(), data })
    }

    pub fn save(&self) -> Result<()> {
        let f = self.dir.join("stash.json");
        let tmp = self.dir.join("stash.json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&self.data)?)?;
        std::fs::rename(&tmp, &f).with_context(|| format!("saving {}", f.display()))
    }

    pub fn gun_dir(&self, token: &str) -> PathBuf {
        self.dir.join("guns").join(token)
    }

    /// The gun's own wheel icon (from the mod), if it came with one.
    pub fn gun_icon(&self, token: &str) -> Option<PathBuf> {
        let p = self.gun_dir(token).join("icon.png");
        p.is_file().then_some(p)
    }

    pub fn gun(&self, token: &str) -> Option<&Gun> {
        self.data.guns.iter().find(|g| g.token == token)
    }

    /// Keep a detected gun: copy its files into the stash. `ai_edition` is set when the files come
    /// from a copy of the mod that the AI helper fixed.
    #[allow(clippy::too_many_arguments)]
    pub fn add_gun(
        &mut self,
        det: &Detected,
        name: &str,
        label: &str,
        description: &str,
        token: &str,
        source: &str,
        tune: Tune,
        ai_edition: Option<crate::ai::fix::AiEdition>,
    ) -> Result<Gun> {
        if self.gun(token).is_some() {
            bail!("you already have a gun called '{token}'");
        }
        let dir = self.gun_dir(token);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(dir.join("models"))?;
        if let Some(w) = &det.mod_weapons {
            std::fs::copy(w, dir.join("weapons.ymt")).with_context(|| format!("copying {}", w.display()))?;
        }
        let mut models = vec![];
        for m in &det.models {
            let n = m.file_name().ok_or_else(|| anyhow!("bad file {}", m.display()))?.to_string_lossy().into_owned();
            std::fs::copy(m, dir.join("models").join(&n)).with_context(|| format!("copying {}", m.display()))?;
            models.push(n);
        }
        models.sort();
        if let Some(icons) = &det.icon
            && let Some(png) = crate::modpkg::mod_icon(icons, &det.base_weapon)
        {
            std::fs::write(dir.join("icon.png"), png)?;
            std::fs::copy(icons, dir.join(WHEEL_ICONS)).with_context(|| format!("copying {}", icons.display()))?;
        }
        let gun = Gun {
            token: token.into(),
            name: name.trim().into(),
            label: label.trim().into(),
            description: description.trim().into(),
            price: String::new(),
            base_weapon: det.base_weapon.clone(),
            base_token: det.base_token.clone(),
            extra_tokens: det.extra_tokens.clone(),
            source: source.into(),
            enabled: true,
            added: today(),
            has_stats: det.mod_weapons.is_some(),
            models,
            tune: tune.checked(),
            ai_edition,
        };
        self.data.guns.push(gun.clone());
        self.data.dirty = true;
        self.save()?;
        Ok(gun)
    }

    pub fn remove_gun(&mut self, token: &str) -> Result<()> {
        let n = self.data.guns.len();
        self.data.guns.retain(|g| g.token != token);
        if self.data.guns.len() == n {
            bail!("no gun called '{token}'");
        }
        let dir = self.gun_dir(token);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        self.data.dirty = true;
        self.save()
    }

    /// Change how a gun handles; the game gets it at the next install.
    pub fn set_tune(&mut self, token: &str, tune: Tune) -> Result<()> {
        let g = self.data.guns.iter_mut().find(|g| g.token == token).ok_or_else(|| anyhow!("no gun called '{token}'"))?;
        let tune = tune.checked();
        if g.tune != tune {
            g.tune = tune;
            self.data.dirty = true;
        }
        self.save()
    }

    pub fn set_enabled(&mut self, token: &str, enabled: bool) -> Result<()> {
        let g = self.data.guns.iter_mut().find(|g| g.token == token).ok_or_else(|| anyhow!("no gun called '{token}'"))?;
        if g.enabled != enabled {
            g.enabled = enabled;
            self.data.dirty = true;
        }
        self.save()
    }

    fn specs(&self) -> Vec<GunSpec> {
        self.data
            .guns
            .iter()
            .filter(|g| g.enabled)
            .map(|g| {
                let dir = self.gun_dir(&g.token);
                GunSpec {
                    base_token: g.base_token.clone(),
                    extra_tokens: g.extra_tokens.clone(),
                    base_weapon: g.base_weapon.clone(),
                    new_token: g.token.clone(),
                    label: g.label.clone(),
                    // without its own stats a gun starts from its base gun's active entry, wherever
                    // that is (an update gun's is in its pack's own file, not in weapons.ymt)
                    mod_weapons: g.has_stats.then(|| dir.join("weapons.ymt")),
                    models: g.models.iter().map(|m| dir.join("models").join(m)).collect(),
                    wheel_icons: Some(dir.join(WHEEL_ICONS)).filter(|p| p.is_file()),
                    tune: g.tune.clone(),
                }
            })
            .collect()
    }
}

pub fn app_packaging(version: &str, sell_at_gunsmiths: bool) -> Packaging {
    Packaging {
        name: MOD_NAME.into(),
        author: MOD_AUTHOR.into(),
        version: version.into(),
        data_dir: "data".into(),
        strings_file: "strings/johns_weapon_stash.gxt2".into(),
        sell_at_gunsmiths,
    }
}

// ------------------------------------------------------------------------------------------ the game

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameInfo {
    pub dir: Option<PathBuf>,
    pub found: bool,
    pub lml: bool,
    pub scripthook: bool,
    /// ScriptHookRDR2's in-game overlay ([Interface] Enable); on can hang the game at start
    pub overlay_on: Option<bool>,
    pub steam: bool,
    pub running: bool,
}

pub fn game_info(dir: Option<&Path>) -> GameInfo {
    let Some(d) = dir.filter(|d| d.join("RDR2.exe").is_file()) else {
        return GameInfo { dir: dir.map(Path::to_path_buf), found: false, lml: false, scripthook: false, overlay_on: None, steam: false, running: false };
    };
    let overlay_on = std::fs::read_to_string(d.join("ScriptHookConfig.ini")).ok().and_then(|t| {
        let i = t.to_lowercase().find("[interface]")?;
        let m = Regex::new(r"(?im)^\s*enable\s*=\s*(\w+)").unwrap().captures(&t[i..])?;
        Some(matches!(m[1].to_lowercase().as_str(), "true" | "1" | "yes"))
    });
    GameInfo {
        dir: Some(d.to_path_buf()),
        found: true,
        lml: d.join("vfs.asi").is_file() && d.join("lml").is_dir(),
        scripthook: d.join("ScriptHookRDR2.dll").is_file(),
        overlay_on,
        steam: d.components().any(|c| c.as_os_str().eq_ignore_ascii_case("steamapps")),
        running: game_running(),
    }
}

/// The usual install places: Steam libraries, then the Rockstar and Epic launchers' defaults.
pub fn find_game() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
        roots.push(PathBuf::from(r"C:\Program Files\Steam"));
    } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/Steam"));
        roots.push(home.join(".steam/steam"));
        roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }
    let path_re = Regex::new(r#""path"\s+"([^"]+)""#).unwrap();
    let mut libs = roots.clone();
    for r in &roots {
        if let Ok(v) = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")) {
            libs.extend(path_re.captures_iter(&v).map(|c| PathBuf::from(c[1].replace(r"\\", r"\"))));
        }
    }
    let mut candidates: Vec<PathBuf> = libs.iter().map(|l| l.join("steamapps/common/Red Dead Redemption 2")).collect();
    if cfg!(windows) {
        candidates.push(PathBuf::from(r"C:\Program Files\Rockstar Games\Red Dead Redemption 2"));
        candidates.push(PathBuf::from(r"C:\Program Files\Epic Games\RedDeadRedemption2"));
    }
    candidates.into_iter().find(|c| c.join("RDR2.exe").is_file())
}

pub fn game_running() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "RDR2.exe"))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq RDR2.exe", "/NH"])
            .creation_flags(0x0800_0000) // no console window
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("RDR2.exe"))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        false
    }
}

/// The game's save folder (Profiles), under Proton on Linux or in Documents on Windows.
pub fn saves_dir(game: &Path) -> Option<PathBuf> {
    let tail = "Rockstar Games/Red Dead Redemption 2/Profiles";
    let mut c = vec![];
    if let Some(steamapps) = game.parent().and_then(Path::parent) {
        c.push(steamapps.join("compatdata/1174180/pfx/drive_c/users/steamuser/Documents").join(tail));
    }
    if let Some(up) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        c.push(up.join("Documents").join(tail));
        c.push(up.join("OneDrive/Documents").join(tail));
    }
    c.into_iter().find(|p| p.is_dir())
}

/// Copy the save folder into the stash's backups (the 10 newest are kept).
pub fn backup_saves(game: &Path, stash_dir: &Path) -> Result<Option<PathBuf>> {
    let Some(src) = saves_dir(game) else { return Ok(None) };
    let root = stash_dir.join("backups");
    let dest = root.join(format!("saves-{}", now_compact()));
    for e in walkdir::WalkDir::new(&src).into_iter().filter_map(|e| e.ok()) {
        let rel = e.path().strip_prefix(&src)?;
        let out = dest.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&out)?;
        } else if e.file_type().is_file() {
            std::fs::copy(e.path(), &out).with_context(|| format!("backing up {}", e.path().display()))?;
        }
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&root)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    old.sort();
    for p in old.iter().rev().skip(10) {
        let _ = std::fs::remove_dir_all(p);
    }
    Ok(Some(dest))
}

// ------------------------------------------------------------------------------------------ install

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub key: &'static str,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub steps: Vec<Step>,
    pub report: Value,
    pub warnings: Vec<String>,
    pub mod_dir: PathBuf,
    pub guns: usize,
}

/// Display name of the mod a file comes from (`W.E.R.O (No Head Grabbing)`), or "the game" for the
/// game's own copy.
pub fn provider(lml_dir: &Path, file: &Path, mods: &[lml::ModEntry]) -> String {
    let Ok(rel) = file.strip_prefix(lml_dir) else { return "the game".into() };
    let rel = rel.to_string_lossy().replace('\\', "/");
    mods.iter()
        .filter(|m| rel.starts_with(&format!("{}/", m.folder)))
        .max_by_key(|m| m.folder.len())
        .map(|m| if m.name.is_empty() { m.folder.clone() } else { m.name.clone() })
        .unwrap_or_else(|| rel.split('/').next().unwrap_or_default().to_owned())
}

fn fingerprint(files: &[&Path]) -> Vec<(PathBuf, u64, u64)> {
    files
        .iter()
        .map(|f| {
            let m = std::fs::metadata(f).ok();
            let size = m.as_ref().map_or(0, |m| m.len());
            let mtime = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            (f.to_path_buf(), size, mtime)
        })
        .collect()
}

/// Why the installed build is out of date, if it is: another mod changed one of the files we merged
/// into, or the player changed their guns.
pub fn rebuild_reason(stash: &Stash, game: &Path, app_version: &str) -> Option<String> {
    if stash.data.dirty {
        return Some("You changed your guns since the last install.".into());
    }
    let last = stash.data.last_install.as_ref()?;
    if stash.data.guns.iter().all(|g| !g.enabled) {
        return None;
    }
    if last.app_version != app_version {
        // a statement like the others: the app and the CLI add what to do about it
        return Some("The app was updated since your last install, so the game doesn't have its improvements yet.".into());
    }
    if last.sold != stash.data.settings.sell_at_gunsmiths {
        return Some("You changed whether the gunsmiths sell your guns.".into());
    }
    let bases: Vec<&str> = stash.data.guns.iter().filter(|g| g.enabled).map(|g| g.base_weapon.as_str()).collect();
    let mut exclude = vec![MOD_FOLDER];
    exclude.extend(OLD_BUILDS);
    let copies = crate::vanilla::copies(game, &stash.dir).ok();
    let Ok((src, _)) = lml::shared_sources(game, &exclude, &bases, copies.as_ref()) else {
        return Some("Your mod setup changed.".into());
    };
    let now = fingerprint(&source_files(&src));
    (now != last.sources).then(|| "Another mod changed a file your guns are merged into.".into())
}

fn source_files(src: &crate::SharedSources) -> Vec<&Path> {
    let mut v: Vec<&Path> = vec![&src.weapons, &src.archetypes, &src.components, &src.qs_items, &src.catalog];
    v.extend(src.txdchain_ref.as_deref());
    v.extend(src.qs_slots_ref.as_deref());
    v.extend(src.order_sources.iter().map(PathBuf::as_path));
    v.extend(src.weapon_files.iter().map(|(_, p)| p.as_path()));
    v.extend(src.pack_components.iter().map(PathBuf::as_path));
    v.sort();
    v.dedup();
    v
}

/// Build every enabled gun and install the result as `lml/JohnsWeaponStash`, last in LML's load order.
pub fn install(stash: &mut Stash, game: &Path, app_version: &str, mut on_step: impl FnMut(&Step)) -> Result<Outcome> {
    if game_running() {
        bail!("Red Dead Redemption 2 is running. Close it first; the game reads these files when it starts.");
    }
    let lml_dir = game.join("lml");
    if !lml_dir.join("mods.xml").is_file() {
        bail!("Lenny's Mod Loader isn't set up in {} (no lml/mods.xml)", game.display());
    }
    let mut steps = vec![];
    let mut step = |key: &'static str, title: String, detail: String| {
        let s = Step { key, title, detail };
        on_step(&s);
        steps.push(s);
    };
    // earlier add-on builds define the same guns: both on at once would clash
    let old_on = enabled_old_builds(game);
    if !old_on.is_empty() {
        disable_old_builds(game)?;
        step("old", "Switched off the old test build".into(), old_on.join(", "));
    }
    let mods = lml::read_mods(&lml_dir)?;
    let final_dir = lml_dir.join(MOD_FOLDER);

    if stash.data.settings.backup_saves {
        match backup_saves(game, &stash.dir)? {
            Some(p) => step("backup", "Backed up your saves".into(), p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            None => step("backup", "Backed up your saves".into(), "no save folder found, nothing to back up".into()),
        }
    }

    let enabled: Vec<&Gun> = stash.data.guns.iter().filter(|g| g.enabled).collect();
    if enabled.is_empty() {
        if final_dir.exists() {
            std::fs::remove_dir_all(&final_dir)?;
        }
        edit_mods_xml(&lml_dir, |t| set_enabled_in(t, MOD_FOLDER, false))?;
        step("installed", "Removed the add-on".into(), "no guns are switched on".into());
        stash.data.dirty = false;
        stash.data.last_install = None;
        stash.save()?;
        return Ok(Outcome { steps, report: Value::Null, warnings: vec![], mod_dir: final_dir, guns: 0 });
    }

    let mut exclude = vec![MOD_FOLDER];
    exclude.extend(OLD_BUILDS);
    let bases: Vec<&str> = enabled.iter().map(|g| g.base_weapon.as_str()).collect();
    let (copies, mut warnings) = match crate::vanilla::copies(game, &stash.dir) {
        Ok(c) => (Some(c), vec![]),
        Err(e) => (None, vec![format!("couldn't read the game's own files: {e:#}")]),
    };
    let (src, more) = lml::shared_sources(game, &exclude, &bases, copies.as_ref()).map_err(|e| match copies {
        None => e.context("read the game's keys first (Settings → Game files)"),
        Some(_) => e,
    })?;
    warnings.extend(more);
    step(
        "checked",
        "Checked your other mods".into(),
        format!(
            "weapons from {} · catalogue from {}",
            provider(&lml_dir, &src.weapons, &mods),
            provider(&lml_dir, &src.catalog, &mods)
        ),
    );

    let specs = stash.specs();
    let b = build(&src, &specs, &app_packaging(app_version, stash.data.settings.sell_at_gunsmiths))?;
    let r = &b.report;
    let made: Vec<String> = r.as_object().map(|o| o.iter().map(|(w, v)| format!("{w} · slot {}", v["slot_order"])).collect()).unwrap_or_default();
    step("made", format!("Made {} new weapon{}", made.len(), if made.len() == 1 { "" } else { "s" }), made.join(" · "));
    // each weapons file a new gun went into: weapons.ymt, or an update gun's own file
    let mut homes: Vec<String> =
        r.as_object().map(|o| o.values().filter_map(|v| v["weapons_file"].as_str().map(str::to_owned)).collect()).unwrap_or_default();
    homes.sort();
    homes.dedup();
    let homes: Vec<String> = homes
        .iter()
        .map(|gp| {
            let file = if gp.as_str() == crate::recipe::game_path::WEAPONS {
                Some(src.weapons.as_path())
            } else {
                src.weapon_files.iter().find(|(g, _)| g == gp).map(|(_, p)| p.as_path())
            };
            let name = gp.rsplit('/').next().unwrap_or(gp);
            file.map_or_else(|| name.to_owned(), |f| format!("{name} from {}", provider(&lml_dir, f, &mods)))
        })
        .collect();
    step("stats", "Merged the stats".into(), format!("{} · nothing removed", homes.join(" · ")));
    let sum = |k: &str| r.as_object().map_or(0, |o| o.values().map(|v| v[k].as_u64().unwrap_or(0)).sum::<u64>());
    let models = r.as_object().map_or(0, |o| o.values().map(|v| v["models"].as_array().map_or(0, Vec::len)).sum::<usize>());
    step(
        "models",
        "Merged models and attachments".into(),
        format!("{} · {models} models · {} parts", provider(&lml_dir, &src.archetypes, &mods), sum("merged_parts_components")),
    );
    step("catalog", "Added them to the catalogue".into(), format!("{} · {} items", provider(&lml_dir, &src.catalog, &mods), sum("catalog_items")));
    step("wheel", "Gave them places in the weapon wheel".into(), format!("{} wheel slots", sum("wheel_slots")));

    // write next to the live folder, then swap, so a failure never leaves half a mod behind
    let staging = lml_dir.join(format!("{MOD_FOLDER}.new"));
    let old = lml_dir.join(format!("{MOD_FOLDER}.old"));
    for d in [&staging, &old] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
    }
    b.write_new(&staging)?;
    if final_dir.exists() {
        std::fs::rename(&final_dir, &old)?;
    }
    if let Err(e) = std::fs::rename(&staging, &final_dir) {
        if old.exists() {
            let _ = std::fs::rename(&old, &final_dir);
        }
        return Err(e).context("installing the new build");
    }
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    if stash.data.settings.sell_at_gunsmiths {
        let pages: u64 = r.as_object().map_or(0, |o| o.values().map(|v| v["shops_catalogue_pages"].as_u64().unwrap_or(0)).sum());
        step("sold", "Put them in the gunsmiths".into(), format!("{pages} catalogue pages · each after the gun it's based on"));
    }
    step("installed", "Installed it".into(), format!("lml/{MOD_FOLDER}"));
    edit_mods_xml(&lml_dir, |t| register_in(t, MOD_FOLDER, MOD_NAME))?;
    step("registered", "Told Lenny's Mod Loader".into(), "switched on, loads last so it wins".into());

    stash.data.dirty = false;
    stash.data.last_install = Some(LastInstall {
        at: now_compact(),
        guns: enabled.iter().map(|g| g.token.clone()).collect(),
        sources: fingerprint(&source_files(&src)),
        app_version: app_version.into(),
        sold: stash.data.settings.sell_at_gunsmiths,
    });
    stash.save()?;
    let guns = enabled.len();
    Ok(Outcome { steps, report: b.report, warnings, mod_dir: final_dir, guns })
}

/// Old add-on builds that are switched on (they define the same guns and must be off).
pub fn enabled_old_builds(game: &Path) -> Vec<String> {
    lml::read_mods(&game.join("lml"))
        .map(|ms| ms.into_iter().filter(|m| m.enabled && OLD_BUILDS.contains(&m.folder.as_str())).map(|m| m.folder).collect())
        .unwrap_or_default()
}

pub fn disable_old_builds(game: &Path) -> Result<()> {
    let lml_dir = game.join("lml");
    for f in OLD_BUILDS {
        edit_mods_xml(&lml_dir, |t| set_enabled_in(t, f, false))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ mods.xml

/// Edit mods.xml as text (keeping its BOM, line endings and everything else), with a backup.
fn edit_mods_xml(lml_dir: &Path, f: impl Fn(&str) -> Result<Option<String>>) -> Result<()> {
    let path = lml_dir.join("mods.xml");
    let raw = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let bom = raw.starts_with(b"\xEF\xBB\xBF");
    let Some(new) = f(&decode(&raw))? else { return Ok(()) };
    let first = lml_dir.join("mods.xml.jws-before-first-install");
    if !first.exists() {
        std::fs::write(&first, &raw)?;
    }
    std::fs::write(lml_dir.join("mods.xml.jws-previous"), &raw)?;
    let mut out = if bom { b"\xEF\xBB\xBF".to_vec() } else { vec![] };
    out.extend(encode(&new));
    let tmp = lml_dir.join("mods.xml.jws-tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))
}

fn xml_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

fn line_start(t: &str, at: usize) -> usize {
    t[..at].rfind('\n').map_or(0, |k| k + 1)
}

/// Make sure `folder` is listed, switched on, and last in the load order. `None` if nothing changes.
pub fn register_in(text: &str, folder: &str, name: &str) -> Result<Option<String>> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut t = text.to_owned();
    let open = format!("<Mod folder=\"{}\">", xml_attr(folder));
    if t.contains(&open) {
        if let Some(n) = set_enabled_in(&t, folder, true)? {
            t = n;
        }
    } else {
        let end = t.find("</Mods>").ok_or_else(|| anyhow!("mods.xml has no </Mods>"))?;
        let at = line_start(&t, end);
        let entry = format!(
            "    {open}{nl}      <Name>{}</Name>{nl}      <Enabled>true</Enabled>{nl}      <Overwrite>false</Overwrite>{nl}      <DisabledGroups />{nl}    </Mod>{nl}",
            xml_attr(name)
        );
        t.insert_str(at, &entry);
    }
    // last in <LoadOrder>: drop our old line, then put ours on its own line before </LoadOrder>
    let lo_s = t.find("<LoadOrder>").ok_or_else(|| anyhow!("mods.xml has no <LoadOrder>"))?;
    let lo_e = lo_s + t[lo_s..].find("</LoadOrder>").ok_or_else(|| anyhow!("mods.xml has no </LoadOrder>"))?;
    let entry_line = format!("<Mod>{}</Mod>", xml_attr(folder));
    let entries: Vec<&str> = t[lo_s..lo_e].lines().map(str::trim).filter(|l| l.starts_with("<Mod>")).collect();
    if entries.last() != Some(&entry_line.as_str()) {
        let inner_start = lo_s + "<LoadOrder>".len();
        let inner: String = t[inner_start..lo_e].split_inclusive('\n').filter(|l| l.trim() != entry_line).collect();
        // `inner` ends with the indentation in front of </LoadOrder>, unless that shares a line
        let new_inner = match inner.rfind('\n') {
            Some(k) if inner[k + 1..].trim().is_empty() => {
                format!("{}    {entry_line}{nl}{}", &inner[..=k], &inner[k + 1..])
            }
            _ => format!("{inner}{nl}    {entry_line}{nl}"),
        };
        t = format!("{}{new_inner}{}", &t[..inner_start], &t[lo_e..]);
    }
    Ok((t != text).then_some(t))
}

/// Switch a listed mod on or off. `None` if it isn't listed or already in that state.
pub fn set_enabled_in(text: &str, folder: &str, enabled: bool) -> Result<Option<String>> {
    let open = format!("<Mod folder=\"{}\">", xml_attr(folder));
    let Some(i) = text.find(&open) else { return Ok(None) };
    let j = text[i..].find("</Mod>").map(|k| i + k).ok_or_else(|| anyhow!("mods.xml: {folder} is never closed"))?;
    let block = &text[i..j];
    let want = if enabled { "true" } else { "false" };
    let new_block = match (block.find("<Enabled>"), block.find("</Enabled>")) {
        (Some(a), Some(b)) if a < b => {
            if block[a + 9..b].trim().eq_ignore_ascii_case(want) {
                return Ok(None);
            }
            format!("{}<Enabled>{want}</Enabled>{}", &block[..a], &block[b + 10..])
        }
        _ => {
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            format!("{open}{nl}      <Enabled>{want}</Enabled>{}", &block[open.len()..])
        }
    };
    Ok(Some(format!("{}{new_block}{}", &text[..i], &text[j..])))
}

// ------------------------------------------------------------------------------------------ odds and ends

/// Stats shown when reviewing a mod: (magazine, damage, seconds between shots).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub magazine: Option<f64>,
    pub damage: Option<f64>,
    pub time_between_shots: Option<f64>,
}

pub fn weapon_stats(weapons_text: &str, weapon: &str) -> Option<Stats> {
    let b = cweaponinfo_block(weapons_text, weapon).ok()?;
    let num = |re: &str| Regex::new(re).unwrap().captures(&b).and_then(|c| c[1].parse::<f64>().ok());
    let clip = ["<ClipInfos>", "<UNK_MEMBER_0x6D43951C>", "<0x6D43951C>", "<hash_6D43951C>"].iter().find_map(|t| b.find(t)).and_then(|k| {
        Regex::new(r#"<Size value="([-0-9.]+)""#).unwrap().captures(&b[k..]).and_then(|c| c[1].parse::<f64>().ok())
    });
    Some(Stats {
        magazine: clip,
        damage: num(r#"<Damage value="([-0-9.]+)""#),
        time_between_shots: num(r#"<TimeBetweenShotsMin value="([-0-9.]+)""#),
    })
}

/// Human name of a base gun.
/// The game's own guns and their names in the game.
pub const KNOWN_GUNS: &[(&str, &str)] = &[
        ("WEAPON_REVOLVER_CATTLEMAN", "Cattleman Revolver"),
        ("WEAPON_REVOLVER_DOUBLEACTION", "Double-Action Revolver"),
        ("WEAPON_REVOLVER_SCHOFIELD", "Schofield Revolver"),
        ("WEAPON_REVOLVER_LEMAT", "LeMat Revolver"),
        ("WEAPON_REVOLVER_NAVY", "Navy Revolver"),
        ("WEAPON_PISTOL_VOLCANIC", "Volcanic Pistol"),
        ("WEAPON_PISTOL_M1899", "M1899 Pistol"),
        ("WEAPON_PISTOL_MAUSER", "Mauser Pistol"),
        ("WEAPON_PISTOL_SEMIAUTO", "Semi-Automatic Pistol"),
        ("WEAPON_REPEATER_CARBINE", "Carbine Repeater"),
        ("WEAPON_REPEATER_WINCHESTER", "Lancaster Repeater"),
        ("WEAPON_REPEATER_HENRY", "Litchfield Repeater"),
        ("WEAPON_REPEATER_EVANS", "Evans Repeater"),
        ("WEAPON_RIFLE_VARMINT", "Varmint Rifle"),
        ("WEAPON_RIFLE_SPRINGFIELD", "Springfield Rifle"),
        ("WEAPON_RIFLE_BOLTACTION", "Bolt Action Rifle"),
        ("WEAPON_RIFLE_ELEPHANT", "Elephant Rifle"),
        ("WEAPON_SNIPERRIFLE_ROLLINGBLOCK", "Rolling Block Rifle"),
        ("WEAPON_SNIPERRIFLE_CARCANO", "Carcano Rifle"),
        ("WEAPON_SHOTGUN_DOUBLEBARREL", "Double-Barreled Shotgun"),
        ("WEAPON_SHOTGUN_SAWEDOFF", "Sawed-Off Shotgun"),
        ("WEAPON_SHOTGUN_PUMP", "Pump-Action Shotgun"),
        ("WEAPON_SHOTGUN_REPEATING", "Repeating Shotgun"),
        ("WEAPON_SHOTGUN_SEMIAUTO", "Semi-Auto Shotgun"),
        ("WEAPON_BOW", "Bow"),
];

/// A mod that brings a gun from Red Dead Online to single player (seen in their catalogues, December 2026).
pub fn online_gun_mod(weapon: &str) -> &'static str {
    match weapon {
        "WEAPON_RIFLE_ELEPHANT" => "Red Dead Online Improvements",
        "WEAPON_REVOLVER_NAVY" => "Catalogue Improvements",
        _ => "Catalogue Improvements or Red Dead Online Improvements",
    }
}

pub fn gun_display_name(weapon: &str) -> String {
    let known = KNOWN_GUNS;
    if let Some((_, n)) = known.iter().find(|(w, _)| w.eq_ignore_ascii_case(weapon)) {
        return (*n).to_owned();
    }
    weapon_part(weapon)
        .split('_')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn civil(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days_from_civil inverse
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn today() -> String {
    let (y, m, d) = civil(now_secs().div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

pub(crate) fn now_compact() -> String {
    let s = now_secs();
    let (y, m, d) = civil(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", t / 3600, t % 3600 / 60, t % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODS: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModsManager>\r\n  <Mods>\r\n    <Mod folder=\"A\">\r\n      <Name>A</Name>\r\n      <Enabled>true</Enabled>\r\n      <Overwrite>false</Overwrite>\r\n      <DisabledGroups />\r\n    </Mod>\r\n    <Mod folder=\"AddonWeapons_POC\">\r\n      <Name>POC</Name>\r\n      <Enabled>true</Enabled>\r\n      <Overwrite>false</Overwrite>\r\n      <DisabledGroups />\r\n    </Mod>\r\n  </Mods>\r\n  <LoadOrder>\r\n    <Mod>A</Mod>\r\n    <Mod>AddonWeapons_POC</Mod>\r\n  </LoadOrder>\r\n</ModsManager>";

    #[test]
    fn registers_last_and_enabled() {
        let t = decode(MODS.as_bytes());
        let r = register_in(&t, MOD_FOLDER, MOD_NAME).unwrap().unwrap();
        assert!(r.contains("    <Mod folder=\"JohnsWeaponStash\">\r\n      <Name>John's Weapon Stash</Name>\r\n      <Enabled>true</Enabled>"));
        assert!(r.ends_with("    <Mod>AddonWeapons_POC</Mod>\r\n    <Mod>JohnsWeaponStash</Mod>\r\n  </LoadOrder>\r\n</ModsManager>"), "{r}");
        assert!(!r.replace("\r\n", "").contains('\n'), "line endings kept");
        // idempotent
        assert_eq!(register_in(&r, MOD_FOLDER, MOD_NAME).unwrap(), None);
        // switched off and moved: comes back on and last
        let off = set_enabled_in(&r, MOD_FOLDER, false).unwrap().unwrap();
        let moved = off.replace("    <Mod>A</Mod>\r\n", "").replace("  </LoadOrder>", "    <Mod>A</Mod>\r\n  </LoadOrder>");
        let back = register_in(&moved, MOD_FOLDER, MOD_NAME).unwrap().unwrap();
        assert!(back.contains("<Mod folder=\"JohnsWeaponStash\">\r\n      <Name>John's Weapon Stash</Name>\r\n      <Enabled>true</Enabled>"));
        assert!(back.ends_with("    <Mod>A</Mod>\r\n    <Mod>JohnsWeaponStash</Mod>\r\n  </LoadOrder>\r\n</ModsManager>"), "{back}");
    }

    #[test]
    fn switches_old_build_off() {
        let t = decode(MODS.as_bytes());
        let r = set_enabled_in(&t, "AddonWeapons_POC", false).unwrap().unwrap();
        assert!(r.contains("<Name>POC</Name>\r\n      <Enabled>false</Enabled>"));
        assert_eq!(set_enabled_in(&r, "AddonWeapons_POC", false).unwrap(), None);
        assert_eq!(set_enabled_in(&r, "Missing", false).unwrap(), None);
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_787), (2026, 11, 30));
        assert_eq!(gun_display_name("WEAPON_RIFLE_SPRINGFIELD"), "Springfield Rifle");
        assert_eq!(gun_display_name("WEAPON_RIFLE_SOMETHING_NEW"), "Something New");
    }
}

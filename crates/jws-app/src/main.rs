// John's Weapon Stash: the desktop app. The screens are HTML in ui/; everything they do goes
// through the commands below, which call the engine in jws-core.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{anyhow, bail};
use jws_core::lml;
use jws_core::modpkg::{self, Detected, TokenProblem};
use jws_core::recipe::{game_path, Tune};
use jws_core::stash::{self, Gun, Outcome, Settings, Stash, Stats};
use jws_core::text::read_text;
use jws_core::{ai, keyread, vanilla};
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const STEAM_APP_ID: &str = "1174180";

/// A dropped mod that hasn't been added yet.
struct Parcel {
    source: String,
    root: PathBuf,
    /// we unpacked it (delete `root` when done)
    unpacked: bool,
    detected: Vec<Detected>,
    /// why the stash can't use it as it is (the AI helper may fix it)
    error: Option<String>,
    /// the AI helper's fixed copy (deleted when done) and what it changed
    edition: Option<(PathBuf, ai::fix::AiEdition)>,
    /// leave to let the AI change it: the author's permission, checked, or the debug switch
    permission: Option<ai::proof::Permission>,
}

impl Parcel {
    /// Where its files are: in the fixed copy, if the AI helper made one.
    fn dir(&self) -> &Path {
        self.edition.as_ref().map_or(&self.root, |(d, _)| d)
    }
}

struct App {
    stash: Stash,
    parcels: HashMap<String, Parcel>,
    /// the developer's debug switch (jws_core::debug), while it's on
    debug: Option<jws_core::debug::Grant>,
    /// wrong debug passwords since the app opened
    debug_misses: u32,
}

type Shared = Mutex<App>;

fn lock(app: &AppHandle) -> MutexGuard<'_, App> {
    app.state::<Shared>().inner().lock().unwrap_or_else(|p| p.into_inner())
}

fn msg(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Run blocking work off the UI thread, then give the memory it freed back to the system (reading a
/// 16 MB catalogue or the game's archives leaves the heap large otherwise).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
    let r = tauri::async_runtime::spawn_blocking(move || {
        let r = f();
        trim();
        r
    })
    .await;
    r.map_err(|e| e.to_string())?.map_err(msg)
}

fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only returns free heap pages to the system
    unsafe {
        libc::malloc_trim(0);
    }
}

/// A lighter web view: the screens are plain pages, so no GPU, no page cache and the smallest caches.
#[cfg(target_os = "linux")]
fn lighten(w: &tauri::WebviewWindow) {
    let _ = w.with_webview(|wv| {
        use webkit2gtk::{CacheModel, HardwareAccelerationPolicy, SettingsExt, WebContextExt, WebViewExt};
        let v = wv.inner();
        if let Some(s) = WebViewExt::settings(&v) {
            s.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
            s.set_enable_page_cache(false);
        }
        if let Some(c) = v.context() {
            c.set_cache_model(CacheModel::DocumentViewer);
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn lighten(_: &tauri::WebviewWindow) {}

// ------------------------------------------------------------------------------------------ views

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GunView {
    #[serde(flatten)]
    gun: Gun,
    base_name: String,
    hand: bool,
    parts: String,
    stats: Option<Stats>,
    base_stats: Option<Stats>,
    installed: bool,
    /// the gun's wheel icon (its own, or the gun it was made for), as a data URL
    icon: Option<String>,
}

/// One of the game's own guns, for TUNE IT's choice of animations.
#[derive(Serialize)]
struct VanillaGun {
    weapon: &'static str,
    name: &'static str,
    hand: bool,
}

#[derive(Serialize)]
struct Source {
    what: &'static str,
    from: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StateView {
    version: &'static str,
    game: stash::GameInfo,
    guns: Vec<GunView>,
    settings: Settings,
    rebuild_reason: Option<String>,
    sources: Vec<Source>,
    old_builds: Vec<String>,
    problems: Vec<String>,
    stash_dir: String,
    keys: keyread::KeyState,
    /// some shared file comes from no mod and the game's own copy can't be read yet (no keys)
    need_game_files: bool,
    /// pictures from the game for the screens (data URLs): `chest`, `gunsmith`
    art: HashMap<&'static str, String>,
    /// the game's guns, for TUNE IT
    vanilla_guns: Vec<VanillaGun>,
    /// the player's Anthropic API key for the online AI helper, masked
    ai_key: Option<String>,
    /// the model the online AI helper uses
    ai_online_model: &'static str,
    /// the debug switch is on: AI fixes run without the proof check
    debug: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FoundGun {
    base_weapon: String,
    base_name: String,
    hand: bool,
    main_model: String,
    models: Vec<String>,
    parts: String,
    has_stats: bool,
    stats: Option<Stats>,
    base_stats: Option<Stats>,
    notes: Vec<String>,
    /// the mod's own wheel icon, as a data URL
    icon: Option<String>,
    /// the game's wheel icon of the gun it replaces
    base_icon: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ParcelView {
    id: String,
    source: String,
    author: Option<String>,
    file_count: usize,
    /// set when the archive holds several versions and one must be picked
    variants: Vec<String>,
    guns: Vec<FoundGun>,
    suggested_name: String,
    suggested_label: String,
    /// why the stash can't use the mod as it is
    error: Option<String>,
    /// the AI helper may be able to fix it (it has model files)
    can_fix: bool,
    /// the AI helper fixed it: what it changed
    edition: Option<ai::fix::AiEdition>,
    /// the author's permission was already accepted for this mod (or the debug switch is on)
    has_permission: bool,
}

fn is_handgun(weapon: &str) -> bool {
    let w = weapon.to_uppercase();
    w.contains("_REVOLVER_") || w.contains("_PISTOL_")
}

fn file_names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect()
}

/// "2 sights · 3 grips · own textures"
fn parts_summary(models: &[String]) -> String {
    let ydr: Vec<String> = models.iter().map(|m| m.to_lowercase()).filter(|m| m.ends_with(".ydr")).collect();
    let n = |k: &str| ydr.iter().filter(|m| m.contains(k)).count();
    let (sights, grips) = (n("sight"), n("grip"));
    let other = ydr.len().saturating_sub(sights + grips + 1);
    let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    let mut v = vec![];
    if sights > 0 {
        v.push(plural(sights, "sight"));
    }
    if grips > 0 {
        v.push(plural(grips, "grip"));
    }
    if other > 0 {
        v.push(plural(other, "other part"));
    }
    if models.iter().any(|m| m.to_lowercase().ends_with(".ytd")) {
        v.push("own textures".into());
    }
    if v.is_empty() { "just the gun".into() } else { v.join(" · ") }
}

/// A PNG file as a data URL for the screens.
fn png_url(png: &[u8]) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(22 + png.len().div_ceil(3) * 4);
    out.push_str("data:image/png;base64,");
    for c in png.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for (k, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if k <= c.len() { B64[(n >> shift & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn icon_url(path: Option<PathBuf>) -> Option<String> {
    std::fs::read(path?).ok().map(|d| png_url(&d))
}

fn exclude_list() -> Vec<&'static str> {
    let mut v = vec![stash::MOD_FOLDER];
    v.extend(stash::OLD_BUILDS);
    v
}

/// What to tell the player when the game's own files can't be read.
fn game_files_error(e: anyhow::Error) -> anyhow::Error {
    if e.downcast_ref::<vanilla::NeedKeys>().is_some() {
        anyhow!("The app needs to read the game's own weapon files once first. Open the stash and press READ THE GAME'S FILES.")
    } else {
        e
    }
}

/// The active catalogue and weapons texts: other mods' copies (not ours), or the game's own.
fn active_texts(game: &Path, stash_dir: &Path) -> anyhow::Result<(String, String)> {
    let get = |gp: &str| -> anyhow::Result<String> {
        read_text(&vanilla::active_or_game(game, stash_dir, &exclude_list(), gp).map_err(game_files_error)?)
    };
    Ok((get(game_path::CATALOG)?, get(game_path::WEAPONS)?))
}

/// Every active weapons file's text, weapons.ymt first (an update gun's entry is in its pack's file).
fn weapon_texts(game: &Path, copies: Option<&vanilla::Copies>) -> Vec<String> {
    lml::weapon_files(game, &exclude_list(), copies)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| modpkg::weapon_file_text(p))
        .collect()
}

/// A gun's stats from the first weapons file that defines it.
fn stats_in(texts: &[String], weapon: &str) -> Option<stash::Stats> {
    texts.iter().find_map(|t| stash::weapon_stats(t, weapon))
}

fn state_view(a: &App) -> StateView {
    let settings = a.stash.data.settings.clone();
    let game = stash::game_info(settings.game_dir.as_deref());
    let keys = keyread::state(game.dir.as_deref(), &a.stash.dir);
    let (mut sources, mut problems, mut old_builds, mut rebuild_reason, mut weapons_texts) = (vec![], vec![], vec![], None, vec![]);
    let mut need_game_files = false;
    let mut icons: Option<vanilla::Copies> = None;
    if let (true, Some(dir)) = (game.found && game.lml, game.dir.as_deref()) {
        let lml_dir = dir.join("lml");
        let copies = vanilla::copies(dir, &a.stash.dir);
        icons = copies.as_ref().ok().cloned();
        match (lml::read_mods(&lml_dir), lml::active_replacements(&lml_dir, &exclude_list())) {
            (Ok(mods), Ok((active, _))) => {
                for (what, gp) in [
                    ("weapons", game_path::WEAPONS),
                    ("models & attachments", game_path::ARCHETYPES),
                    ("catalogue", game_path::CATALOG),
                ] {
                    match (active.get(gp), &copies) {
                        (Some(p), _) => sources.push(Source { what, from: stash::provider(&lml_dir, &p.file, &mods) }),
                        (None, Ok(c)) if c.get(gp).is_some() => sources.push(Source { what, from: "the game".into() }),
                        _ => need_game_files = true,
                    }
                }
                weapons_texts = weapon_texts(dir, copies.as_ref().ok());
            }
            (Err(e), _) | (_, Err(e)) => problems.push(msg(e)),
        }
        if let Err(e) = &copies
            && e.downcast_ref::<vanilla::NeedKeys>().is_none()
        {
            problems.push(format!("Couldn't read the game's own files: {e:#}"));
        }
        old_builds = stash::enabled_old_builds(dir);
        rebuild_reason = stash::rebuild_reason(&a.stash, dir, VERSION);
    }
    let installed: Vec<String> = a.stash.data.last_install.as_ref().map(|l| l.guns.clone()).unwrap_or_default();
    let guns = a
        .stash
        .data
        .guns
        .iter()
        .map(|g| {
            let base_stats = stats_in(&weapons_texts, &g.base_weapon);
            let stats = if g.has_stats {
                modpkg::weapon_file_text(&a.stash.gun_dir(&g.token).join("weapons.ymt")).and_then(|t| stash::weapon_stats(&t, &g.base_weapon))
            } else {
                base_stats.clone()
            };
            GunView {
                gun: g.clone(),
                base_name: stash::gun_display_name(&g.base_weapon),
                hand: is_handgun(&g.base_weapon),
                parts: parts_summary(&g.models),
                stats,
                base_stats,
                installed: installed.contains(&g.token),
                icon: icon_url(a.stash.gun_icon(&g.token).or_else(|| icons.as_ref()?.icon(&g.base_weapon))),
            }
        })
        .collect();
    let stash_dir = a.stash.dir.to_string_lossy().into_owned();
    let vanilla_guns = stash::KNOWN_GUNS
        .iter()
        .filter(|(w, _)| *w != "WEAPON_BOW")
        .map(|&(weapon, name)| VanillaGun { weapon, name, hand: is_handgun(weapon) })
        .collect();
    let art = [("chest", "blip_chest"), ("gunsmith", "blip_shop_gunsmith")]
        .into_iter()
        .filter_map(|(k, name)| Some((k, icon_url(icons.as_ref()?.icon(name))?)))
        .collect();
    StateView { version: VERSION, game, guns, settings, rebuild_reason, sources, old_builds, problems, stash_dir, keys, need_game_files, art, vanilla_guns,
        ai_key: ai::load_key(&a.stash.dir).map(|k| ai::masked(&k)), ai_online_model: ai::claude::MODEL_NAME, debug: a.debug.is_some() }
}

// ------------------------------------------------------------------------------------------ commands

#[tauri::command]
async fn get_state(app: AppHandle) -> Result<StateView, String> {
    blocking(move || Ok(state_view(&lock(&app)))).await
}

/// "Mod Name-1234-1-0-1700000000.zip" -> "Mod Name"
fn clean_source_name(source: &str) -> String {
    let stem = Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = Regex::new(r"(-\d+)+$").unwrap().replace(&stem, "").replace('_', " ");
    stem.trim().to_owned()
}


#[tauri::command]
async fn import_mod(app: AppHandle, path: String, variant: Option<String>, parcel: Option<String>) -> Result<ParcelView, String> {
    blocking(move || import_blocking(&app, &path, variant.as_deref(), parcel.as_deref())).await
}

fn import_blocking(app: &AppHandle, path: &str, variant: Option<&str>, existing: Option<&str>) -> anyhow::Result<ParcelView> {
    let (stash_dir, game) = {
        let a = lock(app);
        (a.stash.dir.clone(), a.stash.data.settings.game_dir.clone())
    };
    let game = game
        .filter(|d| d.join("RDR2.exe").is_file())
        .ok_or_else(|| anyhow!("Set your Red Dead Redemption 2 folder in Settings first."))?;
    let reuse = existing.and_then(|id| lock(app).parcels.remove(id).map(|p| (id.to_owned(), p)));
    let (id, source, root, unpacked, permission) = match reuse {
        Some((id, p)) => {
            if let Some((d, _)) = &p.edition {
                let _ = std::fs::remove_dir_all(d);
            }
            (id, p.source, p.root, p.unpacked, p.permission)
        }
        None => {
            let p = PathBuf::from(path);
            let source = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_owned());
            let id = format!("p{}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if p.is_dir() {
                (id, source, p, false, None)
            } else if modpkg::archive_kind(&p).is_some() {
                let dest = stash_dir.join("incoming").join(&id);
                modpkg::unpack(&p, &dest)?;
                (id, source, dest, true, None)
            } else if ["zip", "7z", "rar"].contains(&ext.as_str()) {
                bail!("{source} isn't a readable .{ext} archive. Download it again, or unpack it and drop the folder here.");
            } else {
                bail!("That isn't a weapon mod. Drop a .zip, .7z or .rar file, or a folder.");
            }
        }
    };
    let result = (|| {
        let scan = modpkg::scan_dir(&root)?;
        let (catalog, weapons) = active_texts(&game, &stash_dir)?;
        let (detected, error) = match modpkg::detect(&scan, &catalog, variant.map(Path::new)) {
            Ok(d) => (d, None),
            Err(_) if variant.is_none() && !scan.duplicates.is_empty() => (vec![], None),
            // kept open: the AI helper may be able to fix it
            Err(e) if !scan.models.is_empty() => (vec![], Some(format!("{e:#}"))),
            Err(e) => return Err(e),
        };
        let mut view = parcel_view(&id, &source, &scan, &detected, &game, &stash_dir, weapons);
        view.can_fix = error.is_some();
        view.error = error.clone();
        view.has_permission = permission.is_some() || lock(app).debug.is_some();
        Ok((view, detected, error))
    })();
    match result {
        Ok((view, detected, error)) => {
            lock(app).parcels.insert(id, Parcel { source, root, unpacked, detected, error, edition: None, permission });
            Ok(view)
        }
        Err(e) => {
            if unpacked {
                let _ = std::fs::remove_dir_all(&root);
            }
            Err(e)
        }
    }
}

/// What the review screen shows about a mod.
fn parcel_view(id: &str, source: &str, scan: &modpkg::ModScan, detected: &[Detected], game: &Path, stash_dir: &Path, weapons: String) -> ParcelView {
    let variants = if detected.is_empty() {
        modpkg::variant_dirs(scan).iter().map(|d| d.to_string_lossy().replace('\\', "/")).collect()
    } else {
        vec![]
    };
    let copies = vanilla::copies(game, stash_dir).ok();
    let mut all_weapons = vec![weapons];
    all_weapons.extend(weapon_texts(game, copies.as_ref()).into_iter().skip(1));
    let guns = detected
        .iter()
        .map(|d| {
            let models = file_names(&d.models);
            let stats = d.mod_weapons.as_ref().and_then(|w| modpkg::weapon_file_text(w)).and_then(|t| stash::weapon_stats(&t, &d.base_weapon));
            FoundGun {
                base_weapon: d.base_weapon.clone(),
                base_name: stash::gun_display_name(&d.base_weapon),
                hand: is_handgun(&d.base_weapon),
                main_model: d.main_model.clone(),
                parts: parts_summary(&models),
                models,
                has_stats: d.mod_weapons.is_some(),
                stats,
                base_stats: stats_in(&all_weapons, &d.base_weapon),
                notes: d.notes.clone(),
                icon: d.icon.as_deref().and_then(|y| modpkg::mod_icon(y, &d.base_weapon)).map(|p| png_url(&p)),
                base_icon: icon_url(copies.as_ref().and_then(|c| c.icon(&d.base_weapon))),
            }
        })
        .collect();
    let name = modpkg::install_xml_field(scan, "Name").unwrap_or_else(|| clean_source_name(source));
    ParcelView {
        id: id.to_owned(),
        source: source.to_owned(),
        author: modpkg::install_xml_field(scan, "Author"),
        file_count: scan.file_count,
        variants,
        guns,
        suggested_label: name.clone(),
        suggested_name: name,
        error: None,
        can_fix: false,
        edition: None,
        has_permission: false,
    }
}

fn drop_parcel(p: Parcel) {
    if p.unpacked {
        let _ = std::fs::remove_dir_all(&p.root);
    }
    if let Some((d, _)) = &p.edition {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[tauri::command]
fn discard_parcel(app: AppHandle, id: String) {
    let p = lock(&app).parcels.remove(&id);
    if let Some(p) = p {
        drop_parcel(p);
    }
}

#[tauri::command]
async fn add_gun(
    app: AppHandle,
    parcel: String,
    index: usize,
    name: String,
    label: String,
    description: String,
    tune: Option<Tune>,
) -> Result<String, String> {
    blocking(move || {
        let mut a = lock(&app);
        let game = a.stash.data.settings.game_dir.clone().ok_or_else(|| anyhow!("Set your game folder in Settings first."))?;
        let p = a.parcels.get(&parcel).ok_or_else(|| anyhow!("That mod is no longer open; drop it again."))?;
        let det = p.detected.get(index).cloned().ok_or_else(|| anyhow!("Pick one of the guns this mod changes."))?;
        let source = p.source.clone();
        let edition = p.edition.as_ref().map(|(_, e)| e.clone());
        let name = if name.trim().is_empty() { label.clone() } else { name };
        let label = if label.trim().is_empty() { name.clone() } else { label };
        if label.trim().is_empty() {
            bail!("Give the gun a name.");
        }
        let base = modpkg::token_from_name(&label).or_else(|_| modpkg::token_from_name(&name))?;
        let stash_dir = a.stash.dir.clone();
        let (catalog, weapons) = active_texts(&game, &stash_dir)?;
        let texts = [catalog.as_str(), weapons.as_str()];
        let mut token = base.clone();
        for n in 2.. {
            let in_stash = a.stash.gun(&token).is_some();
            match modpkg::token_problem(&token, &det.tokens(), &texts) {
                None if !in_stash => break,
                Some(TokenProblem::TooCloseToBase) => {
                    bail!("\"{}\" is too close to the original gun's name; pick a different name.", label.trim())
                }
                _ if n > 30 => bail!("Pick a different name; that one is taken."),
                _ => token = format!("{}{n}", base.chars().take(14).collect::<String>()),
            }
        }
        a.stash.add_gun(&det, &name, &label, &description, &token, &source, tune.unwrap_or_default(), edition)?;
        if let Some(p) = a.parcels.remove(&parcel) {
            drop_parcel(p);
        }
        Ok(token)
    })
    .await
}

#[tauri::command]
async fn install(app: AppHandle) -> Result<Outcome, String> {
    blocking(move || {
        let mut a = lock(&app);
        let game = a.stash.data.settings.game_dir.clone().ok_or_else(|| anyhow!("Set your game folder in Settings first."))?;
        if stash::game_running() {
            bail!("Red Dead Redemption 2 is running. Close it first; the game reads these files when it starts.");
        }
        stash::install(&mut a.stash, &game, VERSION, |s| {
            let _ = app.emit("install-step", s);
        })
    })
    .await
}

#[tauri::command]
fn set_enabled(app: AppHandle, token: String, enabled: bool) -> Result<(), String> {
    lock(&app).stash.set_enabled(&token, enabled).map_err(msg)
}

#[tauri::command]
fn remove_gun(app: AppHandle, token: String) -> Result<(), String> {
    lock(&app).stash.remove_gun(&token).map_err(msg)
}

#[tauri::command]
fn update_gun(app: AppHandle, token: String, name: String, label: String, description: String, tune: Option<Tune>) -> Result<(), String> {
    let mut a = lock(&app);
    if let Some(t) = tune {
        a.stash.set_tune(&token, t).map_err(msg)?;
    }
    let g = a.stash.data.guns.iter_mut().find(|g| g.token == token).ok_or("That gun is gone.")?;
    if label.trim().is_empty() {
        return Err("Give the gun a name.".into());
    }
    let changed = g.label != label.trim();
    g.name = name.trim().to_owned();
    g.label = label.trim().to_owned();
    g.description = description.trim().to_owned();
    if changed {
        a.stash.data.dirty = true; // the in-game name lives in the installed files
    }
    a.stash.save().map_err(msg)
}

/// Ask the AI helper about a parcel: names for its guns, or which version to pick.
#[tauri::command]
async fn ai_advice(app: AppHandle, parcel: String) -> Result<ai::Advice, String> {
    blocking(move || {
        let (root, source, detected, settings, key) = {
            let a = lock(&app);
            let p = a.parcels.get(&parcel).ok_or_else(|| anyhow!("That mod isn't open any more. Drop it again."))?;
            (p.dir().to_path_buf(), p.source.clone(), p.detected.clone(), a.stash.data.settings.clone(), ai::load_key(&a.stash.dir))
        };
        let scan = modpkg::scan_dir(&root)?;
        let variants: Vec<String> = if detected.is_empty() {
            modpkg::variant_dirs(&scan).iter().map(|d| d.to_string_lossy().replace('\\', "/")).collect()
        } else {
            vec![]
        };
        let facts = ai::ModFacts::new(&scan, &source, &detected, &variants);
        ai::advise(&helper(&settings, key)?, &facts)
    })
    .await
}

/// The AI helper picked in Settings.
fn helper(settings: &Settings, key: Option<String>) -> anyhow::Result<ai::Helper> {
    Ok(match settings.ai_mode.as_str() {
        "local" => ai::Helper::Local { model: settings.ollama_model.clone() },
        "hosted" => ai::Helper::Online { key: key.ok_or_else(|| anyhow!("Add your Anthropic API key in Settings first."))? },
        _ => bail!("The AI helper is off. Turn it on in Settings."),
    })
}

/// How far an AI fix is, for the screen.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FixStep {
    parcel: String,
    text: String,
    /// the author's permission is accepted, or the debug switch is on
    permitted: bool,
}

/// What an AI fix gave: the helper's verdict on the author's permission (none when it was accepted
/// before or the debug switch is on) and, once the permission is accepted, the fixed mod.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FixView {
    verdict: Option<ai::proof::Verdict>,
    parcel: Option<ParcelView>,
}

/// Let the AI helper fix a mod the stash can't use. `confirmed`: the player ticked that they have
/// the author's permission; `proof_path` (a picture) or `proof_text` (the author's message) shows
/// it.
#[tauri::command]
async fn ai_fix(app: AppHandle, parcel: String, confirmed: bool, proof_path: Option<String>, proof_text: Option<String>) -> Result<FixView, String> {
    blocking(move || fix_blocking(&app, &parcel, confirmed, proof_path.as_deref(), proof_text.as_deref())).await
}

fn fix_blocking(app: &AppHandle, id: &str, confirmed: bool, proof_path: Option<&str>, proof_text: Option<&str>) -> anyhow::Result<FixView> {
    if !confirmed {
        bail!("Tick the box first: the AI may change a mod only with its author's permission.");
    }
    let (root, source, error, permission, settings, key, stash_dir) = {
        let a = lock(app);
        let p = a.parcels.get(id).ok_or_else(|| anyhow!("That mod isn't open any more. Drop it again."))?;
        let error = p.error.clone().ok_or_else(|| anyhow!("The stash can use this mod as it is."))?;
        let permission = p.permission.clone().or_else(|| a.debug.as_ref().map(|g| g.permission()));
        (p.root.clone(), p.source.clone(), error, permission, a.stash.data.settings.clone(), ai::load_key(&a.stash.dir), a.stash.dir.clone())
    };
    let game = settings
        .game_dir
        .clone()
        .filter(|d| d.join("RDR2.exe").is_file())
        .ok_or_else(|| anyhow!("Set your Red Dead Redemption 2 folder in Settings first."))?;
    let helper = helper(&settings, key)?;
    let step = |text: String, permitted: bool| {
        let _ = app.emit("ai-fix-step", FixStep { parcel: id.to_owned(), text, permitted });
    };
    let (verdict, permission) = match permission {
        Some(p) => (None, p),
        None => {
            let proof = ai::proof::Proof {
                image: proof_path.filter(|p| !p.trim().is_empty()).map(|p| ai::proof::read_image(Path::new(p))).transpose()?,
                text: proof_text.map(str::to_owned),
            };
            step("CHECKING THE AUTHOR'S PERMISSION…".into(), false);
            let names = ai::proof::ModNames::new(&modpkg::scan_dir(&root)?, &source);
            let (verdict, permission) = ai::proof::check(&helper, &proof, &names, &stash_dir)?;
            let Some(permission) = permission else {
                return Ok(FixView { verdict: Some(verdict), parcel: None });
            };
            if let Some(p) = lock(app).parcels.get_mut(id) {
                p.permission = Some(permission.clone());
            }
            (Some(verdict), permission)
        }
    };
    let (catalog, weapons) = active_texts(&game, &stash_dir)?;
    let edition_dir = stash_dir.join("incoming").join(format!("{id}-ai"));
    let _ = std::fs::remove_dir_all(&edition_dir);
    let local = matches!(helper, ai::Helper::Local { .. });
    let schema = ai::fix::schema();
    let mut round = 0;
    let mut ask = |q: &str| {
        round += 1;
        step(format!("THE AI IS WORKING ON THE MOD (TRY {round} OF {})…", ai::fix::ROUNDS), true);
        ai::ask(&helper, ai::fix::SYSTEM, &[ai::Part::Text(q.to_owned())], &schema, "medium", ai::fix::LOCAL_CONTEXT)
    };
    let out = ai::fix::fix(&mut ask, local, &root, &edition_dir, &source, &catalog, &error, &permission)?;
    let mut view = parcel_view(id, &source, &modpkg::scan_dir(&out.root)?, &out.detected, &game, &stash_dir, weapons);
    view.edition = Some(out.edition.clone());
    view.has_permission = true;
    let mut a = lock(app);
    let Some(p) = a.parcels.get_mut(id) else {
        let _ = std::fs::remove_dir_all(&out.root);
        bail!("That mod was closed while the AI worked on it.");
    };
    p.detected = out.detected;
    p.error = None;
    p.edition = Some((out.root, out.edition));
    Ok(FixView { verdict, parcel: Some(view) })
}

/// The developer's debug switch: AI fixes run without the proof check, for testing. Only builds
/// made with the developer's password file have one.
#[tauri::command]
async fn debug_unlock(app: AppHandle, password: String) -> Result<(), String> {
    blocking(move || {
        if lock(&app).debug_misses >= 5 {
            bail!("Too many wrong passwords. Close the app and open it again to try again.");
        }
        // the password is checked with 600 000 rounds of PBKDF2: a moment's work, off the UI thread
        match jws_core::debug::unlock(&password) {
            Ok(g) => {
                lock(&app).debug = Some(g);
                Ok(())
            }
            Err(e) => {
                lock(&app).debug_misses += 1;
                Err(e)
            }
        }
    })
    .await
}

#[tauri::command]
fn debug_lock(app: AppHandle) {
    lock(&app).debug = None;
}

/// The models Ollama has on this PC.
#[tauri::command]
async fn ai_models() -> Result<Vec<String>, String> {
    blocking(ai::ollama::models).await
}

#[tauri::command]
fn save_ai_key(app: AppHandle, key: String) -> Result<(), String> {
    let a = lock(&app);
    ai::save_key(&a.stash.dir, &key).map_err(msg)
}

#[tauri::command]
fn forget_ai_key(app: AppHandle) -> Result<(), String> {
    let a = lock(&app);
    ai::forget_key(&a.stash.dir).map_err(msg)
}

/// Check the saved key with Anthropic (free: it only looks up the model).
#[tauri::command]
async fn check_ai_key(app: AppHandle) -> Result<String, String> {
    let key = ai::load_key(&lock(&app).stash.dir);
    blocking(move || ai::claude::check_key(&key.ok_or_else(|| anyhow!("No key saved."))?)).await
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let mut a = lock(&app);
    let game_dir = a.stash.data.settings.game_dir.clone();
    a.stash.data.settings = Settings { game_dir, ..settings };
    a.stash.save().map_err(msg)
}

#[tauri::command]
fn set_game_dir(app: AppHandle, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.join("RDR2.exe").is_file() {
        return Err("That folder doesn't have RDR2.exe in it. Pick the folder Red Dead Redemption 2 is installed in.".into());
    }
    let mut a = lock(&app);
    a.stash.data.settings.game_dir = Some(p);
    a.stash.save().map_err(msg)
}

#[tauri::command]
fn find_game_dir(app: AppHandle) -> Option<String> {
    let found = stash::find_game()?;
    let mut a = lock(&app);
    a.stash.data.settings.game_dir = Some(found.clone());
    a.stash.save().ok()?;
    Some(found.to_string_lossy().into_owned())
}

#[tauri::command]
fn launch_game(app: AppHandle) -> Result<(), String> {
    let dir = lock(&app).stash.data.settings.game_dir.clone();
    let info = stash::game_info(dir.as_deref());
    if info.running {
        return Err("The game is already running.".into());
    }
    match (info.steam, info.dir) {
        (true, _) => app.opener().open_url(format!("steam://rungameid/{STEAM_APP_ID}"), None::<&str>).map_err(|e| e.to_string()),
        (false, Some(d)) => std::process::Command::new(d.join("PlayRDR2.exe")).current_dir(&d).spawn().map(|_| ()).map_err(|e| e.to_string()),
        _ => Err("Set your game folder in Settings first.".into()),
    }
}

fn game_and_stash(app: &AppHandle) -> anyhow::Result<(PathBuf, PathBuf)> {
    let a = lock(app);
    let game = a.stash.data.settings.game_dir.clone().ok_or_else(|| anyhow!("Set your game folder in Settings first."))?;
    Ok((game, a.stash.dir.clone()))
}

/// Get ready to read the game's keys: the player then starts the game once.
#[tauri::command]
async fn keys_start(app: AppHandle) -> Result<(), String> {
    blocking(move || {
        let (game, dir) = game_and_stash(&app)?;
        if stash::game_running() {
            bail!("Red Dead Redemption 2 is running. Close it, then start it again from here: the reader only looks while the game starts.");
        }
        keyread::start(&game, &dir)
    })
    .await
}

/// What the reader found so far; once it's enough, the keys are kept and the game's files read.
#[tauri::command]
async fn keys_check(app: AppHandle) -> Result<keyread::Progress, String> {
    blocking(move || {
        let (game, dir) = game_and_stash(&app)?;
        let p = keyread::check(&game, &dir)?;
        if p.done {
            vanilla::copies(&game, &dir)?;
        }
        Ok(p)
    })
    .await
}

/// Stop waiting and take the reader out of the game folder (it goes once the game is closed).
#[tauri::command]
async fn keys_cancel(app: AppHandle) -> Result<bool, String> {
    blocking(move || {
        let (game, _) = game_and_stash(&app)?;
        keyread::cancel(&game)
    })
    .await
}

/// Development builds only: run JavaScript in the window from a file, so scripts can drive the UI
/// where synthetic input can't reach it (GNOME on Wayland). Start with JWS_DEV_BRIDGE=<file>.
#[cfg(debug_assertions)]
fn dev_bridge(app: &AppHandle) {
    let Some(path) = std::env::var_os("JWS_DEV_BRIDGE").map(PathBuf::from) else { return };
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let Ok(js) = std::fs::read_to_string(&path) else { continue };
        let _ = std::fs::remove_file(&path);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.eval(&js);
        }
    });
}

#[cfg(not(debug_assertions))]
fn dev_bridge(_: &AppHandle) {}

fn main() {
    // WebKitGTK's DMA-BUF renderer shows a blank window on some NVIDIA + Wayland setups
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: still single-threaded here, before Tauri starts
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let mut stash = Stash::open(&dir)?;
            let _ = std::fs::remove_dir_all(dir.join("incoming")); // mods dropped but never added
            if stash.data.settings.game_dir.as_ref().is_none_or(|d| !d.join("RDR2.exe").is_file())
                && let Some(g) = stash::find_game() {
                    stash.data.settings.game_dir = Some(g);
                    stash.save()?;
                }
            // the key reader stays in the game folder until the game is closed: tidy up after it
            if let Some(game) = stash.data.settings.game_dir.clone()
                && vanilla::keys_file(&stash.dir).is_file()
            {
                std::thread::spawn(move || {
                    let _ = keyread::cleanup(&game);
                });
            }
            app.manage(Mutex::new(App { stash, parcels: HashMap::new(), debug: None, debug_misses: 0 }));
            if let Some(w) = app.get_webview_window("main") {
                lighten(&w);
            }
            dev_bridge(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            ai_advice,
            ai_fix,
            debug_unlock,
            debug_lock,
            ai_models,
            save_ai_key,
            forget_ai_key,
            check_ai_key,
            import_mod,
            discard_parcel,
            add_gun,
            install,
            set_enabled,
            remove_gun,
            update_gun,
            save_settings,
            set_game_dir,
            find_game_dir,
            launch_game,
            keys_start,
            keys_check,
            keys_cancel
        ])
        .run(tauri::generate_context!())
        .expect("error while running John's Weapon Stash");
}

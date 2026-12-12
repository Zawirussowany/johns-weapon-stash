//! Reading a dropped weapon mod: unpack it safely, list what's inside, and work out which gun it
//! replaces (the "base" gun) from its main model, which the game's catalogue links to a weapon.

use crate::lml::base_token_of;
use crate::xml;
use crate::text::read_text;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_FILES: usize = 20_000;
const MAX_UNPACKED: u64 = 4 << 30; // 4 GiB

/// The kinds of archive a mod can come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZip,
    Rar,
}

/// What kind of archive `path` is, by its first bytes (mods are sometimes misnamed).
pub fn archive_kind(path: &Path) -> Option<ArchiveKind> {
    let mut head = [0u8; 8];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Some(ArchiveKind::Zip)
    } else if head.starts_with(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]) {
        Some(ArchiveKind::SevenZip)
    } else if head.starts_with(b"Rar!\x1A\x07") {
        Some(ArchiveKind::Rar)
    } else {
        None
    }
}

/// A path from an archive as a relative path inside the destination, or `None` if it would leave it
/// (absolute, a drive letter, or `..`).
fn enclosed(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return None,
            p if p.contains(':') => return None,
            p => out.push(p),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Counts files and bytes while unpacking, and stops at the limits.
struct Budget<'a> {
    archive: &'a Path,
    files: usize,
    bytes: u64,
}

impl Budget<'_> {
    fn take(&mut self, size: u64) -> Result<()> {
        self.files += 1;
        self.bytes += size;
        if self.files > MAX_FILES {
            bail!("{} has too many files for a weapon mod", self.archive.display());
        }
        if self.bytes > MAX_UNPACKED {
            bail!("{} unpacks to more than 4 GiB", self.archive.display());
        }
        Ok(())
    }
}

fn create_for(out: &Path) -> Result<std::fs::File> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))
}

/// Unpack a .zip, .7z or .rar into `dest` (which must not exist), refusing paths that escape it.
/// Returns the number of files.
pub fn unpack(archive: &Path, dest: &Path) -> Result<usize> {
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    let kind = archive_kind(archive).with_context(|| format!("{} isn't a .zip, .7z or .rar archive", archive.display()))?;
    let r = match kind {
        ArchiveKind::Zip => unzip(archive, dest),
        ArchiveKind::SevenZip => un7z(archive, dest),
        ArchiveKind::Rar => unrar(archive, dest),
    };
    if r.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    r
}

/// Unpack a .zip into `dest` (which must not exist), refusing paths that escape it.
pub fn unzip(zip_path: &Path, dest: &Path) -> Result<usize> {
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    let f = std::fs::File::open(zip_path).with_context(|| format!("opening {}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(f).with_context(|| format!("{} is not a readable .zip", zip_path.display()))?;
    if zip.len() > MAX_FILES {
        bail!("{} has {} entries; that's too many for a weapon mod", zip_path.display(), zip.len());
    }
    let mut budget = Budget { archive: zip_path, files: 0, bytes: 0 };
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else { continue }; // absolute or ../ paths
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        budget.take(entry.size())?;
        let mut w = create_for(&out)?;
        // never trust the size in the header: copy at most what it promised
        let size = entry.size();
        let copied = std::io::copy(&mut (&mut entry).take(size), &mut w)?;
        if copied != size {
            bail!("{} is damaged ({})", zip_path.display(), rel.display());
        }
    }
    Ok(budget.files)
}

fn un7z(path: &Path, dest: &Path) -> Result<usize> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let mut r = ArchiveReader::open(path, Password::empty()).map_err(|e| match e {
        Error::PasswordRequired => anyhow::anyhow!("{} is password-protected", path.display()),
        e => anyhow::anyhow!("{} is not a readable .7z ({e})", path.display()),
    })?;
    if r.archive().files.len() > MAX_FILES {
        bail!("{} has {} entries; that's too many for a weapon mod", path.display(), r.archive().files.len());
    }
    std::fs::create_dir_all(dest)?;
    let mut budget = Budget { archive: path, files: 0, bytes: 0 };
    let mut failure: Option<anyhow::Error> = None;
    let res = r.for_each_entries(|entry, data| {
        let step = (|| -> Result<()> {
            let Some(rel) = enclosed(entry.name()) else { return Ok(()) };
            let out = dest.join(&rel);
            if entry.is_directory() {
                std::fs::create_dir_all(&out)?;
                return Ok(());
            }
            budget.take(entry.size())?;
            let mut w = create_for(&out)?;
            let copied = std::io::copy(&mut data.take(entry.size()), &mut w)?;
            if copied != entry.size() {
                bail!("{} is damaged ({})", path.display(), rel.display());
            }
            Ok(())
        })();
        match step {
            Ok(()) => Ok(true),
            Err(e) => {
                failure = Some(e);
                Err(Error::Other("stopped".into()))
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    res.map_err(|e| anyhow::anyhow!("{} is damaged or uses an unsupported method ({e})", path.display()))?;
    Ok(budget.files)
}

fn unrar(path: &Path, dest: &Path) -> Result<usize> {
    let open = unrar::Archive::new(path)
        .open_for_processing()
        .map_err(|e| anyhow::anyhow!("{} is not a readable .rar ({e})", path.display()))?;
    std::fs::create_dir_all(dest)?;
    let mut budget = Budget { archive: path, files: 0, bytes: 0 };
    let mut cursor = open;
    while let Some(header) = cursor.read_header().map_err(|e| anyhow::anyhow!("{} is damaged ({e})", path.display()))? {
        let entry = header.entry();
        if entry.is_encrypted() {
            bail!("{} is password-protected", path.display());
        }
        let rel = enclosed(&entry.filename.to_string_lossy());
        cursor = match rel {
            Some(rel) if entry.is_file() => {
                budget.take(entry.unpacked_size)?;
                let (data, next) = header.read().map_err(|e| anyhow::anyhow!("{} is damaged ({e})", path.display()))?;
                let mut w = create_for(&dest.join(&rel))?;
                w.write_all(&data)?;
                next
            }
            Some(rel) => {
                std::fs::create_dir_all(dest.join(rel))?;
                header.skip()?
            }
            None => header.skip()?,
        };
    }
    Ok(budget.files)
}

/// What a mod folder contains.
#[derive(Debug, Clone, Default)]
pub struct ModScan {
    pub root: PathBuf,
    /// weapon info files: weapons.ymt, or an update gun's own file (`weapon_revolver_navy.ymt`)
    pub weapons_files: Vec<PathBuf>,
    /// .ydr / .ytd / .yft files
    pub models: Vec<PathBuf>,
    pub install_xml: Option<PathBuf>,
    /// the first readme-like text file, for the AI helper
    pub readme: Option<String>,
    pub file_count: usize,
    /// model file names found in more than one folder: the archive holds several versions
    pub duplicates: BTreeMap<String, Vec<PathBuf>>,
    /// script plugins (.asi, .dll) the mod ships: a sign it's a scripted gun, not a model swap
    pub scripts: Vec<String>,
}

pub fn scan_dir(root: &Path) -> Result<ModScan> {
    let mut s = ModScan { root: root.to_path_buf(), ..Default::default() };
    let mut seen: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let walker = walkdir::WalkDir::new(root).sort_by_file_name().into_iter();
    // the AI fix's record in a fixed copy isn't part of the mod
    for e in walker.filter_map(|e| e.ok()).filter(|e| e.file_type().is_file() && e.file_name() != crate::ai::fix::MARKER) {
        s.file_count += 1;
        let p = e.path().to_path_buf();
        let name = e.file_name().to_string_lossy().to_lowercase();
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "ymt" && name.starts_with("weapon") {
            if weapon_file_text(&p).is_some_and(|t| t.contains("CWeaponInfo")) {
                s.weapons_files.push(p);
            }
        } else if matches!(ext.as_str(), "ydr" | "ytd" | "yft") {
            seen.entry(name).or_default().push(p.clone());
            s.models.push(p);
        } else if name == "install.xml" {
            s.install_xml.get_or_insert(p);
        } else if matches!(ext.as_str(), "asi" | "dll") {
            s.scripts.push(e.file_name().to_string_lossy().into_owned());
        } else if s.readme.is_none() && (matches!(ext.as_str(), "txt" | "md") || name.starts_with("readme"))
            && e.metadata().is_ok_and(|m| m.len() < 64 * 1024) {
                s.readme = read_text(&p).ok();
            }
    }
    s.duplicates = seen.into_iter().filter(|(_, v)| v.len() > 1).collect();
    Ok(s)
}

/// A weapon info file's text: XML as it is, a binary (PSO) one converted (names stay hashes, which is
/// enough to find a gun by its name's hash).
pub fn weapon_file_text(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    if meta.len() > 64 << 20 {
        return None;
    }
    let d = std::fs::read(p).ok()?;
    if crate::rdr2::meta::is_pso(&d) {
        crate::rdr2::meta::pso_to_xml(&d, None, &mut crate::rdr2::meta::Names::new()).ok()
    } else {
        Some(crate::text::decode(&d))
    }
}

/// A field of the mod's install.xml (`Name`, `Author`, …), if it has one.
pub fn install_xml_field(scan: &ModScan, tag: &str) -> Option<String> {
    let t = read_text(scan.install_xml.as_ref()?).ok()?;
    let re = Regex::new(&format!(r"(?s)<{}>(.*?)</{}>", regex::escape(tag), regex::escape(tag))).ok()?;
    let v = re.captures(&t)?[1].trim().to_owned();
    (!v.is_empty()).then_some(v)
}

/// Folders that hold one version each, when the archive ships several.
pub fn variant_dirs(scan: &ModScan) -> Vec<PathBuf> {
    let dirs: BTreeSet<PathBuf> = scan
        .duplicates
        .values()
        .flatten()
        .filter_map(|p| p.parent().and_then(|d| d.strip_prefix(&scan.root).ok()).map(Path::to_path_buf))
        .collect();
    dirs.into_iter().collect()
}

/// One gun the mod replaces.
#[derive(Debug, Clone)]
pub struct Detected {
    /// e.g. `WEAPON_RIFLE_SPRINGFIELD`
    pub base_weapon: String,
    /// e.g. `springfield`
    pub base_token: String,
    /// other family names of the base gun's models (`pumpaction` for the Varmint Rifle)
    pub extra_tokens: Vec<String>,
    /// e.g. `w_rifle_springfield01`
    pub main_model: String,
    /// the mod's weapon info file if it changes the gun's stats
    pub mod_weapons: Option<PathBuf>,
    /// the mod's model and texture files for this gun
    pub models: Vec<PathBuf>,
    /// the mod's wheel icon dictionary, when it has an icon for this gun
    pub icon: Option<PathBuf>,
    pub notes: Vec<String>,
}

impl Detected {
    /// The base gun's family names: its own, then its models' when they differ.
    pub fn tokens(&self) -> Vec<&str> {
        std::iter::once(self.base_token.as_str()).chain(self.extra_tokens.iter().map(String::as_str)).collect()
    }
}

/// The mod's wheel icon for `weapon` from its copy of the game's icon dictionary, as a PNG cropped
/// to the gun.
pub fn mod_icon(ytd: &Path, weapon: &str) -> Option<Vec<u8>> {
    let y = crate::rdr2::ytd::Ytd::parse(&std::fs::read(ytd).ok()?).ok()?;
    y.png_trimmed(y.get(weapon)?).ok()
}

static MAIN_MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^w_([a-z0-9]+)_([a-z0-9]+?)([0-9]*)$").unwrap());
static PART_MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(w_[a-z0-9]+_[a-z0-9]+?[0-9]{2})_[a-z0-9_]+$").unwrap());

/// (weapon item key, its model as written: a name or a hash) for every weapon in the catalogue.
/// Keys written as hashes are named when they're one of the game's guns.
pub fn catalog_weapon_models(catalog: &str) -> Vec<(String, String)> {
    let Ok(items) = crate::recipe::catalog_items(catalog) else { return vec![] };
    items
        .into_iter()
        .filter_map(|it| {
            let raw = xml::attr(catalog, it, "key")?;
            let key = if raw.starts_with("0x") {
                let h = xml::value_hash(raw);
                crate::stash::KNOWN_GUNS.iter().find(|(w, _)| crate::hash::joaat(w) == h)?.0.to_owned()
            } else {
                raw.to_owned()
            };
            if !key.starts_with("WEAPON_") {
                return None;
            }
            let model = xml::child_text_h(catalog, it, "model").ok().flatten()?;
            Some((key, model.to_owned()))
        })
        .collect()
}

/// The game's gun a main model belongs to by its name alone (`w_revolver_navy01` ->
/// `WEAPON_REVOLVER_NAVY`), for the guns from Red Dead Online that a game without a catalogue mod
/// has no catalogue item for.
fn known_gun_for_model(stem: &str) -> Option<String> {
    let m = MAIN_MODEL_RE.captures(stem)?;
    let (class, family) = (&m[1], format!("{}{}", &m[2], &m[3]));
    crate::stash::KNOWN_GUNS
        .iter()
        .map(|(w, _)| *w)
        .find(|w| {
            let mut p = w.splitn(3, '_').skip(1);
            let (Some(c), Some(f)) = (p.next(), p.next()) else { return false };
            c.eq_ignore_ascii_case(class) && family.strip_prefix(&f.to_lowercase()).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()) && n.len() <= 2)
        })
        .map(str::to_owned)
}

/// Which guns the mod replaces. `variant` limits the models to one folder when the archive ships
/// several versions of the same files.
///
/// A gun is found by its main model (`w_rifle_springfield01`), which the catalogue links to a weapon
/// (by name, or by hash in the game's own catalogue). Mods that ship no main model but its textures
/// and parts (`w_revolver_doubleaction01.ytd`, `…_barrel01.ydr`) are found by those names.
pub fn detect(scan: &ModScan, catalog: &str, variant: Option<&Path>) -> Result<Vec<Detected>> {
    let models: Vec<&PathBuf> = match variant {
        Some(v) => {
            let dir = scan.root.join(v);
            scan.models.iter().filter(|p| p.starts_with(&dir)).collect()
        }
        None => {
            if !scan.duplicates.is_empty() {
                let dirs: Vec<String> = variant_dirs(scan).iter().map(|d| d.display().to_string()).collect();
                bail!("this archive holds several versions of the same files; pick one of: {}", dirs.join(", "));
            }
            scan.models.iter().collect()
        }
    };
    if models.is_empty() {
        bail!("no models (.ydr/.ytd/.yft) in this mod, so there's no gun to add");
    }
    let weapons = catalog_weapon_models(catalog);
    let lower_name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let is_drawable = |p: &PathBuf| !lower_name(p).ends_with(".ytd");
    // main model names: the drawables' own first, then those the textures and parts are named after
    let mut cands: Vec<String> = vec![];
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    for pass in [true, false] {
        for p in models.iter().filter(|p| is_drawable(p) == pass) {
            let Some(stem) = crate::recipe::model_stem(&lower_name(p)) else { continue };
            let main = if MAIN_MODEL_RE.is_match(&stem) {
                if pass {
                    drawn.insert(stem.clone());
                }
                stem
            } else if let Some(c) = PART_MODEL_RE.captures(&stem) {
                c[1].to_owned()
            } else {
                continue;
            };
            if !cands.contains(&main) {
                cands.push(main);
            }
        }
    }
    // drawables named as main models come first
    cands.sort_by_key(|c| !drawn.contains(c));
    let mut found: Vec<Detected> = vec![];
    for stem in cands {
        if found.iter().any(|d| d.main_model == stem || stem.contains(&d.base_token)) {
            continue;
        }
        let Some(m) = MAIN_MODEL_RE.captures(&stem) else { continue };
        let h = crate::hash::joaat(&stem);
        let mut keys: Vec<String> = weapons.iter().filter(|(_, md)| xml::value_hash(md) == h).map(|(k, _)| k.clone()).collect();
        let in_catalog = !keys.is_empty();
        if keys.is_empty()
            && let Some(w) = known_gun_for_model(&stem)
        {
            keys.push(w);
        }
        if keys.is_empty() {
            continue;
        }
        // several guns can share a model (variants like _MEXICAN): prefer the one whose name part is
        // in the model name (WEAPON_PISTOL_M1899 -> m1899 in w_pistol_m189901), then the shortest
        keys.sort_by_key(|k| (!stem.contains(&weapon_part(k)), k.len()));
        let base_weapon = keys[0].clone();
        let part = weapon_part(&base_weapon);
        let mut extra_tokens = vec![];
        let base_token = if stem.contains(&part) && part.len() >= 3 {
            part
        } else {
            let guess = m[2].to_owned() + &m[3];
            let guess = guess.strip_suffix("01").unwrap_or(&guess).to_owned();
            if base_weapon.to_lowercase().contains(&guess) && guess.len() >= 3 {
                guess
            } else if guess.len() >= 3 && part.len() >= 3 && !part.contains('_') {
                // the gun and its models have different family names (the Varmint Rifle's models
                // are the pump-action's `w_repeater_pumpaction01`): rename both
                extra_tokens.push(guess);
                part
            } else {
                bail!("{stem} belongs to {base_weapon}, but their names don't share a family name to rename");
            }
        };
        let tokens: Vec<&String> = std::iter::once(&base_token).chain(extra_tokens.iter()).collect();
        let mine: Vec<PathBuf> = models
            .iter()
            .filter(|q| {
                let n = lower_name(q);
                crate::recipe::model_stem(&n).is_some() && tokens.iter().any(|t| n.contains(t.as_str()))
            })
            .map(|q| (*q).clone())
            .collect();
        let mut notes = vec![];
        if keys.len() > 1 {
            notes.push(format!("{stem} is also used by {}", keys[1..].join(", ")));
        }
        if !in_catalog {
            notes.push(format!(
                "Your game's single-player catalogue has no {} (it's a gun from Red Dead Online), so this gun can't be installed \
                 until a mod brings it to single player, like {}.",
                crate::stash::gun_display_name(&base_weapon),
                crate::stash::online_gun_mod(&base_weapon)
            ));
        }
        if !drawn.contains(&stem) {
            notes.push(format!(
                "The mod ships no {stem}.ydr (the gun's body), only its textures and parts, so the new gun keeps the game's body."
            ));
        }
        // the mod's weapon file for this gun; when it ships several (an optional one beside the main
        // one), the one nearest to its models
        let near = |w: &PathBuf| mine.first().map_or(0, |m| m.components().zip(w.components()).take_while(|(a, b)| a == b).count());
        let mut defining: Vec<&PathBuf> = scan
            .weapons_files
            .iter()
            .filter(|w| weapon_file_text(w).is_some_and(|t| matches!(crate::recipe::find_weapon_info(&t, &base_weapon), Ok(Some(_)))))
            .collect();
        defining.sort_by_key(|w| std::cmp::Reverse(near(w)));
        let mod_weapons = defining.first().map(|w| (*w).clone());
        if defining.len() > 1 {
            notes.push(format!(
                "the mod has {} files with this gun's stats; using {}",
                defining.len(),
                defining[0].strip_prefix(&scan.root).unwrap_or(defining[0]).display()
            ));
        }
        if mod_weapons.is_none() {
            notes.push("the mod doesn't change the gun's stats, so the new gun starts with the original's".into());
        }
        // a copy of the wheel icon dictionary with this gun's icon: the new gun's own picture
        let icon = models
            .iter()
            .filter(|q| q.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(crate::vanilla::WHEEL_ICONS)))
            .find(|q| mod_icon(q, &base_weapon).is_some())
            .map(|q| (*q).clone());
        found.push(Detected { base_weapon, base_token, extra_tokens, main_model: stem, mod_weapons, models: mine, icon, notes });
    }
    if found.is_empty() && !scan.scripts.is_empty() {
        bail!(
            "this mod adds its gun with a script ({}) instead of replacing a gun's model, so the app can't turn it into an add-on. Install it the way its readme says.",
            scan.scripts.join(", ")
        );
    }
    if found.is_empty() {
        bail!("couldn't tell which gun this mod replaces: none of its models is a gun the game knows");
    }
    let used: BTreeSet<&PathBuf> = found.iter().flat_map(|d| d.models.iter().chain(d.icon.iter())).collect();
    let unused: Vec<String> = models
        .iter()
        .filter(|p| !used.contains(*p))
        .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
        .collect();
    if !unused.is_empty() {
        found[0].notes.push(format!("not used (no matching gun): {}", unused.join(", ")));
    }
    Ok(found)
}

/// `WEAPON_RIFLE_SPRINGFIELD` -> `springfield`, `WEAPON_REVOLVER_CATTLEMAN_MEXICAN` -> `cattleman_mexican`.
pub fn weapon_part(weapon: &str) -> String {
    let parts: Vec<&str> = weapon.split('_').collect();
    if parts.len() >= 3 { parts[2..].join("_").to_lowercase() } else { base_token_of(weapon) }
}

/// A family token for the new gun from the name the player gave it: lowercase letters and digits,
/// starting with a letter (`Tommy Gun` -> `tommygun`).
pub fn token_from_name(name: &str) -> Result<String> {
    let t: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    let t = t.trim_start_matches(|c: char| c.is_ascii_digit()).chars().take(16).collect::<String>();
    if t.len() < 3 {
        bail!("pick a name with at least three letters or digits in it (plain A-Z), e.g. \"Tommy Gun\"");
    }
    Ok(t)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenProblem {
    /// not 3-16 lowercase letters or digits starting with a letter
    BadShape,
    /// contains the base gun's family name or is contained in it
    TooCloseToBase,
    /// the game or another mod already uses it (fixable by adding a number)
    Taken,
}

/// Why a new family token can't be used, if it can't. `base_tokens` are the base gun's family names.
pub fn token_problem(token: &str, base_tokens: &[&str], texts: &[&str]) -> Option<TokenProblem> {
    if !Regex::new(r"^[a-z][a-z0-9]{2,15}$").unwrap().is_match(token) {
        return Some(TokenProblem::BadShape);
    }
    if base_tokens.iter().any(|b| token.contains(b) || b.contains(token)) {
        return Some(TokenProblem::TooCloseToBase);
    }
    // as a family name: after an underscore, followed by a digit, underscore, tag, quote or the end
    let re = Regex::new(&format!(r#"(?i)_{}(?:[0-9_<"\s.+]|$)"#, regex::escape(token))).unwrap();
    texts.iter().any(|t| re.is_match(t)).then_some(TokenProblem::Taken)
}

/// A new token must not collide with names the game or other mods already use.
pub fn check_token(token: &str, base_tokens: &[&str], texts: &[&str]) -> Result<()> {
    match token_problem(token, base_tokens, texts) {
        None => Ok(()),
        Some(TokenProblem::BadShape) => bail!("'{token}' must be 3-16 lowercase letters or digits, starting with a letter"),
        Some(TokenProblem::TooCloseToBase) => bail!("'{token}' is too close to the original gun's name '{}'", base_tokens.join("' / '")),
        Some(TokenProblem::Taken) => {
            Err(anyhow!("the game or another mod already has a gun or model named '{token}'; pick another name"))
        }
    }
}

#[cfg(test)]
mod detect_tests {
    use super::*;

    /// A catalogue written the ways the game's (hashes) and the mods' (names) are.
    const CAT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ItemDatabaseParser>
  <catalog>
    <items>
      <Item key="WEAPON_PISTOL_M1899">
        <model>0x0105ECE7</model>
      </Item>
      <Item key="WEAPON_RIFLE_VARMINT">
        <model>W_REPEATER_PUMPACTION01</model>
      </Item>
      <Item key="0x0797FBF5">
        <model>W_REVOLVER_DOUBLEACTION01</model>
      </Item>
    </items>
  </catalog>
</ItemDatabaseParser>
"#;

    fn scan_of(names: &[&str]) -> ModScan {
        let models = names.iter().map(|n| PathBuf::from("/m/stream").join(n)).collect();
        ModScan { root: PathBuf::from("/m"), models, file_count: names.len(), ..Default::default() }
    }

    fn one(names: &[&str]) -> Detected {
        let mut d = detect(&scan_of(names), CAT, None).unwrap();
        assert_eq!(d.len(), 1, "{d:?}");
        d.remove(0)
    }

    #[test]
    fn model_written_as_a_hash() {
        // the M1899 replacers: the game's catalogue only has the hash of w_pistol_m189902
        let d = one(&["w_pistol_m189902.ydr", "w_pistol_m189902_grip1.ydr"]);
        assert_eq!((d.base_weapon.as_str(), d.base_token.as_str()), ("WEAPON_PISTOL_M1899", "m1899"));
        assert!(d.extra_tokens.is_empty());
        assert_eq!(d.models.len(), 2);
    }

    #[test]
    fn gun_and_models_with_different_family_names() {
        // the Marlin 1894: the Varmint Rifle's models are the pump-action's
        let d = one(&["w_repeater_pumpaction01.ydr", "w_repeater_pumpaction01_clip1.ydr", "ui_weapon_rifle_varmint.ytd"]);
        assert_eq!(d.base_weapon, "WEAPON_RIFLE_VARMINT");
        assert_eq!(d.tokens(), ["varmint", "pumpaction"]);
        assert_eq!(d.models.len(), 3);
        assert!(token_problem("pumpaction2", &d.tokens(), &[]).is_some());
    }

    #[test]
    fn textures_and_parts_without_the_body() {
        // the Colt Python: no w_revolver_doubleaction01.ydr; the weapon's key is a hash
        let d = one(&["w_revolver_doubleaction01.ytd", "w_revolver_doubleaction01_barrel01.ydr", "w_revolver_doubleaction01_barrel02--Snub--.ydr"]);
        assert_eq!((d.base_weapon.as_str(), d.main_model.as_str()), ("WEAPON_REVOLVER_DOUBLEACTION", "w_revolver_doubleaction01"));
        assert_eq!(d.models.len(), 2, "the oddly named copy isn't a model the game can load");
        assert!(d.notes.iter().any(|n| n.contains("ships no w_revolver_doubleaction01.ydr")), "{:?}", d.notes);
    }

    #[test]
    fn online_gun_missing_from_the_catalogue() {
        let d = one(&["w_revolver_navy01.ydr", "w_revolver_navy01_grip1.ydr"]);
        assert_eq!(d.base_weapon, "WEAPON_REVOLVER_NAVY");
        assert!(d.notes.iter().any(|n| n.contains("Catalogue Improvements")), "{:?}", d.notes);
    }

    #[test]
    fn unknown_models_are_not_guessed() {
        assert!(detect(&scan_of(&["w_rifle_madeup01.ydr"]), CAT, None).is_err());
    }
}

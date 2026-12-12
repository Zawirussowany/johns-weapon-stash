//! `jws`: John's Weapon Stash from the command line (the same engine as the app).

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use jws_core::modpkg::{self, TokenProblem};
use jws_core::recipe::game_path;
use jws_core::stash::{self, Stash};
use jws_core::{ai, lml, text::read_text, vanilla};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "jws", version, about = "Add new guns to Red Dead Redemption 2 without replacing any")]
struct Cli {
    /// the game folder (default: the one the app uses, or found automatically)
    #[arg(long, global = true)]
    game: Option<PathBuf>,
    /// the stash folder (default: the app's data folder)
    #[arg(long, global = true)]
    stash: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the game, the mods the stash merges into, and your guns
    Status,
    /// Look inside a weapon mod (.zip, .7z, .rar or folder) without adding it
    Scan { path: PathBuf },
    /// Read the game's archive keys: `start`, then start the game once, then `check` (or `cleanup`)
    GameKeys { action: String },
    /// Read the game's own files from its archives (optionally keeping a key file first)
    ReadGame {
        #[arg(long)]
        keys: Option<PathBuf>,
    },
    /// Add a weapon mod to the stash as a new gun
    Add {
        path: PathBuf,
        /// name in the weapon wheel, e.g. "Tommy Gun"
        #[arg(long)]
        label: String,
        /// full name, e.g. "Thompson M1921" (default: the label)
        #[arg(long)]
        name: Option<String>,
        /// folder inside the archive, when it holds several versions
        #[arg(long)]
        variant: Option<String>,
    },
    /// Build every enabled gun and install them into the game
    Install,
    /// Take a gun out of the stash (it leaves the game at the next install)
    Remove { token: String },
    /// Ask the AI helper about a mod: names for its gun, and which version to use. Uses the helper
    /// picked in the app's Settings unless an option says otherwise.
    Ai {
        path: PathBuf,
        /// folder inside the archive, when it holds several versions
        #[arg(long)]
        variant: Option<String>,
        /// ask this Ollama model on this PC, e.g. qwen3:4b
        #[arg(long)]
        local: Option<String>,
        /// ask Claude online, with the API key saved in the app's Settings
        #[arg(long, conflicts_with = "local")]
        online: bool,
        /// also print the question as it's sent and the helper's answer before it's checked
        #[arg(long, short)]
        verbose: bool,
    },
    /// Let the AI helper fix a mod the stash can't use, with its author's permission: it renames and
    /// leaves out files in a copy of the mod (written to --out) until the stash can use it. Check
    /// the copy, then add it with `jws add`.
    AiFix {
        path: PathBuf,
        /// a new folder for the fixed copy
        #[arg(long)]
        out: PathBuf,
        /// confirm: "I have permission from the mod's author to edit this mod with AI."
        #[arg(long)]
        permission: bool,
        /// a picture of the author's permission: the mod page's permissions, or their message
        #[arg(long)]
        proof: Option<PathBuf>,
        /// the author's message giving permission, as text
        #[arg(long)]
        proof_text: Option<String>,
        /// ask this Ollama model on this PC, e.g. qwen3:4b
        #[arg(long)]
        local: Option<String>,
        /// ask Claude online, with the API key saved in the app's Settings
        #[arg(long, conflicts_with = "local")]
        online: bool,
        /// also print each question and answer
        #[arg(long, short)]
        verbose: bool,
        #[arg(long, hide = true)]
        skip_proof: bool,
    },
    /// Change how a gun handles (TUNE IT); with no options, back to how the mod made it
    Tune {
        token: String,
        /// how many times as fast it fires: 1, 1.25, 1.5, 2 or 3
        #[arg(long, default_value_t = 1.0)]
        fire_rate: f64,
        /// how many times as fast it reloads: 1, 1.25, 1.5 or 2
        #[arg(long, default_value_t = 1.0)]
        reload_rate: f64,
        /// another gun whose animations it uses, e.g. WEAPON_REPEATER_CARBINE
        #[arg(long)]
        animations: Option<String>,
    },
    /// Developer tools for the game's own archives
    #[command(subcommand)]
    Rpf(RpfCmd),
}

#[derive(Subcommand)]
enum RpfCmd {
    /// Look for the archive secrets in a file (an executable or a memory dump) by their fingerprints
    Scan {
        file: PathBuf,
        /// write what was found as a key file
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Merge key stores (e.g. the exe's tables and the plugin's blocks), keep only real secrets
    Keys {
        stores: Vec<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Look for files by name in every archive of the game (tries several spellings of each name)
    Find {
        game: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        names: Vec<String>,
    },
    /// Extract one entry: <archive>[/<nested hash>...]#<index>
    Get {
        game: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        spec: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Try every key on a PSO section and show which ones give readable text (research)
    TrySection {
        file: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        section: String,
    },
    /// Try key blocks the fingerprint list doesn't know on archives and PSO sections (research)
    TryExtra {
        game: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        #[arg(long)]
        extra: PathBuf,
        #[arg(long)]
        pso: PathBuf,
    },
    /// Write a PSO file's decrypted STFN string table, one name per line (research)
    PsoStrings {
        file: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Convert a game data file (PSO or RBF .ymt) to XML
    Convert {
        file: PathBuf,
        #[arg(long)]
        keys: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Read the game's own copies of files (by game path) and write them as XML into a folder
    Vanilla {
        game: PathBuf,
        #[arg(long)]
        keys: PathBuf,
        #[arg(long)]
        out: PathBuf,
        paths: Vec<String>,
    },
    /// Save textures of a .ytd as PNG files (all, or the named ones)
    Ytd {
        file: PathBuf,
        #[arg(long)]
        out: PathBuf,
        names: Vec<String>,
    },
    /// List an archive's entries (needs a key file for encrypted archives)
    List {
        archive: PathBuf,
        #[arg(long)]
        keys: Option<PathBuf>,
    },
}

fn default_stash_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.unwrap_or_default().join("io.github.johnsweaponstash")
}

fn rpf_cmd(cmd: RpfCmd) -> Result<()> {
    use jws_core::rdr2::{crypto, Archive, Keys};
    match cmd {
        RpfCmd::Scan { file, out } => {
            let data = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
            let t = std::time::Instant::now();
            let found = crypto::find_secrets(&data, &crypto::all_ids());
            let store = crypto::store_bytes(&found);
            let c = crypto::count_store(&store);
            println!("{}: {} keys of 166, {} table pieces of 565, IV {} ({:.1} s)", file.display(), c.keys, c.tables, if c.iv { "found" } else { "missing" }, t.elapsed().as_secs_f32());
            if let Some(o) = out {
                std::fs::write(&o, &store)?;
                println!("wrote {}", o.display());
            }
        }
        RpfCmd::Keys { stores, out } => {
            let mut all = Vec::new();
            for s in &stores {
                all.extend(std::fs::read(s).with_context(|| format!("reading {}", s.display()))?);
            }
            let found = crypto::find_secrets_in_store(&all);
            let store = crypto::store_bytes(&found);
            let c = crypto::count_store(&store);
            println!("{} keys of 166, {} table pieces of 565, IV {}", c.keys, c.tables, if c.iv { "found" } else { "missing" });
            let k = Keys::from_store(&store)?;
            println!("usable: {} archive keys", k.key_count());
            if let Some(o) = out {
                std::fs::write(&o, &store)?;
                println!("wrote {}", o.display());
            }
        }
        RpfCmd::Find { game, keys, names } => {
            let keys = Keys::from_store(&std::fs::read(&keys)?)?;
            let mut want: Vec<(u32, String)> = vec![];
            for n in &names {
                let n = n.to_lowercase().replace('\\', "/");
                let mut forms = vec![n.clone()];
                let no_dev = n.split_once(":/").map(|(_, r)| r.to_owned()).unwrap_or(n.clone());
                forms.push(no_dev.clone());
                for f in [n.clone(), no_dev.clone()] {
                    if let Some((stem, _)) = f.rsplit_once('.') { forms.push(stem.to_owned()); }
                }
                let parts: Vec<&str> = no_dev.split('/').collect();
                for i in 1..parts.len() {
                    let tail = parts[i..].join("/");
                    forms.push(tail.clone());
                    if let Some((stem, _)) = tail.rsplit_once('.') { forms.push(stem.to_owned()); }
                }
                forms.sort(); forms.dedup();
                for f in forms { want.push((jws_core::hash::joaat(&f), f)); }
            }
            let mut tops: Vec<PathBuf> = std::fs::read_dir(&game)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rpf")).collect();
            tops.sort();
            fn walk(a: &Archive, label: &str, keys: &Keys, want: &[(u32, String)], depth: usize) {
                for (i, e) in a.entries.iter().enumerate() {
                    for (h, f) in want {
                        if e.name_hash() == *h {
                            println!("{label}#{i} {:08X}.{} <- {f} (size {}, comp {}, res {})", e.name_hash(), e.extension(), e.size(), e.compressor(), e.is_resource());
                        }
                    }
                    if e.ext_id() == 0 && depth < 4 {
                        match a.open_nested(i, Some(keys)) {
                            Ok(n) => walk(&n, &format!("{label}/{:08X}", e.name_hash()), keys, want, depth + 1),
                            Err(err) => println!("{label}#{i}: {err:#}"),
                        }
                    }
                }
            }
            for t in tops {
                let label = t.file_name().unwrap().to_string_lossy().into_owned();
                match Archive::open(&t, Some(&keys)) {
                    Ok(a) => walk(&a, &label, &keys, &want, 0),
                    Err(e) => println!("{label}: {e:#}"),
                }
            }
        }
        RpfCmd::Get { game, keys, spec, out } => {
            let keys = Keys::from_store(&std::fs::read(&keys)?)?;
            let (chain, idx) = spec.rsplit_once('#').context("spec needs #index")?;
            let mut parts = chain.split('/');
            let mut a = Archive::open(&game.join(parts.next().unwrap()), Some(&keys))?;
            for h in parts {
                let h = u32::from_str_radix(h, 16)?;
                let (i, _) = a.find(h).find(|(_, e)| e.ext_id() == 0).context("nested archive not found")?;
                a = a.open_nested(i, Some(&keys))?;
            }
            let data = a.read(idx.parse()?, Some(&keys))?;
            std::fs::write(&out, &data)?;
            println!("wrote {} bytes to {}", data.len(), out.display());
        }
        RpfCmd::TrySection { file, keys, section } => {
            let keys = Keys::from_store(&std::fs::read(&keys)?)?;
            let d = std::fs::read(&file)?;
            let mut p = 0usize;
            while p + 8 <= d.len() {
                let id = &d[p..p + 4];
                let n = u32::from_be_bytes(d[p + 4..p + 8].try_into().unwrap()) as usize;
                if id == section.as_bytes() {
                    let body = &d[p + 8..p + n];
                    println!("{section}: {} bytes, head {:02x?}", body.len(), &body[..16.min(body.len())]);
                    for tag in (0u16..256).filter(|t| keys.has_key(*t)) {
                        let mut b = body[..body.len() & !15].to_vec();
                        keys.decrypt(tag, &mut b)?;
                        let printable = b.iter().filter(|c| c.is_ascii_graphic() || **c == 0 || **c == b' ').count();
                        if printable * 10 > b.len() * 7 {
                            println!("tag {tag:#04x}: {}% printable: {:?}", printable * 100 / b.len(), String::from_utf8_lossy(&b[..120.min(b.len())]));
                        }
                    }
                }
                p += n.max(8);
            }
        }
        RpfCmd::TryExtra { game, keys, extra, pso } => {
            let store = std::fs::read(&keys)?;
            let ids: std::collections::HashSet<[u8; 16]> = crypto::all_ids().into_iter().collect();
            let ex = std::fs::read(&extra)?;
            let mut unknown = vec![];
            let mut d = &ex[..];
            while d.len() >= 4 {
                let n = u32::from_le_bytes(d[..4].try_into().unwrap()) as usize;
                let b = &d[4..4 + n];
                if !ids.contains(&crypto::fingerprint(b)) { unknown.push(b.to_vec()); }
                d = &d[4 + n..];
            }
            println!("{} unknown block(s)", unknown.len());
            let psod = std::fs::read(&pso)?;
            for (ui, blk) in unknown.iter().enumerate() {
                for tag in [0xC5u16, 0xC6, 0xD4] {
                    let mut k = Keys::from_store(&store)?;
                    k.add_key(tag, blk);
                    let (arch, idx) = match tag { 0xC5 => ("update_2.rpf", 0), 0xC6 => ("update_2.rpf", 1), _ => ("update_4.rpf", 930) };
                    let a = Archive::open(&game.join(arch), Some(&k))?;
                    match a.open_nested(idx, Some(&k)) {
                        Ok(n) => println!("block {ui} as {tag:#04x}: {arch}#{idx} opens, {} entries", n.entries.len()),
                        Err(e) => println!("block {ui} as {tag:#04x}: {e:#}"),
                    }
                    let mut p = 0usize;
                    while p + 8 <= psod.len() {
                        let n = u32::from_be_bytes(psod[p + 4..p + 8].try_into().unwrap()) as usize;
                        if &psod[p..p + 4] == b"STDN" {
                            let mut b = psod[p + 8..p + 8 + ((n - 8) & !15)].to_vec();
                            k.decrypt(tag, &mut b)?;
                            let pr = b.iter().filter(|c| c.is_ascii_graphic() || **c == 0).count();
                            println!("   STDN as {tag:#04x}: {}% printable {:?}", pr * 100 / b.len(), String::from_utf8_lossy(&b[..60]));
                        }
                        p += n.max(8);
                    }
                }
            }
        }
        RpfCmd::PsoStrings { file, keys, out } => {
            let keys = Keys::from_store(&std::fs::read(&keys)?)?;
            let d = std::fs::read(&file)?;
            let mut p = 0usize;
            let mut text = String::new();
            while p + 8 <= d.len() {
                let n = u32::from_be_bytes(d[p + 4..p + 8].try_into().unwrap()) as usize;
                if &d[p..p + 4] == b"STFN" {
                    let mut b = d[p + 8..p + n].to_vec();
                    let l = b.len() & !15;
                    keys.decrypt(0xC0, &mut b[..l])?;
                    for w in b.split(|c| *c == 0) {
                        if !w.is_empty() { text.push_str(&String::from_utf8_lossy(w)); text.push('\n'); }
                    }
                }
                p += n.max(8);
            }
            std::fs::write(&out, text)?;
        }
        RpfCmd::Convert { file, keys, out } => {
            use jws_core::rdr2::meta;
            let keys = keys.map(|k| -> Result<Keys> { Keys::from_store(&std::fs::read(k)?) }).transpose()?;
            let d = std::fs::read(&file)?;
            let t = std::time::Instant::now();
            let xml = if meta::is_pso(&d) {
                let mut names = meta::Names::new();
                meta::pso_to_xml(&d, keys.as_ref(), &mut names)?
            } else if meta::is_rbf(&d) {
                meta::rbf_to_xml(&d)?
            } else {
                bail!("not a PSO or RBF file");
            };
            std::fs::write(&out, &xml)?;
            println!("wrote {} bytes in {:.2} s", xml.len(), t.elapsed().as_secs_f64());
        }
        RpfCmd::Vanilla { game, keys, out, paths } => {
            use jws_core::rdr2::{game::GameArchives, meta};
            let t = std::time::Instant::now();
            let ga = GameArchives::open(&game, Keys::from_store(&std::fs::read(&keys)?)?)?;
            let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
            let files = ga.read_all(&refs)?;
            println!("read in {:.2} s", t.elapsed().as_secs_f64());
            std::fs::create_dir_all(&out)?;
            let mut names = meta::Names::new();
            for (p, f) in paths.iter().zip(&files) {
                let Some(f) = f else { println!("{p}: not found"); continue };
                if !meta::is_pso(&f.data) && !meta::is_rbf(&f.data) {
                    names.add_values(meta::identifiers(&String::from_utf8_lossy(&f.data)));
                } else if meta::is_rbf(&f.data) {
                    names.add_values(meta::identifiers(&meta::rbf_to_xml(&f.data)?));
                }
            }
            for (p, f) in paths.iter().zip(files) {
                let Some(f) = f else { continue };
                let kind = if meta::is_pso(&f.data) { "PSO" } else if meta::is_rbf(&f.data) { "RBF" } else { "text" };
                let xml = if meta::is_pso(&f.data) {
                    meta::pso_to_xml(&f.data, Some(ga.keys()), &mut names)?
                } else if meta::is_rbf(&f.data) {
                    meta::rbf_to_xml(&f.data)?
                } else {
                    jws_core::text::decode(&f.data)
                };
                let name = p.rsplit(['/', '\\']).next().unwrap();
                std::fs::write(out.join(name), &xml)?;
                println!("{p}: {kind} from {}, {} bytes of XML", f.source, xml.len());
            }
            println!("done in {:.2} s, {} value names known", t.elapsed().as_secs_f64(), names.value_count());
        }
        RpfCmd::Ytd { file, out, names } => {
            let y = jws_core::rdr2::ytd::Ytd::parse(&std::fs::read(&file)?)?;
            std::fs::create_dir_all(&out)?;
            for t in &y.textures {
                if !names.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) {
                    continue;
                }
                match y.png(t) {
                    Ok(png) => {
                        std::fs::write(out.join(format!("{}.png", t.name)), &png)?;
                        println!("{} {}x{} format {} mips {}", t.name, t.width, t.height, t.format, t.mips);
                    }
                    Err(e) => println!("{}: {e:#}", t.name),
                }
            }
        }
        RpfCmd::List { archive, keys } => {
            let keys = keys.map(|k| std::fs::read(&k).map_err(anyhow::Error::from).and_then(|d| Keys::from_store(&d))).transpose()?;
            let a = Archive::open(&archive, keys.as_ref())?;
            println!("{}: tag 0x{:02X}, {} entries", archive.display(), a.tag, a.entries.len());
            for (i, e) in a.entries.iter().enumerate() {
                println!("{i:6} {:08X}.{:<5} off {:>12} disk {:>10} size {:>10} comp {} key {:02X} res {}", e.name_hash(), e.extension(), e.offset(), e.disk_size(), e.size(), e.compressor(), e.key_tag(), e.is_resource() as u8);
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Cmd::Rpf(cmd) = cli.cmd {
        return rpf_cmd(cmd);
    }
    let mut st = Stash::open(&cli.stash.clone().unwrap_or_else(default_stash_dir))?;
    let game = cli
        .game
        .clone()
        .or_else(|| st.data.settings.game_dir.clone())
        .or_else(stash::find_game)
        .ok_or_else(|| anyhow!("can't find the game; pass --game <folder>"))?;
    let mut exclude = vec![stash::MOD_FOLDER];
    exclude.extend(stash::OLD_BUILDS);

    match cli.cmd {
        Cmd::Status => {
            let g = stash::game_info(Some(&game));
            println!("game      {} (found: {}, LML: {}, ScriptHook: {})", game.display(), g.found, g.lml, g.scripthook);
            let lml_dir = game.join("lml");
            let mods = lml::read_mods(&lml_dir)?;
            let (active, warnings) = lml::active_replacements(&lml_dir, &exclude)?;
            for (what, gp) in [
                ("weapons", game_path::WEAPONS),
                ("models", game_path::ARCHETYPES),
                ("parts", game_path::COMPONENTS),
                ("wheel", game_path::QS_ITEMS),
                ("catalogue", game_path::CATALOG),
            ] {
                let from = active.get(gp).map_or("the game".to_owned(), |p| stash::provider(&lml_dir, &p.file, &mods));
                println!("{what:<9} from {from}");
            }
            for w in warnings {
                println!("note      {w}");
            }
            match vanilla::load_keys(&st.dir) {
                Ok(k) => println!("keys      {} archive keys read from the game", k.key_count()),
                Err(e) => println!("keys      {e:#}"),
            }
            println!("stash     {} ({} guns)", st.dir.display(), st.data.guns.len());
            for g in &st.data.guns {
                println!("  {:<12} {:<20} based on {:<28} {}", g.token, g.label, g.base_weapon, if g.enabled { "on" } else { "off" });
            }
            if let Some(r) = stash::rebuild_reason(&st, &game, env!("CARGO_PKG_VERSION")) {
                println!("to do     {r} Run `jws install`.");
            }
        }
        Cmd::Scan { path } => {
            let (root, tmp) = open_mod(&path, &st.dir)?;
            let result = (|| -> Result<()> {
                let scan = modpkg::scan_dir(&root)?;
                println!("{} files, {} models/textures, weapon files: {}", scan.file_count, scan.models.len(), scan.weapons_files.len());
                let catalog = read_text(&vanilla::active_or_game(&game, &st.dir, &exclude, game_path::CATALOG)?)?;
                for d in modpkg::detect(&scan, &catalog, None)? {
                    println!("replaces  {} ({}), main model {}", d.base_weapon, stash::gun_display_name(&d.base_weapon), d.main_model);
                    if !d.extra_tokens.is_empty() {
                        println!("          family names: {}", d.tokens().join(", "));
                    }
                    println!("          {} files, own stats: {}", d.models.len(), d.mod_weapons.is_some());
                    for n in d.notes {
                        println!("          note: {n}");
                    }
                }
                Ok(())
            })();
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            result?;
        }
        Cmd::Add { path, label, name, variant } => {
            let (root, tmp) = open_mod(&path, &st.dir)?;
            let result = (|| -> Result<String> {
                let scan = modpkg::scan_dir(&root)?;
                let catalog = read_text(&vanilla::active_or_game(&game, &st.dir, &exclude, game_path::CATALOG)?)?;
                let weapons = read_text(&vanilla::active_or_game(&game, &st.dir, &exclude, game_path::WEAPONS)?)?;
                let found = modpkg::detect(&scan, &catalog, variant.as_deref().map(Path::new))?;
                if found.len() > 1 {
                    bail!("this mod changes {} guns; adding more than one at once isn't supported yet", found.len());
                }
                let d = &found[0];
                let base = modpkg::token_from_name(&label)?;
                let mut token = base.clone();
                for n in 2.. {
                    match modpkg::token_problem(&token, &d.tokens(), &[&catalog, &weapons]) {
                        None if st.gun(&token).is_none() => break,
                        Some(TokenProblem::TooCloseToBase) => bail!("'{label}' is too close to the original gun's name"),
                        _ if n > 30 => bail!("pick a different name"),
                        _ => token = format!("{}{n}", base.chars().take(14).collect::<String>()),
                    }
                }
                let source = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let full = name.clone().unwrap_or_else(|| label.clone());
                // a copy the AI helper fixed (`jws ai-fix`) says what it changed
                let g = st.add_gun(d, &full, &label, "", &token, &source, Default::default(), ai::fix::edition_of(&root))?;
                Ok(format!("added {} as {} (based on {})", g.label, g.token, g.base_weapon))
            })();
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            println!("{}", result?);
            println!("run `jws install` to put it in the game");
        }
        Cmd::Install => {
            let out = stash::install(&mut st, &game, env!("CARGO_PKG_VERSION"), |s| println!("  ✓ {:<40} {}", s.title, s.detail))?;
            for w in out.warnings {
                println!("  note: {w}");
            }
            println!("done: {} gun(s) in {}", out.guns, out.mod_dir.display());
        }
        Cmd::GameKeys { action } => match action.as_str() {
            "start" => {
                jws_core::keyread::start(&game, &st.dir)?;
                println!("ready: start the game once and wait for the main menu, then run `jws game-keys check`");
            }
            "check" => {
                let p = jws_core::keyread::check(&game, &st.dir)?;
                println!("{} archive keys found; {}", p.keys, if p.done { "kept, the plugin's request is removed" } else { "not enough yet" });
            }
            "cleanup" => println!("plugin removed: {}", jws_core::keyread::cleanup(&game)?),
            "state" => println!("{:?}", jws_core::keyread::state(Some(&game), &st.dir)),
            other => bail!("unknown action {other}: use start, check, cleanup or state"),
        },
        Cmd::ReadGame { keys } => {
            if let Some(k) = keys {
                let data = std::fs::read(&k).with_context(|| format!("reading {}", k.display()))?;
                let n = jws_core::rdr2::Keys::from_store(&data)?.key_count();
                std::fs::write(vanilla::keys_file(&st.dir), &data)?;
                println!("kept {n} archive keys from {}", k.display());
            }
            let t = std::time::Instant::now();
            let c = vanilla::copies(&game, &st.dir)?;
            for (gp, p) in &c.files {
                println!("{gp:<58} {}", p.display());
            }
            println!("{} other weapon info files; ready in {:.2} s", c.weapon_infos.len(), t.elapsed().as_secs_f64());
        }
        Cmd::Remove { token } => {
            st.remove_gun(&token)?;
            println!("removed {token}; run `jws install` to update the game");
        }
        Cmd::Ai { path, variant, local, online, verbose } => {
            let (root, tmp) = open_mod(&path, &st.dir)?;
            let result = (|| -> Result<ai::Advice> {
                let scan = modpkg::scan_dir(&root)?;
                let catalog = read_text(&vanilla::active_or_game(&game, &st.dir, &exclude, game_path::CATALOG)?)?;
                let detected = match modpkg::detect(&scan, &catalog, variant.as_deref().map(Path::new)) {
                    Ok(d) => d,
                    Err(_) if variant.is_none() && !scan.duplicates.is_empty() => vec![],
                    Err(e) => return Err(e),
                };
                let variants: Vec<String> = if detected.is_empty() {
                    modpkg::variant_dirs(&scan).iter().map(|d| d.to_string_lossy().replace('\\', "/")).collect()
                } else {
                    vec![]
                };
                let source = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let facts = ai::ModFacts::new(&scan, &source, &detected, &variants);
                let helper = pick_helper(&st, local, online)?;
                if verbose {
                    eprintln!("---- question\n{}---- end of question", ai::question(&helper, &facts));
                }
                ai::advise(&helper, &facts)
            })();
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            let a = result?;
            if verbose {
                eprintln!("---- answer\n{:#}", a.raw);
            }
            for (i, g) in a.guns.iter().enumerate() {
                println!("gun {}: name \"{}\", wheel \"{}\"", i + 1, g.name, g.label);
            }
            if let Some(v) = &a.variant {
                println!("version: {v} ({})", a.variant_reason);
            }
            if !a.note.is_empty() {
                println!("note: {}", a.note);
            }
            println!("by {}{}", a.by, if a.readme_cut { " (the readme was cut to fit)" } else { "" });
        }
        Cmd::AiFix { path, out, permission, proof, proof_text, local, online, verbose, skip_proof } => {
            if !permission {
                bail!("pass --permission to confirm: {}", ai::proof::STATEMENT);
            }
            if out.exists() {
                bail!("{} already exists; pick a new folder for the fixed copy", out.display());
            }
            let helper = pick_helper(&st, local, online)?;
            let (root, tmp) = open_mod(&path, &st.dir)?;
            let result = (|| -> Result<ai::fix::Outcome> {
                let scan = modpkg::scan_dir(&root)?;
                let catalog = read_text(&vanilla::active_or_game(&game, &st.dir, &exclude, game_path::CATALOG)?)?;
                let error = match modpkg::detect(&scan, &catalog, None) {
                    Ok(d) => {
                        let names: Vec<String> = d.iter().map(|x| stash::gun_display_name(&x.base_weapon)).collect();
                        bail!("the stash can use this mod as it is ({}); add it with `jws add`", names.join(", "))
                    }
                    Err(e) => format!("{e:#}"),
                };
                println!("the stash can't use it: {error}");
                let source = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let permission = if skip_proof {
                    let password = match std::env::var("JWS_DEBUG_PASSWORD") {
                        Ok(p) => p,
                        Err(_) => rpassword::prompt_password("password: ")?,
                    };
                    let grant = jws_core::debug::unlock(&password)?;
                    println!("debug switch: the proof isn't checked");
                    grant.permission()
                } else {
                    let proof = ai::proof::Proof { image: proof.as_deref().map(ai::proof::read_image).transpose()?, text: proof_text.clone() };
                    let (v, p) = ai::proof::check(&helper, &proof, &ai::proof::ModNames::new(&scan, &source), &st.dir)?;
                    println!(
                        "proof {} by {}: {}, AI permission {}, names seen \"{}\", matches the mod: {}, looks genuine: {}",
                        if v.accepted { "accepted" } else { "NOT accepted" },
                        v.by,
                        v.kind,
                        v.ai_permission,
                        v.names_seen,
                        v.matches_mod,
                        v.looks_genuine
                    );
                    println!("  {}", v.reason);
                    p.ok_or_else(|| anyhow!("the proof wasn't accepted, so the AI won't change this mod"))?
                };
                let local = matches!(helper, ai::Helper::Local { .. });
                let schema = ai::fix::schema();
                let mut round = 0;
                let mut ask = |q: &str| {
                    round += 1;
                    eprintln!("try {round} of {}…", ai::fix::ROUNDS);
                    if verbose {
                        eprintln!("---- question\n{q}---- end of question");
                    }
                    let r = ai::ask(&helper, ai::fix::SYSTEM, &[ai::Part::Text(q.to_owned())], &schema, "medium", ai::fix::LOCAL_CONTEXT);
                    if let (true, Ok((v, _))) = (verbose, &r) {
                        eprintln!("---- answer\n{v:#}");
                    }
                    r
                };
                ai::fix::fix(&mut ask, local, &root, &out, &source, &catalog, &error, &permission)
            })();
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            let o = result?;
            println!("fixed by {}: {}", o.edition.by, o.edition.diagnosis);
            for c in &o.edition.changes {
                println!("  {c}");
            }
            if !o.edition.note.is_empty() {
                println!("note: {}", o.edition.note);
            }
            for d in &o.detected {
                println!("the stash can use it now: {} ({} model files)", stash::gun_display_name(&d.base_weapon), d.models.len());
            }
            let variant = o.variant.map(|v| format!(" --variant \"{v}\"")).unwrap_or_default();
            println!("check the copy, then: jws add \"{}\"{variant} --label \"...\"", o.root.display());
        }
        Cmd::Tune { token, fire_rate, reload_rate, animations } => {
            let tune = jws_core::recipe::Tune { fire_rate, reload_rate, animations }.checked();
            st.set_tune(&token, tune.clone())?;
            println!("{token}: {tune:?}; run `jws install` to update the game");
        }
        Cmd::Rpf(_) => unreachable!("handled before the stash is opened"),
    }
    Ok(())
}

/// A folder to read the mod from, unpacking an archive into the stash's incoming folder.
/// The helper the options pick, or the one picked in the app's Settings.
fn pick_helper(st: &Stash, local: Option<String>, online: bool) -> Result<ai::Helper> {
    let s = &st.data.settings;
    Ok(match local {
        Some(model) => ai::Helper::Local { model },
        None if online || s.ai_mode == "hosted" => ai::Helper::Online {
            key: ai::load_key(&st.dir).ok_or_else(|| anyhow!("no API key saved; add one in the app's Settings"))?,
        },
        None if s.ai_mode == "local" => ai::Helper::Local { model: s.ollama_model.clone() },
        None => bail!("the AI helper is off in Settings; pass --local MODEL or --online"),
    })
}

fn open_mod(path: &Path, stash_dir: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    if path.is_dir() {
        return Ok((path.to_path_buf(), None));
    }
    let dest = stash_dir.join("incoming").join(format!("cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dest);
    modpkg::unpack(path, &dest).with_context(|| format!("opening {}", path.display()))?;
    Ok((dest.clone(), Some(dest)))
}

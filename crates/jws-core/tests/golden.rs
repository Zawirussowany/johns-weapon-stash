//! The engine must reproduce, byte for byte, every file of the POC build that was verified in game
//! (Tommygun.zip turned into WEAPON_RIFLE_TOMMYGUN next to the untouched Springfield).
//!
//! Needs the local RDR2 install (`JWS_GAME_DIR`, default: Steam on Linux) and the POC's golden output
//! (`JWS_GOLDEN_DIR`, default: `poc/out/golden-faithful`). Skipped when either is missing.

use jws_core::{build, lml, GunSpec, Packaging, SharedSources};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn game_dir() -> PathBuf {
    std::env::var_os("JWS_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".local/share/Steam/steamapps/common/Red Dead Redemption 2")
    })
}

fn golden_dir() -> PathBuf {
    std::env::var_os("JWS_GOLDEN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../poc/out/golden-faithful"))
}

fn ready() -> Option<(PathBuf, PathBuf)> {
    let (game, golden) = (game_dir(), golden_dir());
    let ok = game.join("lml/Tommygun/weapons.ymt").is_file() && golden.join("install.xml").is_file();
    if !ok {
        eprintln!("skipped: needs {} and {}", game.display(), golden.display());
    }
    ok.then_some((game, golden))
}

/// The exact inputs the POC generator used (gen_poc.py SRC / ORDER_SOURCES).
fn poc_sources(game: &Path) -> SharedSources {
    let lml = game.join("lml");
    let mut dlc: Vec<PathBuf> = std::fs::read_dir(lml.join("red_dead_offline/weapons"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with("weapon") && n.ends_with(".ymt") && n["weapon".len()..].contains('_')
        })
        .collect();
    dlc.sort();
    let mut order_sources = vec![lml.join("W.E.R.O/weapons.ymt")];
    order_sources.extend(dlc);
    let munitions = game.join("lml-disabled/Munitions/~Munitions~");
    SharedSources {
        weapons: lml.join("W.E.R.O/weapons.ymt"),
        weapon_files: vec![],
        order_sources,
        archetypes: lml.join("WhyEm_DLC/Weapon_Refrences/2845677/weaponarchetypes.meta"),
        components: lml.join("WhyEm_DLC/Weapon_Refrences/2845677/weaponcomponents.meta"),
        pack_components: vec![],
        qs_items: lml.join("WhyEm_DLC/Item_Refrences/786675/quickselectitems.ymt"),
        catalog: lml.join("red_dead_offline/catalog/catalog_sp.ymt"),
        txdchain_ref: Some(munitions.join("Chain/weapontxdchain.ymt")),
        qs_slots_ref: Some(munitions.join("WWheel/quickselectslots.ymt")),
    }
}

fn tommygun(game: &Path) -> GunSpec {
    let lml = game.join("lml");
    let models = std::fs::read_dir(lml.join("Tommygun/streamer")).unwrap().map(|e| e.unwrap().path()).collect();
    GunSpec {
        base_token: "springfield".into(),
        extra_tokens: vec![],
        base_weapon: "WEAPON_RIFLE_SPRINGFIELD".into(),
        new_token: "tommygun".into(),
        label: "Tommy Gun (A)".into(),
        mod_weapons: Some(lml.join("Tommygun/weapons.ymt")),
        models,
        wheel_icons: None,
        tune: Default::default(),
    }
}

fn poc_packaging() -> Packaging {
    Packaging {
        name: "Add-on Weapons POC".into(),
        author: "rdr2-addon-weapons".into(),
        version: "0.0.1".into(),
        data_dir: "a".into(),
        strings_file: "strings/addonweapons_poc.gxt2".into(),
        // the golden build is from before the gunsmiths sold the guns
        sell_at_gunsmiths: false,
    }
}

fn first_difference(a: &[u8], b: &[u8]) -> String {
    let (ta, tb) = (String::from_utf8_lossy(a), String::from_utf8_lossy(b));
    for (n, (la, lb)) in ta.split('\n').zip(tb.split('\n')).enumerate() {
        if la != lb {
            let cut = |s: &str| s.chars().take(160).collect::<String>();
            return format!("line {}:\n    rust:   {:?}\n    golden: {:?}", n + 1, cut(la), cut(lb));
        }
    }
    format!("lengths differ: rust {} bytes, golden {} bytes", a.len(), b.len())
}

/// Every file the build writes must equal the golden one; golden files may only be missing from the
/// build if the POC never loaded them.
/// Line endings aside: the POC mixed CRLF and LF inside one file where the engine now keeps each
/// file's own newline, and the game's XML reader doesn't care.
fn no_cr(b: Vec<u8>) -> Vec<u8> {
    b.into_iter().filter(|c| *c != b'\r').collect()
}

/// The build's file without what 0.3 adds on purpose: the comments that mark each addition.
fn unmarked(b: Vec<u8>) -> Vec<u8> {
    let t = String::from_utf8_lossy(&b).into_owned();
    if !t.contains(jws_core::recipe::MARK) {
        return b;
    }
    t.split_inclusive('\n').filter(|l| !l.contains(jws_core::recipe::MARK)).collect::<String>().into_bytes()
}

/// The golden file with what 0.3 changes on purpose: the new gun keeps the base gun's unlock, so the
/// game counts it unlocked whenever the Springfield is (the POC pointed it at itself, and the game
/// kept it locked in the catalogue).
fn golden_as_now(rel: &str, b: Vec<u8>) -> Vec<u8> {
    if rel != "merged/weapons.ymt" {
        return b;
    }
    String::from_utf8_lossy(&b)
        .replace("<UnlockWeaponHash>WEAPON_RIFLE_TOMMYGUN</UnlockWeaponHash>", "<UnlockWeaponHash>WEAPON_RIFLE_SPRINGFIELD</UnlockWeaponHash>")
        .into_bytes()
}

/// Files 0.3 adds that the POC never had: notes for merging by hand.
fn is_new_in_03(rel: &str) -> bool {
    rel.starts_with(&format!("{}/", jws_core::recipe::MERGE_HELP_DIR))
}

fn compare_with_golden(b: &jws_core::Build, golden: &Path) -> Vec<String> {
    let mut problems = vec![];
    for (rel, data) in &b.files {
        if is_new_in_03(rel) {
            continue;
        }
        let ours = no_cr(unmarked(data.bytes().unwrap()));
        match std::fs::read(golden.join(rel)).map(|g| no_cr(golden_as_now(rel, g))) {
            Ok(theirs) if theirs == ours => {}
            Ok(theirs) => problems.push(format!("{rel} differs, {}", first_difference(&ours, &theirs))),
            Err(_) => problems.push(format!("{rel} is not in the golden build")),
        }
    }
    // the POC also wrote these, but its install.xml never loads them
    let unused = ["a/quickselectitems.ymt", "a/weaponarchetypes.meta", "a/weaponcomponents.meta", "a/weapon_rifle_tommygun.ymt"];
    for e in walkdir::WalkDir::new(golden).into_iter().filter_map(|e| e.ok()).filter(|e| e.file_type().is_file()) {
        let rel = e.path().strip_prefix(golden).unwrap().to_string_lossy().replace('\\', "/");
        if !b.files.contains_key(&rel) && !unused.contains(&rel.as_str()) {
            problems.push(format!("{rel} is missing from the Rust build"));
        }
    }
    problems
}

#[test]
fn faithful_build_matches_game_verified_poc() {
    let Some((game, golden)) = ready() else { return };
    let b = build(&poc_sources(&game), &[tommygun(&game)], &poc_packaging()).expect("build");
    let mut problems = compare_with_golden(&b, &golden);

    // the numbers the POC reported (gen_poc.py's JSON)
    let want: Value = serde_json::from_str(&std::fs::read_to_string(golden.with_extension("report.json")).unwrap()).unwrap();
    let w = &want["WEAPON_RIFLE_TOMMYGUN"];
    let got = &b.report["WEAPON_RIFLE_TOMMYGUN"];
    for k in [
        "models", "slot_order", "archetype_lines", "txd_links", "wheel_slots",
        "catalog_cloned_components", "catalog_items", "catalog_default_sets", "catalog_categories",
    ] {
        if got[k] != w[k] {
            problems.push(format!("report {k}: rust {} vs poc {}", got[k], w[k]));
        }
    }
    // 0.3 also learns names from the active weapons file and the mod's model names, so it knows at
    // least the names the POC knew (the files above show it changes nothing they hold)
    if got["known_family_names"].as_u64() < w["known_family_names"].as_u64() {
        problems.push(format!("report known_family_names: rust {} vs poc {}", got["known_family_names"], w["known_family_names"]));
    }
    if got["archetypes_made"] != 0 {
        problems.push(format!("made {} archetypes, but the Springfield's can all be copied", got["archetypes_made"]));
    }
    if got["merged_parts_components"] != want["merged_parts_components"] {
        problems.push("report merged_parts_components differs".into());
    }
    assert!(problems.is_empty(), "{} problem(s):\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn resolver_finds_the_files_the_poc_used() {
    let Some((game, _)) = ready() else { return };
    let (found, warnings) = lml::shared_sources(&game, &["AddonWeapons_POC", "JohnsWeaponStash"], &["WEAPON_RIFLE_SPRINGFIELD"], None).expect("resolve");
    for w in &warnings {
        eprintln!("warning: {w}");
    }
    let want = poc_sources(&game);
    assert_eq!(found.weapons, want.weapons);
    assert_eq!(found.order_sources, want.order_sources);
    assert_eq!(found.archetypes, want.archetypes);
    assert_eq!(found.components, want.components);
    assert_eq!(found.qs_items, want.qs_items);
    assert_eq!(found.catalog, want.catalog);
    assert_eq!(found.txdchain_ref, want.txdchain_ref);
    assert_eq!(found.qs_slots_ref, want.qs_slots_ref);
}

#[test]
fn dropped_zip_is_detected_and_builds_the_same() {
    use jws_core::modpkg::{check_token, detect, scan_dir, token_from_name, unzip};
    use std::io::Write;
    let Some((game, golden)) = ready() else { return };
    let tmp = std::env::temp_dir().join(format!("jws-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // a zip shaped like the Nexus download: Tommygun/install.xml, weapons.ymt, streamer/*
    let src = game.join("lml/Tommygun");
    let zip_path = tmp.join("Tommygun.zip");
    let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    for e in walkdir::WalkDir::new(&src).sort_by_file_name().into_iter().filter_map(|e| e.ok()).filter(|e| e.file_type().is_file()) {
        let rel = e.path().strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        w.start_file(format!("Tommygun/{rel}"), zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(&std::fs::read(e.path()).unwrap()).unwrap();
    }
    w.finish().unwrap();

    let dest = tmp.join("unpacked");
    let n = unzip(&zip_path, &dest).expect("unzip");
    let scan = scan_dir(&dest).unwrap();
    assert_eq!(scan.file_count, n);
    let sources = poc_sources(&game);
    let catalog = jws_core::text::read_text(&sources.catalog).unwrap();
    let found = detect(&scan, &catalog, None).expect("detect");
    assert_eq!(found.len(), 1, "{found:?}");
    let d = &found[0];
    assert_eq!((d.base_weapon.as_str(), d.base_token.as_str(), d.main_model.as_str()),
               ("WEAPON_RIFLE_SPRINGFIELD", "springfield", "w_rifle_springfield01"));
    assert_eq!(d.models.len(), 10, "{:?}", d.models);
    assert!(d.mod_weapons.is_some());

    let token = token_from_name("Tommy Gun").unwrap();
    assert_eq!(token, "tommygun");
    check_token(&token, &d.tokens(), &[&catalog]).expect("tommygun is free");
    assert!(check_token("springfield2", &d.tokens(), &[&catalog]).is_err());
    assert!(check_token("cattleman", &["springfield"], &[&catalog]).is_err(), "a vanilla gun's name is taken");

    let spec = GunSpec {
        base_token: d.base_token.clone(),
        extra_tokens: d.extra_tokens.clone(),
        base_weapon: d.base_weapon.clone(),
        new_token: token,
        label: "Tommy Gun (A)".into(),
        mod_weapons: d.mod_weapons.clone(),
        models: d.models.clone(),
        wheel_icons: None,
        tune: Default::default(),
    };
    let b = build(&sources, &[spec], &poc_packaging()).expect("build");
    let problems = compare_with_golden(&b, &golden);
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(problems.is_empty(), "{} problem(s):\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn builds_without_copies_of_the_games_reference_files() {
    // players without Munitions (or any copy of weapontxdchain.ymt / quickselectslots.ymt) get
    // generated texture links and wheel slots; everything else must be unchanged
    let Some((game, golden)) = ready() else { return };
    let src = SharedSources { txdchain_ref: None, qs_slots_ref: None, ..poc_sources(&game) };
    let b = build(&src, &[tommygun(&game)], &poc_packaging()).expect("build");
    let mut problems: Vec<String> = compare_with_golden(&b, &golden)
        .into_iter()
        .filter(|p| !p.starts_with("a/quickselectslots.ymt"))
        .collect();
    let slots = String::from_utf8(b.files["a/quickselectslots.ymt"].bytes().unwrap()).unwrap();
    for key in ["OFFHAND", "WEAPONS_LONGARMS_AND_BOWS"] {
        let at = slots.find(&format!("<Item key=\"{key}\">")).unwrap_or_else(|| panic!("no {key} slot:\n{slots}"));
        if !slots[at..].contains("<Id>WEAPON_RIFLE_TOMMYGUN</Id>") {
            problems.push(format!("{key} has no Tommy gun"));
        }
    }
    assert_eq!(b.report["WEAPON_RIFLE_TOMMYGUN"]["wheel_slots"], 2);
    assert!(problems.is_empty(), "{} problem(s):\n{}", problems.len(), problems.join("\n"));
}

/// Realistic Ballistics ships its files indented with tabs, which v0.1 couldn't read ("not found:
/// <Infos> in weapons.ymt", "not found: <Slots> in quickselectslots.ymt"). The same inputs indented
/// with tabs and CRLF line ends must give the same build, whitespace aside.
#[test]
fn builds_from_tab_indented_files() {
    let Some((game, golden)) = ready() else { return };
    let tmp = std::env::temp_dir().join(format!("jws-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let tabbed = |p: &Path, name: &str| -> PathBuf {
        let t = jws_core::text::read_text(p).unwrap();
        let out: Vec<String> = t
            .lines()
            .map(|l| {
                let n = l.len() - l.trim_start_matches(' ').len();
                format!("{}{}", "\t".repeat(n), &l[n..])
            })
            .collect();
        let dest = tmp.join(name);
        std::fs::write(&dest, out.join("\r\n")).unwrap();
        dest
    };
    let mut src = poc_sources(&game);
    src.weapons = tabbed(&src.weapons, "weapons.ymt");
    src.order_sources[0] = src.weapons.clone();
    src.archetypes = tabbed(&src.archetypes, "weaponarchetypes.meta");
    src.components = tabbed(&src.components, "weaponcomponents.meta");
    src.qs_items = tabbed(&src.qs_items, "quickselectitems.ymt");
    src.catalog = tabbed(&src.catalog, "catalog_sp.ymt");
    src.txdchain_ref = src.txdchain_ref.as_deref().map(|p| tabbed(p, "weapontxdchain.ymt"));
    src.qs_slots_ref = src.qs_slots_ref.as_deref().map(|p| tabbed(p, "quickselectslots.ymt"));
    let b = build(&src, &[tommygun(&game)], &poc_packaging()).expect("build from tab-indented files");
    let squash = |b: Vec<u8>| -> Vec<u8> { b.into_iter().filter(|c| !c.is_ascii_whitespace()).collect() };
    let mut problems = vec![];
    for (rel, data) in &b.files {
        if is_new_in_03(rel) {
            continue;
        }
        let ours = squash(unmarked(data.bytes().unwrap()));
        match std::fs::read(golden.join(rel)).map(|g| squash(golden_as_now(rel, g))) {
            Ok(theirs) if theirs == ours => {}
            Ok(_) => problems.push(format!("{rel} differs")),
            Err(_) => problems.push(format!("{rel} is not in the golden build")),
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(problems.is_empty(), "{} problem(s):\n{}", problems.len(), problems.join("\n"));
}

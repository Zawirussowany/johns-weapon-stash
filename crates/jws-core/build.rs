//! Takes the hash of the developer's debug password (debug.rs) from `private/debug-password.txt`,
//! which `scripts/set-debug-password.py` writes and which is not part of the public source. It's
//! embedded masked, so it isn't readable as text in the program. Without the file there's no switch.
//!
//! Also tells keyread.rs whether the game plugin is built (`plugin/build.sh`, not part of the source):
//! outside Windows the app carries it, and a build without it says how to add it.

use std::path::PathBuf;

/// Must match `debug::MASK`.
const MASK: &[u8] = b"John's Weapon Stash / Blackwater 1899";

fn main() {
    let app = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let private = app.join("private");
    // the folder always exists (it holds a README), so watching it doesn't rerun this on every build
    println!("cargo:rerun-if-changed={}", private.display());
    println!("cargo:rerun-if-changed=build.rs");

    println!("cargo:rustc-check-cfg=cfg(jws_plugin)");
    // like private/, plugin/ always exists, and plugin/build.sh writes into it
    println!("cargo:rerun-if-changed={}", app.join("plugin").display());
    let plugin = app.join("plugin/build/JohnsWeaponStash.asi");
    if plugin.is_file() {
        println!("cargo:rustc-cfg=jws_plugin");
        println!("cargo:rustc-env=JWS_PLUGIN={}", plugin.display());
    }

    let Ok(text) = std::fs::read_to_string(private.join("debug-password.txt")) else { return };
    let line = text.trim();
    let parts: Vec<&str> = line.split('$').collect();
    let hex_ok = |s: &str| !s.is_empty() && s.len().is_multiple_of(2) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if parts.len() != 4 || parts[0] != "pbkdf2-sha256" || parts[1].parse::<u32>().is_err() || !hex_ok(parts[2]) || !hex_ok(parts[3]) {
        panic!("private/debug-password.txt isn't in the form scripts/set-debug-password.py writes; run it again");
    }
    let masked: String = line.bytes().enumerate().map(|(i, b)| format!("{:02x}", b ^ MASK[i % MASK.len()])).collect();
    println!("cargo:rustc-env=JWS_DEBUG_HASH={masked}");
}

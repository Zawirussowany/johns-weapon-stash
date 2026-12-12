//! The developer's switch that skips the proof check before an AI fix (ai/proof.rs), for testing.
//!
//! It opens only with a password. The build keeps just a salted PBKDF2-SHA256 hash of it, from
//! `private/debug-password.txt` (see build.rs and scripts/set-debug-password.py), so the password
//! itself is in no file and no program. A build made without that file has no switch at all.

use anyhow::{bail, Result};
use sha2::Sha256;

/// Must match build.rs.
const MASK: &[u8] = b"John's Weapon Stash / Blackwater 1899";

/// The masked hash the build embedded, if it had one.
const EMBEDDED: Option<&str> = option_env!("JWS_DEBUG_HASH");

/// Proof that the password was given. Only [`unlock`] makes one.
#[derive(Debug, Clone)]
pub struct Grant(());

impl Grant {
    /// Leave to run an AI fix without a checked proof.
    pub fn permission(&self) -> crate::ai::proof::Permission {
        crate::ai::proof::Permission::debug()
    }
}

/// Check the password; the switch is on while the returned grant is kept.
pub fn unlock(password: &str) -> Result<Grant> {
    let Some(stored) = EMBEDDED.and_then(unmask) else {
        bail!("This build has no debug switch.");
    };
    if !verify(&stored, password) {
        bail!("Wrong password.");
    }
    Ok(Grant(()))
}

fn unmask(hex: &str) -> Option<String> {
    let bytes = decode_hex(hex)?;
    String::from_utf8(bytes.iter().enumerate().map(|(i, b)| b ^ MASK[i % MASK.len()]).collect()).ok()
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// `pbkdf2-sha256$<iterations>$<salt hex>$<hash hex>` against a password.
fn verify(stored: &str, password: &str) -> bool {
    let p: Vec<&str> = stored.trim().split('$').collect();
    let (4, Some("pbkdf2-sha256")) = (p.len(), p.first().copied()) else { return false };
    let (Ok(rounds), Some(salt), Some(want)) = (p[1].parse::<u32>(), decode_hex(p[2]), decode_hex(p[3])) else {
        return false;
    };
    if rounds == 0 || want.is_empty() || want.len() > 64 {
        return false;
    }
    let mut got = vec![0u8; want.len()];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, rounds, &mut got);
    // every byte compared, so the time taken says nothing about how much of it matched
    got.iter().zip(&want).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_matches_rfc_7914() {
        let mut out = [0u8; 64];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"passwd", b"salt", 1, &mut out);
        let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783");
    }

    #[test]
    fn password_checked_against_the_hash() {
        // made with Python's hashlib.pbkdf2_hmac, as scripts/set-debug-password.py does
        let stored = "pbkdf2-sha256$1000$000102030405060708090a0b0c0d0e0f$123fcb7cbf5b7eb69646ff792dcc04a5132efe6984def3652caac99641522dd6";
        assert!(verify(stored, "test password 123"));
        assert!(!verify(stored, "test password 124"));
        assert!(!verify(stored, ""));
        assert!(!verify("pbkdf2-sha256$1000$zz$00", "test password 123"));
        assert!(!verify("plain$test password 123", "test password 123"));
    }

    #[test]
    fn mask_round_trip() {
        let line = "pbkdf2-sha256$1000$0001$abcd";
        let masked: String = line.bytes().enumerate().map(|(i, b)| format!("{:02x}", b ^ MASK[i % MASK.len()])).collect();
        assert!(!masked.contains("pbkdf2"));
        assert_eq!(unmask(&masked).as_deref(), Some(line));
    }
}

//! Renaming one weapon "family": every name that contains the base token (`springfield`) becomes the
//! same name with the new token (`tommygun`), in matching case.

use crate::hash::joaat;
use crate::lines::first_tag;
use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

pub(crate) static HEX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"0x([0-9A-Fa-f]{8})\b").unwrap());
static MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(<model>)([^<]*)(</model>)").unwrap());
static TXD_NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(<txdName>)([^<]*)(</txdName>)").unwrap());

pub struct Family {
    /// lowercase base tokens: the gun's own (`springfield`) first, then the family names its models
    /// use when those differ (`pumpaction` for the Varmint Rifle's `w_repeater_pumpaction01`)
    pub bases: Vec<String>,
    /// lowercase new token, e.g. `tommygun`
    pub new: String,
    /// lowercase names of the models (drawables) the add-on ships, after renaming
    pub provided: HashSet<String>,
    /// lowercase names of the texture dictionaries the add-on ships, after renaming
    pub textures: HashSet<String>,
    /// joaat -> family name, to resolve `0x...` references
    pub hashes: HashMap<u32, String>,
    tok: Regex,
}

impl Family {
    pub fn new(base_tokens: &[impl AsRef<str>], new_token: &str) -> Self {
        let mut bases: Vec<String> = base_tokens.iter().map(|t| t.as_ref().to_lowercase()).filter(|t| !t.is_empty()).collect();
        bases.dedup();
        // longest first, so a token that starts another one doesn't win where the longer one fits
        let mut alts: Vec<&String> = bases.iter().collect();
        alts.sort_by_key(|t| std::cmp::Reverse(t.len()));
        let pat = alts.iter().map(|t| regex::escape(t)).collect::<Vec<_>>().join("|");
        let tok = Regex::new(&format!("(?i)(?:{pat})")).expect("escaped tokens");
        Family { bases, new: new_token.to_lowercase(), provided: HashSet::new(), textures: HashSet::new(), hashes: HashMap::new(), tok }
    }

    /// The gun's own base token (`springfield`).
    pub fn base(&self) -> &str {
        self.bases.first().map_or("", String::as_str)
    }

    /// Whether `s` contains one of the base tokens (in any case).
    pub fn mentions(&self, s: &str) -> bool {
        self.tok.is_match(s)
    }

    /// A regex alternation of the base tokens in uppercase, for patterns over names.
    pub fn upper_pattern(&self) -> String {
        let alts: Vec<String> = self.bases.iter().map(|t| regex::escape(&t.to_uppercase())).collect();
        format!("(?:{})", alts.join("|"))
    }

    /// Remember every name in `text` that contains a base token.
    pub fn learn(&mut self, text: &str) {
        let b = text.as_bytes();
        let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let mut last_end = 0;
        for m in self.tok.find_iter(text) {
            if m.start() < last_end {
                continue; // another occurrence inside the name we just took
            }
            let mut l = m.start();
            while l > 0 && word(b[l - 1]) {
                l -= 1;
            }
            let mut r = m.end();
            while r < b.len() && word(b[r]) {
                r += 1;
            }
            last_end = r;
            let name = &text[l..r];
            self.hashes.entry(joaat(name)).or_insert_with(|| name.to_owned());
        }
    }

    /// Replace the base tokens with the new one, keeping the case style of each occurrence.
    pub fn rename(&self, s: &str) -> String {
        self.tok
            .replace_all(s, |c: &Captures| {
                let w = &c[0];
                if is_upper(w) {
                    self.new.to_uppercase()
                } else if is_lower(w) {
                    self.new.clone()
                } else {
                    capitalize(&self.new)
                }
            })
            .into_owned()
    }

    /// Resolve `0x...` hashes of known family names back to the names.
    pub fn unhash(&self, s: &str) -> String {
        HEX_RE
            .replace_all(s, |c: &Captures| {
                let h = u32::from_str_radix(&c[1], 16).expect("8 hex digits");
                self.hashes.get(&h).cloned().unwrap_or_else(|| c[0].to_owned())
            })
            .into_owned()
    }

    /// The renamed model name if the add-on ships that model, else the original (vanilla) one.
    pub fn model_ref(&self, name: &str) -> String {
        let new = self.rename(name);
        if self.provided.contains(&new.to_lowercase()) { new } else { name.to_owned() }
    }

    /// The renamed texture dictionary if the add-on ships it, else the original (vanilla) one.
    pub fn txd_ref(&self, name: &str) -> String {
        let new = self.rename(name);
        if self.textures.contains(&new.to_lowercase()) { new } else { name.to_owned() }
    }

    /// Clone lines: resolve family hashes and rename family names; `<model>` values only point at the
    /// renamed model when the add-on ships it, and `<txdName>` values at the renamed dictionary when
    /// it ships that.
    pub fn clone_lines(&self, lines: &[&str]) -> Vec<String> {
        lines
            .iter()
            .map(|l| match first_tag(l) {
                Some("model") => MODEL_RE
                    .replace_all(l, |c: &Captures| format!("{}{}{}", &c[1], self.model_ref(&self.unhash(&c[2])), &c[3]))
                    .into_owned(),
                Some(t) if t.eq_ignore_ascii_case("txdName") => TXD_NAME_RE
                    .replace_all(l, |c: &Captures| format!("{}{}{}", &c[1], self.txd_ref(&self.unhash(&c[2])), &c[3]))
                    .into_owned(),
                _ => self.rename(&self.unhash(l)),
            })
            .collect()
    }
}

/// Python's `str.isupper()`.
fn is_upper(s: &str) -> bool {
    let mut cased = false;
    for c in s.chars() {
        if c.is_lowercase() {
            return false;
        }
        cased |= c.is_uppercase();
    }
    cased
}

/// Python's `str.islower()`.
fn is_lower(s: &str) -> bool {
    let mut cased = false;
    for c in s.chars() {
        if c.is_uppercase() {
            return false;
        }
        cased |= c.is_lowercase();
    }
    cased
}

/// Python's `str.capitalize()`.
fn capitalize(s: &str) -> String {
    let mut cs = s.chars();
    match cs.next() {
        Some(f) => f.to_uppercase().chain(cs.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_keeps_case_style() {
        let f = Family::new(&["springfield"], "tommygun");
        assert_eq!(f.rename("WEAPON_RIFLE_SPRINGFIELD"), "WEAPON_RIFLE_TOMMYGUN");
        assert_eq!(f.rename("w_rifle_springfield01+hi.ytd"), "w_rifle_tommygun01+hi.ytd");
        assert_eq!(f.rename("Springfield Rifle"), "Tommygun Rifle");
    }

    #[test]
    fn learn_and_unhash() {
        let mut f = Family::new(&["springfield"], "tommygun");
        f.provided.insert("w_rifle_tommygun01".to_string());
        f.learn("<a>slot_rifle_springfield</a> <b>W_RIFLE_SPRINGFIELD01</b> other_name");
        assert_eq!(f.hashes.len(), 2);
        assert_eq!(f.unhash("<Slot>0xB72C428A</Slot>"), "<Slot>slot_rifle_springfield</Slot>");
        assert_eq!(f.model_ref("W_RIFLE_SPRINGFIELD01"), "W_RIFLE_TOMMYGUN01");
        assert_eq!(f.model_ref("W_RIFLE_SPRINGFIELD01_SIGHT9"), "W_RIFLE_SPRINGFIELD01_SIGHT9");
        let out = f.clone_lines(&["  <model>W_RIFLE_SPRINGFIELD01</model>\n", "  <x>slot_rifle_springfield</x>\n"]);
        assert_eq!(out, vec!["  <model>W_RIFLE_TOMMYGUN01</model>\n", "  <x>slot_rifle_tommygun</x>\n"]);
        // a texture dictionary is only renamed when the add-on ships it
        let lines = ["  <txdName>W_RIFLE_SPRINGFIELD01</txdName>\n"];
        assert_eq!(f.clone_lines(&lines), lines);
        f.textures.insert("w_rifle_tommygun01".to_string());
        assert_eq!(f.clone_lines(&lines), ["  <txdName>W_RIFLE_TOMMYGUN01</txdName>\n"]);
    }

    #[test]
    fn several_family_names() {
        // the Varmint Rifle's models are named after the pump-action, not after the gun
        let mut f = Family::new(&["varmint", "pumpaction"], "marlin");
        assert_eq!(f.rename("WEAPON_RIFLE_VARMINT"), "WEAPON_RIFLE_MARLIN");
        assert_eq!(f.rename("w_repeater_pumpaction01_sight1"), "w_repeater_marlin01_sight1");
        assert_eq!(f.rename("COMPONENT_REPEATER_PUMPACTION_SIGHT_1"), "COMPONENT_REPEATER_MARLIN_SIGHT_1");
        assert!(f.mentions("rifle_varmint") && f.mentions("W_REPEATER_PUMPACTION01") && !f.mentions("W_RIFLE_SPRINGFIELD01"));
        f.learn("<a>W_REPEATER_PUMPACTION01_CLIP1</a> <b>SLOT_RIFLE_VARMINT</b>");
        assert_eq!(f.hashes.len(), 2);
        assert_eq!(f.base(), "varmint");
        assert_eq!(f.upper_pattern(), "(?:VARMINT|PUMPACTION)");
        // the longer of two overlapping tokens wins
        let g = Family::new(&["pump", "pumpaction"], "new");
        assert_eq!(g.rename("w_shotgun_pumpaction01"), "w_shotgun_new01");
    }
}

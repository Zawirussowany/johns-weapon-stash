//! RAGE `joaat` (Jenkins one-at-a-time) hash, used for names in RDR2 data files.

/// Hash of a name as the game computes it (the name is lowercased first).
pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for b in s.to_lowercase().bytes() {
        h = h.wrapping_add(b as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Hash of a name exactly as written (how the game's parser hashes struct and member names).
pub fn joaat_literal(s: &str) -> u32 {
    let mut h: u32 = 0;
    for b in s.bytes() {
        h = h.wrapping_add(b as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// The `0x1234ABCD` form used for unresolved names in exported .ymt/.meta files.
pub fn hexhash(s: &str) -> String {
    format!("0x{:08X}", joaat(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        // values from the POC's Python implementation and the game's own data
        assert_eq!(joaat("WEAPON_RIFLE_SPRINGFIELD"), 0x63F4_6DE6);
        assert_eq!(joaat("slot_rifle_springfield"), 0xB72C_428A); // <Slot> of the Springfield in weapons.ymt
        assert_eq!(joaat("w_rifle_tommygun01"), 0x6764_94BC);
        assert_eq!(joaat(""), 0);
        assert_eq!(joaat("Zażółć"), 0x20A2_BA8B);
        assert_eq!(hexhash("slot_rifle_springfield"), "0xB72C428A");
    }
}

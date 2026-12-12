//! TFIT2-CBC, the cipher of RDR2's PC archives.
//!
//! Ported from rage-cli by VIRUXE (`src/rdr2/crypto.rs`, public domain / Unlicense), whose format
//! reference is librdr3 by Dylan Ascencio (MIT, see `LICENSE.librdr3`). No key material is in this
//! source: the game's keys and cipher tables are read from the player's own running game (by the
//! stash's game plugin) and stored on their PC. What ships here are fingerprints that recognise them.

use super::ids::{CONTEXT_IDS, IV_ID, KEY_IDS};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;

const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~";
const FACTOR: u32 = 0x9E37_79B1;

/// (length, multiplicative hash, CRC-64) of a secret: recognises it without revealing it.
pub fn fingerprint(bytes: &[u8]) -> [u8; 16] {
    let hash = bytes.iter().fold(0u32, |h, b| h.wrapping_add(*b as u32).wrapping_mul(FACTOR));
    let mut crc = !0u64;
    for b in bytes {
        crc ^= *b as u64;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xC96C_5795_D787_0F42u64 & 0u64.wrapping_sub(crc & 1));
        }
    }
    let mut id = [0u8; 16];
    id[..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    id[4..8].copy_from_slice(&hash.to_le_bytes());
    id[8..].copy_from_slice(&(!crc).to_le_bytes());
    id
}

pub fn decode_id(id: &str) -> [u8; 16] {
    let mut result = [0; 16];
    for (src, dst) in id.as_bytes().as_chunks::<5>().0.iter().zip(result.as_chunks_mut::<4>().0.iter_mut()) {
        let n = src.iter().fold(0u32, |n, c| {
            n.wrapping_mul(85).wrapping_add(ALPHABET.iter().position(|x| x == c).expect("id alphabet") as u32)
        });
        dst.copy_from_slice(&n.to_be_bytes());
    }
    result
}

/// Every secret's fingerprint: the archive keys, the cipher tables and the IV.
pub fn all_ids() -> Vec<[u8; 16]> {
    KEY_IDS.iter().chain(CONTEXT_IDS.iter()).chain(std::iter::once(&IV_ID)).map(|s| decode_id(s)).collect()
}

/// Find the secrets with the given fingerprints in `data` (an executable or memory), at any offset.
pub fn find_secrets<'a>(data: &'a [u8], ids: &[[u8; 16]]) -> Vec<&'a [u8]> {
    let mut by_size: HashMap<usize, IdsByHash> = HashMap::new();
    for id in ids {
        let size = u32::from_le_bytes(id[..4].try_into().unwrap()) as usize;
        let hash = u32::from_le_bytes(id[4..8].try_into().unwrap());
        by_size.entry(size).or_default().entry(hash).or_default().push(*id);
    }
    let groups: Vec<(usize, IdsByHash)> = by_size.into_iter().collect();
    std::thread::scope(|s| {
        let handles: Vec<_> = groups
            .into_iter()
            .map(|(size, wanted)| s.spawn(move || scan_size(data, size, wanted)))
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// Ids of one size, by the hash they're looked up with.
type IdsByHash = HashMap<u32, Vec<[u8; 16]>>;

fn scan_size(data: &[u8], size: usize, mut wanted: IdsByHash) -> Vec<&[u8]> {
    let mut found = Vec::new();
    if size == 0 || size > data.len() {
        return found;
    }
    let factor = FACTOR.wrapping_pow(size as u32);
    let mut hash = data[..size].iter().fold(0u32, |h, b| h.wrapping_add(*b as u32).wrapping_mul(FACTOR));
    for start in 0..=data.len() - size {
        if let Some(candidates) = wanted.get(&hash) {
            let bytes = &data[start..start + size];
            if candidates.contains(&fingerprint(bytes)) {
                found.push(bytes);
                wanted.remove(&hash); // each secret is unique
                if wanted.is_empty() {
                    break;
                }
            }
        }
        if start + size < data.len() {
            hash = hash
                .wrapping_sub((data[start] as u32).wrapping_mul(factor))
                .wrapping_add(data[start + size] as u32)
                .wrapping_mul(FACTOR);
        }
    }
    found
}

/// The pieces of a store (or several stores joined) that are real secrets, each once.
pub fn find_secrets_in_store(mut data: &[u8]) -> Vec<&[u8]> {
    let wanted: std::collections::HashSet<[u8; 16]> = all_ids().into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    while data.len() >= 4 {
        let size = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let Some(bytes) = data.get(4..4 + size) else { break };
        let f = fingerprint(bytes);
        if wanted.contains(&f) && seen.insert(f) {
            out.push(bytes);
        }
        data = &data[4 + size..];
    }
    out
}

/// The secrets as stored on disk: repeated little-endian length + bytes (Swage/librdr3's format).
pub fn store_bytes(found: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for b in found {
        out.extend((b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    }
    out
}

struct Block {
    masks: Vec<u64>,
    xor: usize,
}

struct Round {
    lookup: Vec<u64>,
    blocks: Vec<Block>,
}

/// Keys and cipher tables for decrypting RDR2 PC archives.
pub struct Keys {
    keys: HashMap<u16, Vec<u64>>,
    init: Vec<u64>,
    rounds: Vec<Round>,
    masks: Vec<u64>,
    end: Vec<u8>,
    xor: Vec<u8>,
    iv: [u8; 16],
}

fn words(data: &[u8]) -> Vec<u64> {
    data.as_chunks::<8>().0.iter().map(|v| u64::from_le_bytes(*v)).collect()
}

/// What a secrets store holds, for messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreCount {
    pub keys: usize,
    pub tables: usize,
    pub iv: bool,
}

pub fn count_store(mut data: &[u8]) -> StoreCount {
    let mut have = std::collections::HashSet::new();
    while data.len() >= 4 {
        let size = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let Some(bytes) = data.get(4..4 + size) else { break };
        have.insert(fingerprint(bytes));
        data = &data[4 + size..];
    }
    StoreCount {
        keys: KEY_IDS.iter().filter(|i| have.contains(&decode_id(i))).count(),
        tables: CONTEXT_IDS.iter().filter(|i| have.contains(&decode_id(i))).count(),
        iv: have.contains(&decode_id(IV_ID)),
    }
}

impl Keys {
    pub fn from_store(mut data: &[u8]) -> Result<Self> {
        let mut store: HashMap<[u8; 16], &[u8]> = HashMap::new();
        while !data.is_empty() {
            if data.len() < 4 {
                bail!("the key file is cut short");
            }
            let size = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
            data = &data[4..];
            let bytes = data.get(..size).context("the key file is cut short")?;
            if size == 0 || size > 32768 {
                bail!("the key file is damaged (a piece of {size} bytes)");
            }
            store.insert(fingerprint(bytes), bytes);
            data = &data[size..];
        }
        let get = |id: &str| -> Result<&[u8]> {
            store.get(&decode_id(id)).copied().context("the key file is missing a piece of the cipher tables")
        };
        let mut keys = HashMap::new();
        for (i, id) in KEY_IDS.iter().enumerate() {
            if let Some(data) = store.get(&decode_id(id)) {
                let tag = match i {
                    163 => 0xC0,
                    164 => 0xC5,
                    165 => 0xC6,
                    _ => i as u16,
                };
                keys.insert(tag, words(data));
            }
        }
        let mut ids = CONTEXT_IDS.iter();
        let mut next = || get(ids.next().expect("565 table ids"));
        let init = words(next()?);
        let mut rounds = Vec::with_capacity(17);
        for _ in 0..17 {
            let lookup = words(next()?);
            let mut blocks = Vec::with_capacity(16);
            for _ in 0..16 {
                let masks = words(next()?);
                let xor = u32::from_le_bytes(next()?.try_into().context("cipher table piece size")?) as usize;
                if xor >= 4096 {
                    bail!("the key file is damaged (round xor)");
                }
                blocks.push(Block { masks, xor });
            }
            rounds.push(Round { lookup, blocks });
        }
        let masks = words(next()?);
        let end = next()?.to_vec();
        let xor = next()?.to_vec();
        let iv = get(IV_ID)?.try_into().context("IV size")?;
        Ok(Self { keys, init, rounds, masks, end, xor, iv })
    }

    /// Use a key block for a tag the fingerprint list doesn't cover.
    pub fn add_key(&mut self, tag: u16, block: &[u8]) {
        self.keys.insert(tag, words(block));
    }

    pub fn has_key(&self, tag: u16) -> bool {
        tag == 0xFF || self.keys.contains_key(&tag)
    }

    pub fn key_count(&self) -> usize {
        self.keys.len()
    }

    pub fn decrypt(&self, tag: u16, data: &mut [u8]) -> Result<()> {
        self.decrypt_ranges(tag, data, &[(0, data.len())])
    }

    /// CBC whose chain carries on between the encrypted ranges; bytes outside them are stored in the
    /// clear, and a partial final block is left as stored.
    pub fn decrypt_ranges(&self, tag: u16, data: &mut [u8], ranges: &[(usize, usize)]) -> Result<()> {
        if tag == 0xFF {
            return Ok(());
        }
        let key = self.keys.get(&tag).with_context(|| format!("no key 0x{tag:02X} for this archive"))?;
        let mut iv = self.iv;
        for &(start, end) in ranges {
            let range = data.get_mut(start..end).context("encrypted range outside the data")?;
            for block in range.as_chunks_mut::<16>().0 {
                let ciphertext: [u8; 16] = *block;
                let plain = self.block(key, ciphertext);
                for i in 0..16 {
                    block[i] = plain[i] ^ iv[i];
                }
                iv = ciphertext;
            }
        }
        Ok(())
    }

    fn block(&self, key: &[u64], data: [u8; 16]) -> [u8; 16] {
        const MIX: [usize; 16] = [0, 1, 1, 0, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0];
        let mut state = [0u64; 2];
        for i in 0..16 {
            state[i / 8] ^= self.init[i * 256 + data[i] as usize];
        }
        for (ri, round) in self.rounds.iter().enumerate() {
            let halves = [splat(&state[0].to_le_bytes()), splat(&state[1].to_le_bytes())];
            state = [key[(ri + 1) * 2], key[(ri + 1) * 2 + 1]];
            for i in 0..16 {
                let half = if ri < 2 || ri == 16 { i / 8 } else { MIX[i] };
                let block = &round.blocks[i];
                let (mut lo, mut hi) = (0u64, 0u64);
                for j in 0..8 {
                    lo ^= block.masks[8 + j] & halves[half][j];
                    hi ^= block.masks[j] & halves[half][j];
                }
                lo ^= lo >> 1;
                lo ^= lo >> 2;
                lo ^= lo >> 4;
                lo &= 0x0101_0101_0101_0101;
                lo |= lo >> 7;
                lo |= lo >> 14;
                lo |= lo >> 28;
                hi ^= hi << 1;
                hi ^= hi >> 2;
                hi ^= hi >> 4;
                hi &= 0x0202_0202_0202_0202;
                hi |= hi << 7;
                hi |= hi >> 14;
                state[i / 8] ^= round.lookup[((lo & 0xFF) ^ (hi & 0xF00)) as usize ^ block.xor];
            }
        }
        let halves = [splat(&state[0].to_le_bytes()), splat(&state[1].to_le_bytes())];
        let mut out = [0; 16];
        for i in 0..16 {
            let mut v = 0u64;
            for j in 0..8 {
                v ^= self.masks[i * 8 + j] & halves[i / 8][j];
            }
            v ^= v >> 1;
            v ^= v >> 2;
            v ^= v >> 4;
            v &= 0x0101_0101_0101_0101;
            v |= v >> 7;
            v |= v >> 14;
            v |= v >> 28;
            out[i] = self.end[i * 256 + ((v as u8) ^ self.xor[i]) as usize];
        }
        out
    }
}

fn splat(bytes: &[u8]) -> [u64; 8] {
    std::array::from_fn(|i| 0x0101_0101_0101_0101u64 * bytes[7 - i] as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Keys, Vec<u8>) {
        let mut seed = 0x0123_4567_89ab_cdefu64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let init = (0..4096).map(|_| next()).collect();
        let rounds = (0..17)
            .map(|_| {
                let lookup = (0..4096).map(|_| next()).collect();
                let blocks = (0..16)
                    .map(|_| Block { masks: (0..16).map(|_| next()).collect(), xor: (next() & 4095) as usize })
                    .collect();
                Round { lookup, blocks }
            })
            .collect();
        let masks = (0..128).map(|_| next()).collect();
        let end = (0..4096).map(|_| next() as u8).collect();
        let xor = (0..16).map(|_| next() as u8).collect();
        let key = (0..36).map(|_| next()).collect();
        let iv = std::array::from_fn(|_| next() as u8);
        let input = (0..48).map(|_| next() as u8).collect();
        (Keys { keys: HashMap::from([(12, key)]), init, rounds, masks, end, xor, iv }, input)
    }

    #[test]
    fn matches_the_swage_reference_vector() {
        // synthetic tables and key (xorshift64, seed 0x0123456789abcdef), from rage-cli's test;
        // no game data in it
        let (keys, mut input) = fixture();
        keys.decrypt(12, &mut input).unwrap();
        let hex: String = input.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "7ca4cb0e02231b1104cd124042926efa70698c6194cd1425502cd9214f30f2bb0ee415e825e3ccfa7e9522cb00c26c3d"
        );
    }

    #[test]
    fn cbc_carries_on_between_ranges() {
        let (keys, input) = fixture();
        let mut contiguous = input.clone();
        keys.decrypt(12, &mut contiguous).unwrap();
        let mut strided = input[..16].to_vec();
        strided.extend([0xA5; 32]);
        strided.extend(&input[16..]);
        strided.extend([0x55; 3]);
        keys.decrypt_ranges(12, &mut strided, &[(0, 16), (48, 83)]).unwrap();
        assert_eq!(&strided[..16], &contiguous[..16]);
        assert_eq!(&strided[16..48], &[0xA5; 32]);
        assert_eq!(&strided[48..80], &contiguous[16..]);
        assert_eq!(&strided[80..], &[0x55; 3]);
    }

    #[test]
    fn fingerprints_and_scanner() {
        let id = decode_id(KEY_IDS[0]);
        assert_eq!(u32::from_le_bytes(id[..4].try_into().unwrap()), 288);
        let id = fingerprint(b"123456789");
        assert_eq!(u64::from_le_bytes(id[8..].try_into().unwrap()), 0x995D_C9BB_DF19_39FA);
        let data = b"padding\0secret-one\0another-secret\0secret-one\0";
        let found = find_secrets(data, &[fingerprint(b"secret-one"), fingerprint(b"another-secret")]);
        assert_eq!(found.len(), 2);
        assert!(Keys::from_store(&[1, 0, 0, 0]).is_err());
    }
}

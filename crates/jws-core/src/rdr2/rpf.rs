//! RDR2's RPF8 archives: a header, an encrypted table of 24-byte entries (each file named only by a
//! hash), then the files, stored whole or Deflate/Oodle-compressed, often encrypted in strides.
//!
//! Entry layout and stride rules ported from rage-cli by VIRUXE (Unlicense), after librdr3
//! (MIT). Files are read with positioned reads, so an 8 GB archive costs only its table in memory.

use super::crypto::Keys;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const RPF8_MAGIC: u32 = 0x5250_4638; // "8FPR" on disk
pub const RSC8_MAGIC: u32 = 0x3843_5352; // "RSC8"
const TOC_AT: u64 = 0x110;

/// Read exactly `buf.len()` bytes at `off`.
pub fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        f.read_exact_at(buf, off)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            let n = f.seek_read(&mut buf[done..], off + done as u64)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub a: u64,
    pub b: u64,
    pub c: u64,
}

impl Entry {
    /// Hash of the entry's name (which names, exactly, is worked out by [`super::names`]).
    pub fn name_hash(&self) -> u32 {
        self.a as u32
    }
    fn cipher_config(&self) -> u8 {
        (self.a >> 32) as u8
    }
    pub fn key_tag(&self) -> u16 {
        (self.a >> 40) as u8 as u16
    }
    pub fn ext_id(&self) -> u8 {
        (self.a >> 48) as u8
    }
    pub fn is_resource(&self) -> bool {
        self.a & (1 << 56) != 0
    }
    fn signed(&self) -> bool {
        self.a & (1 << 57) != 0
    }
    pub fn disk_size(&self) -> u64 {
        (self.b & 0xFFF_FFFF) << 4
    }
    pub fn offset(&self) -> u64 {
        ((self.b >> 28) & 0x7FFF_FFFF) << 4
    }
    pub fn compressor(&self) -> u8 {
        (self.b >> 59) as u8
    }
    /// Size once unpacked (for a resource: its system plus graphics sections).
    pub fn size(&self) -> u64 {
        if self.is_resource() { (self.c & 0xFFFF_FFF0) + ((self.c >> 32) & 0xFFFF_FFF0) } else { self.c }
    }
    pub fn extension(&self) -> &'static str {
        extension(self.ext_id())
    }
    /// The resource's version and section flags (system, graphics).
    pub fn resource_flags(&self) -> (u32, u32, u32) {
        let version = ((self.c as u32 & 0xF) << 4) | ((self.c >> 32) as u32 & 0xF);
        (version, self.c as u32, (self.c >> 32) as u32)
    }
}

pub fn extension(id: u8) -> &'static str {
    const BASE: [&str; 14] = ["rpf", "ymf", "ydr", "yft", "ydd", "ytd", "ybn", "ybd", "ypd", "ybs", "ysd", "ymt", "ysc", "ycs"];
    const EXTRA: [&str; 24] = [
        "mrf", "cut", "gfx", "ycd", "yld", "ypmd", "ypm", "yed", "ypt", "ymap", "ytyp", "ych", "yldb", "yjd", "yad", "ynv",
        "yhn", "ypl", "ynd", "yvr", "ywr", "ynh", "yfd", "yas",
    ];
    BASE.get(id as usize).or_else(|| id.checked_sub(64).and_then(|i| EXTRA.get(i as usize))).copied().unwrap_or("bin")
}

/// An RPF8 archive: a whole file, or one stored inside another archive.
pub struct Archive {
    pub path: PathBuf,
    file: Arc<File>,
    /// where the archive starts in `file`
    base: u64,
    len: u64,
    pub tag: u16,
    pub entries: Vec<Entry>,
    index: HashMap<u32, Vec<usize>>,
}

impl Archive {
    pub fn open(path: &Path, keys: Option<&Keys>) -> Result<Archive> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let len = file.metadata()?.len();
        Self::open_in(Arc::new(file), path.to_path_buf(), 0, len, keys)
    }

    fn open_in(file: Arc<File>, path: PathBuf, base: u64, len: u64, keys: Option<&Keys>) -> Result<Archive> {
        let mut head = [0u8; 16];
        read_at(&file, &mut head, base).with_context(|| format!("reading {}", path.display()))?;
        if u32::from_le_bytes(head[0..4].try_into().unwrap()) != RPF8_MAGIC {
            bail!("{} is not an RDR2 archive", path.display());
        }
        let count = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64;
        let tag = u16::from_le_bytes(head[12..14].try_into().unwrap());
        let platform = u16::from_le_bytes(head[14..16].try_into().unwrap());
        if platform != b'y' as u16 {
            bail!("{} isn't from the PC version of the game", path.display());
        }
        let toc_len = count.checked_mul(24).filter(|n| TOC_AT + n <= len).context("archive table out of range")?;
        let mut toc = vec![0u8; toc_len as usize];
        read_at(&file, &mut toc, base + TOC_AT)?;
        if tag != 0xFF {
            let keys = keys.context("this archive is encrypted and the game's keys haven't been read yet")?;
            keys.decrypt(tag, &mut toc)?;
        }
        let mut entries = Vec::with_capacity(count as usize);
        let mut index: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, rec) in toc.as_chunks::<24>().0.iter().enumerate() {
            let e = Entry {
                a: u64::from_le_bytes(rec[0..8].try_into().unwrap()),
                b: u64::from_le_bytes(rec[8..16].try_into().unwrap()),
                c: u64::from_le_bytes(rec[16..24].try_into().unwrap()),
            };
            if e.offset() + e.disk_size() > len {
                bail!("{}: an entry lies outside the archive (wrong keys for this game version?)", path.display());
            }
            index.entry(e.name_hash()).or_default().push(i);
            entries.push(e);
        }
        Ok(Archive { path, file, base, len, tag, entries, index })
    }

    /// Entries whose name hashes to `hash`.
    pub fn find(&self, hash: u32) -> impl Iterator<Item = (usize, &Entry)> {
        self.index.get(&hash).into_iter().flatten().map(|&i| (i, &self.entries[i]))
    }

    /// An archive stored in this one.
    pub fn open_nested(&self, index: usize, keys: Option<&Keys>) -> Result<Archive> {
        let e = self.entries.get(index).context("entry out of range")?;
        if e.ext_id() != 0 || e.compressor() != 0 {
            bail!("entry {index} of {} is not a stored archive", self.path.display());
        }
        let name = self.path.join(format!("{:08X}.rpf", e.name_hash()));
        Self::open_in(self.file.clone(), name, self.base + e.offset(), e.disk_size(), keys)
    }

    /// The bytes as stored, before decryption and decompression.
    fn stored(&self, e: &Entry) -> Result<Vec<u8>> {
        let mut raw = vec![0u8; e.disk_size() as usize];
        read_at(&self.file, &mut raw, self.base + e.offset())?;
        Ok(raw)
    }

    /// A file's contents. A resource comes back with a 16-byte RSC8 header in front of its
    /// system and graphics sections.
    pub fn read(&self, index: usize, keys: Option<&Keys>) -> Result<Vec<u8>> {
        let e = *self.entries.get(index).context("entry out of range")?;
        let mut raw = self.stored(&e)?;
        if e.signed() {
            let n = raw.len().checked_sub(0x100).context("signature cut short")?;
            raw.truncate(n);
        }
        if e.is_resource() {
            raw.drain(..16.min(raw.len()));
        }
        let size = e.size() as usize;
        let tag = e.key_tag();
        if tag != 0xFF {
            let keys = keys.context("this file is encrypted and the game's keys haven't been read yet")?;
            let chunk = if e.is_resource() {
                if e.compressor() != 0 { 0x80000 } else { size }
            } else if e.compressor() != 0 {
                0x2000
            } else {
                0x1000
            };
            let n = raw.len();
            let ranges: Vec<(usize, usize)> =
                cipher_ranges(e.cipher_config(), n, chunk).into_iter().map(|(s, t)| (s.min(n), t.min(n))).collect();
            keys.decrypt_ranges(tag, &mut raw, &ranges)?;
        }
        let payload = decompress(e.compressor(), &raw, size)?;
        if !e.is_resource() {
            return Ok(payload);
        }
        let (version, sys, gfx) = e.resource_flags();
        let mut out = Vec::with_capacity(16 + payload.len());
        for v in [RSC8_MAGIC, version | 0x1F00, sys, gfx] {
            out.extend(v.to_le_bytes());
        }
        out.extend(payload);
        Ok(out)
    }

    /// the archive file's size in bytes (not a count of entries, so no `is_empty`)
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u64 {
        self.len
    }
}

pub fn decompress(compressor: u8, input: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(size).context("file too large")?;
    match compressor {
        0 => out.extend_from_slice(input.get(..size).context("stored file cut short")?),
        1 => {
            flate2::read::DeflateDecoder::new(input)
                .take(size as u64 + 1)
                .read_to_end(&mut out)
                .context("Deflate data is damaged")?;
        }
        2 => {
            out.resize(size, 0);
            let n = oozextract::Extractor::new().read_from_slice(input, &mut out).context("Oodle data is damaged")?;
            if n != size {
                bail!("Oodle size mismatch: expected {size}, got {n}");
            }
        }
        c => bail!("unknown compression {c}"),
    }
    if out.len() != size {
        bail!("unpacked size mismatch: expected {size}, got {}", out.len());
    }
    Ok(out)
}

/// The encrypted byte ranges of a stored file: a head, fixed-length blocks at a stride, and the
/// last 1 KiB.
fn cipher_ranges(config: u8, size: usize, chunk: usize) -> Vec<(usize, usize)> {
    let head = if config & 3 == 0 { 0 } else { 0x400 << ((config & 3) * 2) };
    let len_bits = (config >> 2) & 7;
    let length = if len_bits == 0 { 0 } else { 0x400 << len_bits };
    let stride = if len_bits == 0 { 0 } else { (((config >> 5) & 7) as usize + 1) << 16 };
    let tail = size.saturating_sub(0x400);
    let mut result = Vec::new();
    let mut offset = head.min(size);
    if offset > 0 {
        result.push((0, offset));
    }
    if head < tail {
        if stride != 0 {
            if stride == chunk && tail < stride && stride < size {
                offset = stride;
            } else {
                let mut block = if offset != 0 { stride } else { 0 };
                while block + length <= tail {
                    let start = block.max(offset);
                    let end = (block + length).min(size);
                    if start < end {
                        result.push((start, end));
                        offset = end;
                    }
                    block += stride;
                }
            }
        }
        let start = tail.max(offset);
        if start < size {
            result.push((start, size));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strided_ranges() {
        assert!(cipher_ranges(0, 512, 0x2000).is_empty());
        assert!(cipher_ranges(0, 1024, 0x2000).is_empty());
        assert_eq!(cipher_ranges(0, 2048, 0x2000), [(1024, 2048)]);
        assert_eq!(cipher_ranges(1, 512, 0x2000), [(0, 512)]);
        assert_eq!(cipher_ranges(4, 0x30000, 0x2000), [(0, 0x800), (0x10000, 0x10800), (0x20000, 0x20800), (0x2FC00, 0x30000)]);
        assert_eq!(cipher_ranges(4, 0x10010, 0x10000), [(0x10000, 0x10010)]);
    }
}

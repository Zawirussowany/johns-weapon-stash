//! Lossless text I/O and Python-compatible line splitting.
//!
//! Game data files are edited as text so that everything we don't touch stays byte-identical.
//! A UTF-8 BOM is dropped on read (the game doesn't need it); bytes that are not valid UTF-8 are
//! carried through unchanged, like Python's `surrogateescape`.

use anyhow::{Context, Result};
use std::path::Path;

/// Invalid UTF-8 bytes 0x80..=0xFF are held as the private-use characters U+10FF80..=U+10FFFF.
const ESC: u32 = 0x10_FF00;

pub fn decode(raw: &[u8]) -> String {
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => {
            let mut out = String::with_capacity(raw.len() + 16);
            for chunk in raw.utf8_chunks() {
                out.push_str(chunk.valid());
                for &b in chunk.invalid() {
                    out.push(char::from_u32(ESC + b as u32).expect("U+10FF80..=U+10FFFF are valid"));
                }
            }
            out
        }
    }
}

pub fn encode(s: &str) -> Vec<u8> {
    // escaped bytes are 4-byte UTF-8 sequences that start with 0xF4
    if !s.as_bytes().contains(&0xF4) {
        return s.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(s.len());
    let mut buf = [0u8; 4];
    for c in s.chars() {
        let u = c as u32;
        if (ESC + 0x80..=ESC + 0xFF).contains(&u) {
            out.push((u - ESC) as u8);
        } else {
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    out
}

pub fn read_text(p: &Path) -> Result<String> {
    let raw = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
    Ok(decode(&raw))
}

pub fn write_text(p: &Path, s: &str) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    std::fs::write(p, encode(s)).with_context(|| format!("writing {}", p.display()))
}

/// Python's `str.splitlines(keepends=True)`: every line keeps its terminator.
pub fn split_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::with_capacity(s.len() / 32 + 1);
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let end = match c {
            '\r' => {
                if let Some(&(_, '\n')) = it.peek() {
                    it.next();
                    i + 2
                } else {
                    i + 1
                }
            }
            '\n' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                i + c.len_utf8()
            }
            _ => continue,
        };
        out.push(&s[start..end]);
        start = end;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_like_python() {
        assert_eq!(split_lines("a\r\nb\nc\rd"), vec!["a\r\n", "b\n", "c\r", "d"]);
        assert_eq!(split_lines(""), Vec::<&str>::new());
        assert_eq!(split_lines("x\n"), vec!["x\n"]);
        assert_eq!(split_lines("\r\n\r\n"), vec!["\r\n", "\r\n"]);
    }

    #[test]
    fn bom_dropped_and_invalid_bytes_round_trip() {
        assert_eq!(decode(b"\xEF\xBB\xBF<a/>"), "<a/>");
        let raw = b"ok \xFF\xFE caf\xC3\xA9 \x85end";
        let s = decode(raw);
        assert!(s.starts_with("ok ") && s.contains("café"));
        assert_eq!(encode(&s), raw);
        // an escaped 0x85 byte must not count as a line break (Python keeps it as a lone surrogate)
        assert_eq!(split_lines(&s).len(), 1);
    }
}

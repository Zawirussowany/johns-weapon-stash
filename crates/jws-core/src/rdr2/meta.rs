//! RDR2's binary metadata files, written out as the RAGE parser XML that the game also reads and
//! that mods ship (`<Item type="CWeaponInfo">`, `<Damage value="72.00000000" />`, …).
//!
//! Two formats: PSO (sections `PSIN`/`PMAP`/`PSCH`/`STFN`…, big-endian, with its own schema) for
//! weapons.ymt and catalog_sp.ymt, and RBF0 (a binary XML stream with inline names) for
//! quickselectitems.ymt. The schema only holds name *hashes*; names come from [`Names`]: an embedded
//! list of parser names (from alexguirre's rage-parser-dumps, MIT) and, for values, the file's own
//! `STFN` string table plus whatever the caller adds. Hashes without a name are written `0x1234ABCD`,
//! as the community's exporters do, and the game reads them back the same way.

use super::crypto::Keys;
use crate::hash::{joaat, joaat_literal};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

const ARRAYINFO: u32 = 0x100;
const NL: &str = "\r\n";

/// Names for hashes: parser names (struct, member and enum names, case-sensitive hashes) and values
/// (hash strings, case-insensitive hashes).
#[derive(Default)]
pub struct Names {
    values: HashMap<u32, String>,
}

fn schema_names() -> &'static HashMap<u32, &'static str> {
    static NAMES: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    NAMES.get_or_init(|| include_str!("names.txt").lines().filter(|l| !l.is_empty()).map(|n| (joaat_literal(n), n)).collect())
}

impl Names {
    pub fn new() -> Names {
        Names::default()
    }

    /// Learn value names (the game hashes them lowercased).
    pub fn add_values<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        for n in names {
            let n = n.trim();
            if !n.is_empty() && !n.starts_with("0x") {
                self.values.entry(joaat(n)).or_insert_with(|| n.to_owned());
            }
        }
    }

    pub fn value_count(&self) -> usize {
        self.values.len()
    }

    fn schema(&self, h: u32) -> Option<&'static str> {
        schema_names().get(&h).copied()
    }

    fn value(&self, h: u32) -> Option<&str> {
        self.values.get(&h).map(String::as_str)
    }
}

/// The names in a file's text: element texts and attribute values that look like identifiers.
pub fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(['<', '>', '"', ' ', '\t', '\r', '\n', '='])
        .filter(|w| w.len() >= 3 && !w.starts_with("0x") && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .filter(|w| w.bytes().any(|b| b.is_ascii_alphabetic()) && w.bytes().any(|b| b == b'_' || b.is_ascii_uppercase()))
}

// ---------------------------------------------------------------------------------------------
// PSO

#[derive(Clone, Copy, Debug)]
struct Member {
    name: u32,
    ty: u8,
    sub: u8,
    offset: u16,
    rk: u32,
}

struct StructInfo {
    size: u32,
    members: Vec<Member>,
}

#[derive(Clone, Copy)]
struct Block {
    name: u32,
    offset: u32,
    len: u32,
}

/// A parsed PSO file.
pub struct Pso<'a> {
    d: &'a [u8],
    root: u32,
    blocks: Vec<Block>,
    structs: HashMap<u32, StructInfo>,
    enums: HashMap<u32, Vec<(u32, i64)>>,
    /// The file's own names for its hash values (its decrypted `STFN` table).
    pub strings: Vec<String>,
}

pub fn is_pso(data: &[u8]) -> bool {
    data.starts_with(b"PSIN")
}

pub fn is_rbf(data: &[u8]) -> bool {
    data.starts_with(b"RBF0")
}

fn be16(d: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(d.get(at..at + 2).context("PSO data cut short")?.try_into().unwrap()))
}
fn be32(d: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(d.get(at..at + 4).context("PSO data cut short")?.try_into().unwrap()))
}
fn be64(d: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(d.get(at..at + 8).context("PSO data cut short")?.try_into().unwrap()))
}
fn bef(d: &[u8], at: usize) -> Result<f32> {
    Ok(f32::from_bits(be32(d, at)?))
}

/// How the community's exporters print a float: its shortest exact form, shown with 8 decimals.
pub fn float_text(f: f32) -> String {
    if !f.is_finite() {
        return format!("{f}");
    }
    let v: f64 = format!("{f}").parse().unwrap_or(f as f64);
    let s = format!("{v:.8}");
    if s == "-0.00000000" { "0.00000000".into() } else { s }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

fn nul_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

impl<'a> Pso<'a> {
    /// Parse a PSO file. With the game's keys its string table is decrypted too.
    pub fn parse(d: &'a [u8], keys: Option<&Keys>) -> Result<Pso<'a>> {
        if !is_pso(d) {
            bail!("not a PSO file");
        }
        let mut pso = Pso { d, root: 0, blocks: vec![], structs: HashMap::new(), enums: HashMap::new(), strings: vec![] };
        let mut pos = 0usize;
        let mut have_map = false;
        while pos + 8 <= d.len() {
            let ident = &d[pos..pos + 4];
            let len = be32(d, pos + 4)? as usize;
            if len < 8 || pos + len > d.len() {
                bail!("PSO section at {pos} runs past the end of the file");
            }
            let sec = &d[pos..pos + len];
            match ident {
                b"PMAP" => {
                    pso.parse_map(sec)?;
                    have_map = true;
                }
                b"PSCH" => pso.parse_schema(sec)?,
                b"STFN" => {
                    if let Some(k) = keys.filter(|k| k.has_key(0xC0)) {
                        let mut body = sec[8..].to_vec();
                        let n = body.len() & !15;
                        k.decrypt(0xC0, &mut body[..n])?;
                        pso.strings = body[..n]
                            .split(|&c| c == 0)
                            .filter(|w| !w.is_empty() && w.iter().all(|c| c.is_ascii_graphic()))
                            .map(|w| String::from_utf8_lossy(w).into_owned())
                            .collect();
                    }
                }
                _ => {}
            }
            pos += len;
        }
        if !have_map {
            bail!("PSO file without a block map");
        }
        Ok(pso)
    }

    fn parse_map(&mut self, s: &[u8]) -> Result<()> {
        self.root = be32(s, 8)?;
        let mut count = be16(s, 12)? as usize;
        let mut at = 16;
        if count == 0 || count & 0x8000 != 0 {
            count = be16(s, 16)? as usize;
            at = 24;
        }
        for i in 0..count {
            let o = at + i * 16;
            self.blocks.push(Block { name: be32(s, o)?, offset: be32(s, o + 4)?, len: be32(s, o + 12)? });
        }
        Ok(())
    }

    fn parse_schema(&mut self, s: &[u8]) -> Result<()> {
        let count = be32(s, 8)? as usize;
        for i in 0..count {
            let name = be32(s, 12 + i * 8)?;
            let off = be32(s, 16 + i * 8)? as usize;
            let word = be32(s, off)?;
            match word >> 24 {
                0 => {
                    let n = (word & 0xFFFF) as usize;
                    let size = be32(s, off + 4)?;
                    let mut members = Vec::with_capacity(n);
                    for k in 0..n {
                        let e = off + 12 + k * 12;
                        let r = s.get(e..e + 12).context("PSO schema cut short")?;
                        members.push(Member {
                            name: be32(r, 0)?,
                            ty: r[4],
                            sub: r[5],
                            offset: be16(r, 6)?,
                            rk: be32(r, 8)?,
                        });
                    }
                    self.structs.entry(name).or_insert(StructInfo { size, members });
                }
                1 => {
                    let n = (word & 0xFF_FFFF) as usize;
                    let mut vals = Vec::with_capacity(n);
                    for k in 0..n {
                        let e = off + 4 + k * 16;
                        vals.push((be32(s, e)?, be64(s, e + 8)? as i64));
                    }
                    self.enums.entry(name).or_insert(vals);
                }
                t => bail!("PSO schema entry of unknown kind {t}"),
            }
        }
        Ok(())
    }

    fn block(&self, id: u32) -> Option<Block> {
        id.checked_sub(1).and_then(|i| self.blocks.get(i as usize)).copied()
    }

    /// The name hash of the root structure's type (`CWeaponInfoBlob` for a weapon info file).
    pub fn root_type(&self) -> Option<u32> {
        self.block(self.root).map(|b| b.name)
    }

    /// The target of the 8-byte pointer slot at `at`: (block name, absolute offset).
    fn deref(&self, at: usize) -> Result<Option<(u32, usize)>> {
        let a = be32(self.d, at)?;
        let b = be32(self.d, at + 4)?;
        let id = a & 0xF_FFFF;
        if id == 0 {
            return Ok(None);
        }
        let off = (a >> 20) as usize | (((b >> 24) as usize) << 12) | ((((b >> 16) & 0xFF) as usize) << 20);
        let blk = self.block(id).with_context(|| format!("PSO pointer to missing block {id}"))?;
        if off > blk.len as usize {
            bail!("PSO pointer past the end of block {id}");
        }
        Ok(Some((blk.name, blk.offset as usize + off)))
    }

    /// Write the file as XML.
    pub fn to_xml(&self, names: &Names) -> Result<String> {
        let root = self.block(self.root).context("PSO root block missing")?;
        let root_name = self.sname(names, root.name);
        let mut w = Writer {
            pso: self,
            names,
            out: String::with_capacity(self.d.len() * 8),
            item: if root_name == "ItemDatabaseParser" { "item" } else { "Item" },
            align: HashMap::new(),
            depth: 0,
        };
        w.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        w.out.push_str(NL);
        w.structure(root.name, root.offset as usize, 0, &root_name, "")?;
        Ok(w.out)
    }

    fn sname(&self, names: &Names, h: u32) -> String {
        names.schema(h).map(str::to_owned).unwrap_or_else(|| format!("UNK_TYPE_0x{h:08X}"))
    }
}

struct Writer<'p, 'a> {
    pso: &'p Pso<'a>,
    names: &'p Names,
    out: String,
    item: &'static str,
    align: HashMap<u32, usize>,
    depth: usize,
}

impl Writer<'_, '_> {
    fn d(&self) -> &[u8] {
        self.pso.d
    }

    fn line(&mut self, ind: usize, s: &str) {
        for _ in 0..ind {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push_str(NL);
    }

    fn mname(&self, h: u32) -> String {
        self.names.schema(h).map(str::to_owned).unwrap_or_else(|| format!("UNK_MEMBER_0x{h:08X}"))
    }

    fn ename(&self, h: u32) -> String {
        self.names.schema(h).map(str::to_owned).unwrap_or_else(|| format!("0x{h:08X}"))
    }

    fn vname(&self, h: u32) -> String {
        if h == 0 {
            return String::new();
        }
        self.names.value(h).map(esc).unwrap_or_else(|| format!("0x{h:08X}"))
    }

    fn structure(&mut self, ty: u32, at: usize, ind: usize, tag: &str, extra: &str) -> Result<()> {
        self.depth += 1;
        if self.depth > 64 {
            bail!("PSO structures nested too deep");
        }
        let Some(info) = self.pso.structs.get(&ty) else { bail!("PSO structure 0x{ty:08X} has no schema") };
        let members: Vec<Member> = info.members.clone();
        let body: Vec<Member> = members.iter().copied().filter(|m| m.name != ARRAYINFO).collect();
        if body.is_empty() {
            self.line(ind, &format!("<{tag}{extra} />"));
        } else {
            self.line(ind, &format!("<{tag}{extra}>"));
            for m in body {
                let name = self.mname(m.name);
                self.member(&members, m, at + m.offset as usize, ind + 1, &name)
                    .with_context(|| format!("in <{name}>"))?;
            }
            self.line(ind, &format!("</{tag}>"));
        }
        self.depth -= 1;
        Ok(())
    }

    /// Attribute text for simple types, `None` for the rest.
    fn simple(&self, ty: u8, sub: u8, at: usize) -> Result<Option<String>> {
        let d = self.d();
        let f = |o: usize| -> Result<String> { Ok(float_text(bef(d, at + o)?)) };
        Ok(Some(match ty {
            0 => format!("value=\"{}\"", if *d.get(at).context("cut short")? != 0 { "true" } else { "false" }),
            1 => format!("value=\"{}\"", *d.get(at).context("cut short")? as i8),
            2 => format!("value=\"{}\"", *d.get(at).context("cut short")?),
            3 => format!("value=\"{}\"", be16(d, at)? as i16),
            4 => format!("value=\"{}\"", be16(d, at)?),
            5 => format!("value=\"{}\"", be32(d, at)? as i32),
            6 if sub == 1 => format!("value=\"0x{:08X}\"", be32(d, at)?),
            6 => format!("value=\"{}\"", be32(d, at)?),
            7 => format!("value=\"{}\"", f(0)?),
            8 | 19 => format!("x=\"{}\" y=\"{}\"", f(0)?, f(4)?),
            9 | 20 => format!("x=\"{}\" y=\"{}\" z=\"{}\"", f(0)?, f(4)?, f(8)?),
            10 | 21 => format!("x=\"{}\" y=\"{}\" z=\"{}\" w=\"{}\"", f(0)?, f(4)?, f(8)?, f(12)?),
            31 => format!("value=\"{}\"", be64(d, at)? as i64),
            32 => format!("value=\"{}\"", be64(d, at)?),
            _ => return Ok(None),
        }))
    }

    fn string(&self, sub: u8, at: usize, rk: u32) -> Result<String> {
        let d = self.d();
        Ok(match sub {
            7..=12 => self.vname(be32(d, at)?),
            13 => self.vname(be16(d, at)? as u32),
            0 => {
                let n = ((rk >> 16) & 0xFFFF) as usize;
                esc(&nul_str(d.get(at..at + n).context("cut short")?))
            }
            1 | 2 => match self.pso.deref(at)? {
                Some((_, t)) => esc(&nul_str(&d[t..(t + 4096).min(d.len())])),
                None => String::new(),
            },
            3 => {
                let n = be16(d, at + 8)? as usize;
                match self.pso.deref(at)? {
                    Some((_, t)) if n > 0 => esc(&nul_str(d.get(t..t + n).context("cut short")?)),
                    _ => String::new(),
                }
            }
            s => bail!("string kind {s} isn't supported"),
        })
    }

    fn enum_text(&self, en: u32, v: i64) -> String {
        if let Some(vals) = self.pso.enums.get(&en)
            && let Some((n, _)) = vals.iter().find(|(_, x)| *x == v)
        {
            return self.ename(*n);
        }
        v.to_string()
    }

    fn enum_value(&self, sub: u8, at: usize) -> Result<i64> {
        let d = self.d();
        Ok(match sub {
            1 => be32(d, at)? as i32 as i64,
            0 => *d.get(at).context("cut short")? as i8 as i64,
            2 => be16(d, at)? as i16 as i64,
            s => bail!("enum kind {s} isn't supported"),
        })
    }

    fn arrayinfo(members: &[Member], rk: u32) -> Result<Member> {
        let i = (rk & 0xFFFF) as usize;
        let i = if i < members.len() { i } else { (rk & 0xFFF) as usize };
        members.get(i).copied().context("array without element info")
    }

    fn member(&mut self, members: &[Member], m: Member, at: usize, ind: usize, tag: &str) -> Result<()> {
        if let Some(s) = self.simple(m.ty, m.sub, at)? {
            self.line(ind, &format!("<{tag} {s} />"));
            return Ok(());
        }
        match m.ty {
            11 => {
                let x = self.string(m.sub, at, m.rk)?;
                self.text(ind, tag, "", &x);
            }
            14 => {
                let v = self.enum_value(m.sub, at)?;
                let x = self.enum_text(m.rk, v);
                self.text(ind, tag, "", &x);
            }
            15 => {
                let x = self.bitset(members, m, at)?;
                self.text(ind, tag, "", &x);
            }
            12 => match m.sub {
                0 => self.structure(m.rk, at, ind, tag, "")?,
                3 | 4 => match self.pso.deref(at)? {
                    None => self.line(ind, &format!("<{tag} type=\"NULL\" />")),
                    Some((ty, t)) => {
                        let tn = self.pso.sname(self.names, ty);
                        self.structure(ty, t, ind, tag, &format!(" type=\"{tn}\""))?
                    }
                },
                s => bail!("structure kind {s} isn't supported"),
            },
            13 => {
                let ai = Self::arrayinfo(members, m.rk)?;
                let (start, count) = match m.sub {
                    0 => {
                        let c = be16(self.d(), at + 8)? as usize;
                        match (c, self.pso.deref(at)?) {
                            (0, _) | (_, None) => (0, 0),
                            (c, Some((_, t))) => (t, c),
                        }
                    }
                    1 => {
                        let cap = ((m.rk >> 16) & 0xFFFF) as usize;
                        let (stride, _) = self.size_align(ai)?;
                        (at, be32(self.d(), at + stride * cap)? as usize)
                    }
                    4 => (at, ((m.rk >> 16) & 0xFFFF) as usize),
                    s => bail!("array kind {s} isn't supported"),
                };
                if count == 0 {
                    self.line(ind, &format!("<{tag} />"));
                } else {
                    self.line(ind, &format!("<{tag}>"));
                    let (stride, _) = self.size_align(ai)?;
                    for i in 0..count {
                        self.item(members, ai, start + i * stride, ind + 1, "")?;
                    }
                    self.line(ind, &format!("</{tag}>"));
                }
            }
            16 => {
                if m.sub != 1 {
                    bail!("map kind {} isn't supported", m.sub);
                }
                let count = be16(self.d(), at + 16)? as usize;
                let target = if count == 0 { None } else { self.pso.deref(at + 8)? };
                let Some((_, base)) = target else {
                    self.line(ind, &format!("<{tag} />"));
                    return Ok(());
                };
                let ki = members.get(((m.rk >> 16) & 0xFFFF) as usize).copied().context("map without key info")?;
                let vi = members.get((m.rk & 0xFFFF) as usize).copied().context("map without value info")?;
                let (ks, ka) = self.size_align(ki)?;
                let (vs, va) = self.size_align(vi)?;
                let voff = ks.div_ceil(va) * va;
                let al = ka.max(va);
                let stride = (voff + vs).div_ceil(al) * al;
                self.line(ind, &format!("<{tag}>"));
                for i in 0..count {
                    let p = base + i * stride;
                    let key = match ki.ty {
                        11 => self.string(ki.sub, p, ki.rk)?,
                        14 => {
                            let v = self.enum_value(ki.sub, p)?;
                            self.enum_text(ki.rk, v)
                        }
                        _ => be32(self.d(), p)?.to_string(),
                    };
                    self.item(members, vi, p + voff, ind + 1, &format!(" key=\"{key}\""))?;
                }
                self.line(ind, &format!("</{tag}>"));
            }
            t => bail!("member type {t} isn't supported"),
        }
        Ok(())
    }

    fn text(&mut self, ind: usize, tag: &str, extra: &str, x: &str) {
        if x.is_empty() {
            self.line(ind, &format!("<{tag}{extra} />"));
        } else {
            self.line(ind, &format!("<{tag}{extra}>{x}</{tag}>"));
        }
    }

    fn bitset(&self, members: &[Member], m: Member, at: usize) -> Result<String> {
        let wb: usize = match m.sub {
            0 => 4,
            1 => 2,
            2 => 1,
            4 => 8,
            s => bail!("bitset kind {s} isn't supported"),
        };
        let nbits = match ((m.rk >> 16) & 0xFFFF) as usize {
            0 => wb * 8,
            n => n,
        };
        let words = nbits.div_ceil(wb * 8);
        let en = members.get((m.rk & 0xFFF) as usize).filter(|a| a.name == ARRAYINFO).map(|a| a.rk);
        let mut by_bit: HashMap<i64, u32> = HashMap::new();
        if let Some(vals) = en.and_then(|e| self.pso.enums.get(&e)) {
            for (n, v) in vals {
                by_bit.entry(*v).or_insert(*n);
            }
        }
        let mut names = vec![];
        for w in 0..words {
            let bytes = self.d().get(at + w * wb..at + (w + 1) * wb).context("cut short")?;
            let word = bytes.iter().fold(0u64, |a, b| (a << 8) | *b as u64);
            for i in 0..wb * 8 {
                if word >> i & 1 == 1 {
                    let bit = (w * wb * 8 + i) as i64;
                    names.push(by_bit.get(&bit).map(|n| self.ename(*n)).unwrap_or_else(|| bit.to_string()));
                }
            }
        }
        Ok(names.join(" "))
    }

    fn item(&mut self, members: &[Member], ai: Member, at: usize, ind: usize, extra: &str) -> Result<()> {
        let tag = self.item;
        match ai.ty {
            12 => match ai.sub {
                0 => self.structure(ai.rk, at, ind, tag, extra),
                3 | 4 => match self.pso.deref(at)? {
                    None => {
                        self.line(ind, &format!("<{tag}{extra} type=\"NULL\" />"));
                        Ok(())
                    }
                    Some((ty, t)) => {
                        let tn = self.pso.sname(self.names, ty);
                        self.structure(ty, t, ind, tag, &format!("{extra} type=\"{tn}\""))
                    }
                },
                s => bail!("structure kind {s} isn't supported"),
            },
            11 => {
                let x = self.string(ai.sub, at, ai.rk)?;
                self.text(ind, tag, extra, &x);
                Ok(())
            }
            14 => {
                let v = self.enum_value(ai.sub, at)?;
                let x = self.enum_text(ai.rk, v);
                self.text(ind, tag, extra, &x);
                Ok(())
            }
            15 => {
                let x = self.bitset(members, ai, at)?;
                self.text(ind, tag, extra, &x);
                Ok(())
            }
            ty => match self.simple(ty, ai.sub, at)? {
                Some(s) => {
                    self.line(ind, &format!("<{tag}{extra} {s} />"));
                    Ok(())
                }
                None => bail!("array of type {ty} isn't supported"),
            },
        }
    }

    /// Size and alignment of a member as stored.
    fn size_align(&mut self, m: Member) -> Result<(usize, usize)> {
        Ok(match m.ty {
            0..=2 => (1, 1),
            3 | 4 => (2, 2),
            5..=7 => (4, 4),
            8 => (8, 4),
            9 | 10 | 19 | 20 | 21 => (16, 16),
            31 | 32 => (8, 8),
            11 => match m.sub {
                0 => (((m.rk >> 16) & 0xFFFF) as usize, 1),
                1 | 2 => (8, 8),
                3 => (16, 8),
                13 => (2, 2),
                _ => (4, 4),
            },
            14 => match m.sub {
                0 => (1, 1),
                2 => (2, 2),
                _ => (4, 4),
            },
            15 => {
                let wb = match m.sub {
                    1 => 2,
                    2 => 1,
                    4 => 8,
                    _ => 4,
                };
                let nbits = match ((m.rk >> 16) & 0xFFFF) as usize {
                    0 => wb * 8,
                    n => n,
                };
                (nbits.div_ceil(wb * 8) * wb, wb)
            }
            12 if m.sub != 0 => (8, 8),
            12 => {
                let size = self.pso.structs.get(&m.rk).with_context(|| format!("structure 0x{:08X} has no schema", m.rk))?.size;
                (size as usize, self.struct_align(m.rk)?)
            }
            13 => (16, 8),
            16 => (24, 8),
            t => bail!("member type {t} isn't supported"),
        })
    }

    fn struct_align(&mut self, ty: u32) -> Result<usize> {
        if let Some(a) = self.align.get(&ty) {
            return Ok(*a);
        }
        let members = self.pso.structs.get(&ty).context("structure without schema")?.members.clone();
        let mut a = 1;
        for m in &members {
            if m.name == ARRAYINFO {
                continue;
            }
            if m.ty == 13 && matches!(m.sub, 1 | 4) {
                let ai = Self::arrayinfo(&members, m.rk)?;
                a = a.max(self.size_align(ai)?.1);
                continue;
            }
            a = a.max(self.size_align(*m)?.1);
        }
        self.align.insert(ty, a);
        Ok(a)
    }
}

/// Convert a PSO file to XML, using the file's own string table for value names.
pub fn pso_to_xml(data: &[u8], keys: Option<&Keys>, names: &mut Names) -> Result<String> {
    let pso = Pso::parse(data, keys)?;
    names.add_values(pso.strings.iter().map(String::as_str));
    pso.to_xml(names)
}

// ---------------------------------------------------------------------------------------------
// RBF0

struct RbfEl {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<RbfKid>,
    pending: i16,
    text: Option<String>,
}

enum RbfKid {
    El(RbfEl),
    /// `<name attr />`
    Value(String, String),
    /// `<name>text</name>`
    Text(String, String),
}

/// Convert an RBF0 stream (quickselectitems.ymt and friends) to XML.
pub fn rbf_to_xml(d: &[u8]) -> Result<String> {
    if !is_rbf(d) {
        bail!("not an RBF file");
    }
    let mut pos = 4usize;
    let take = |pos: &mut usize, n: usize| -> Result<&[u8]> {
        let s = d.get(*pos..*pos + n).context("RBF data cut short")?;
        *pos += n;
        Ok(s)
    };
    let mut names: Vec<String> = vec![];
    let mut stack: Vec<RbfEl> = vec![];
    let root;
    loop {
        let tag = take(&mut pos, 1)?[0];
        if tag == 0xFF {
            take(&mut pos, 1)?;
            let el = stack.pop().context("RBF closes more elements than it opens")?;
            match stack.last_mut() {
                Some(p) => p.kids.push(RbfKid::El(el)),
                None => {
                    root = el;
                    break;
                }
            }
            continue;
        }
        if tag == 0xFD {
            take(&mut pos, 1)?;
            let n = u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap()) as usize;
            let b = take(&mut pos, n)?;
            stack.last_mut().context("RBF text outside any element")?.text = Some(nul_str(b));
            continue;
        }
        let ty = take(&mut pos, 1)?[0];
        let name = if tag as usize == names.len() {
            let n = i16::from_le_bytes(take(&mut pos, 2)?.try_into().unwrap()).max(0) as usize;
            let s = String::from_utf8_lossy(take(&mut pos, n)?).into_owned();
            names.push(s.clone());
            s
        } else {
            names.get(tag as usize).cloned().context("RBF refers to a name it never defined")?
        };
        let value = match ty {
            0x00 => {
                let b = take(&mut pos, 6)?;
                let pending = i16::from_le_bytes([b[4], b[5]]);
                stack.push(RbfEl { name, attrs: vec![], kids: vec![], pending, text: None });
                continue;
            }
            0x10 => format!("{}", u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap())),
            0x20 => "true".into(),
            0x30 => "false".into(),
            0x40 => float_text(f32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap())),
            0x50 => {
                let b = take(&mut pos, 12)?;
                let f = |i: usize| float_text(f32::from_le_bytes(b[i..i + 4].try_into().unwrap()));
                let cur = stack.last_mut().context("RBF value outside any element")?;
                cur.kids.push(RbfKid::Value(name, format!("x=\"{}\" y=\"{}\" z=\"{}\"", f(0), f(4), f(8))));
                continue;
            }
            0x60 => {
                let n = i16::from_le_bytes(take(&mut pos, 2)?.try_into().unwrap()).max(0) as usize;
                let s = String::from_utf8_lossy(take(&mut pos, n)?).into_owned();
                let cur = stack.last_mut().context("RBF value outside any element")?;
                if cur.pending > 0 {
                    cur.pending -= 1;
                    cur.attrs.push((name, s));
                } else {
                    cur.kids.push(RbfKid::Text(name, s));
                }
                continue;
            }
            t => bail!("RBF value type 0x{t:02X} isn't supported"),
        };
        let cur = stack.last_mut().context("RBF value outside any element")?;
        if cur.pending > 0 {
            cur.pending -= 1;
            cur.attrs.push((name, value));
        } else {
            cur.kids.push(RbfKid::Value(name, format!("value=\"{value}\"")));
        }
    }
    let mut out = String::with_capacity(d.len() * 4);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    out.push_str(NL);
    fn emit(out: &mut String, e: &RbfEl, ind: usize) {
        let pad = " ".repeat(ind);
        let attrs: String = e.attrs.iter().map(|(k, v)| format!(" {k}=\"{}\"", esc(v))).collect();
        if e.kids.is_empty() {
            match &e.text {
                Some(t) => {
                    let _ = write!(out, "{pad}<{}{attrs}>{}</{}>{NL}", e.name, esc(t), e.name);
                }
                None => {
                    let _ = write!(out, "{pad}<{}{attrs} />{NL}", e.name);
                }
            }
            return;
        }
        let _ = write!(out, "{pad}<{}{attrs}>{NL}", e.name);
        for k in &e.kids {
            match k {
                RbfKid::El(c) => emit(out, c, ind + 1),
                RbfKid::Value(n, a) => {
                    let _ = write!(out, "{pad} <{n} {a} />{NL}");
                }
                RbfKid::Text(n, t) if t.is_empty() => {
                    let _ = write!(out, "{pad} <{n} />{NL}");
                }
                RbfKid::Text(n, t) => {
                    let _ = write!(out, "{pad} <{n}>{}</{n}>{NL}", esc(t));
                }
            }
        }
        let _ = write!(out, "{pad}</{}>{NL}", e.name);
    }
    emit(&mut out, &root, 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_like_the_exporters() {
        assert_eq!(float_text(0.97), "0.97000000");
        assert_eq!(float_text(72.0), "72.00000000");
        assert_eq!(float_text(-1.0), "-1.00000000");
        assert_eq!(float_text(-0.0), "0.00000000");
        assert_eq!(float_text(5.6), "5.60000000");
        assert_eq!(float_text(0.35), "0.35000000");
    }

    #[test]
    fn schema_names_hash_case_sensitively() {
        // parser member names are hashed as written; these come from weapons.ymt's schema
        let n = Names::new();
        assert_eq!(n.schema(joaat_literal("WeaponFlags")), Some("WeaponFlags"));
        assert_eq!(n.schema(joaat_literal("Infos")), Some("Infos"));
        assert_eq!(joaat_literal("Weapon_Invalid"), 0xC210_C675);
    }

    #[test]
    fn rbf_round() {
        // <A><Item key="K"><Id>X</Id><N value="5" /></Item></A>
        let mut d = b"RBF0".to_vec();
        let def = |d: &mut Vec<u8>, idx: u8, ty: u8, name: &str| {
            d.extend([idx, ty]);
            d.extend((name.len() as i16).to_le_bytes());
            d.extend(name.as_bytes());
        };
        def(&mut d, 0, 0x00, "A");
        d.extend([0, 0, 0, 0, 0, 0]);
        def(&mut d, 1, 0x00, "Item");
        d.extend([0, 0, 0, 0, 1, 0]);
        def(&mut d, 2, 0x60, "key");
        d.extend(1i16.to_le_bytes());
        d.extend(b"K");
        def(&mut d, 3, 0x00, "Id");
        d.extend([0, 0, 0, 0, 0, 0]);
        d.extend([0xFD, 0xFF]);
        d.extend(2u32.to_le_bytes());
        d.extend(b"X\0");
        d.extend([0xFF, 0xFF]);
        def(&mut d, 4, 0x10, "N");
        d.extend(5u32.to_le_bytes());
        d.extend([0xFF, 0xFF, 0xFF, 0xFF]);
        let x = rbf_to_xml(&d).unwrap();
        assert_eq!(
            x.replace("\r\n", "\n"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<A>\n <Item key=\"K\">\n  <Id>X</Id>\n  <N value=\"5\" />\n </Item>\n</A>\n"
        );
    }

    #[test]
    fn identifiers_from_text() {
        let t = "<Name>WEAPON_RIFLE_SPRINGFIELD</Name><Slot>0xB72C428A</Slot><x value=\"1.0\" /><M>W_RIFLE_SPRINGFIELD01</M>";
        let ids: Vec<&str> = identifiers(t).collect();
        assert!(ids.contains(&"WEAPON_RIFLE_SPRINGFIELD"));
        assert!(ids.contains(&"W_RIFLE_SPRINGFIELD01"));
        assert!(!ids.iter().any(|i| i.starts_with("0x")));
    }
}

//! RDR2 texture dictionaries (.ytd): the textures' names, sizes and pixels.
//!
//! A .ytd is an RSC8 resource: a 16-byte header (magic, version, then the system and graphics
//! section sizes, each with the version in its low 4 bits) and the two sections. Read from an archive
//! the sections come unpacked; a file as mods ship it has them Deflate-compressed. In the system
//! section (addresses 0x5000_0000 on) the dictionary keeps a pointer array of textures at 0x30; each
//! texture has its size at 0x18, its DXGI format at 0x1F, its mip count at 0x22, and pointers to its
//! name (0x28) and pixels (0x38, in the graphics section at 0x6000_0000).

use anyhow::{bail, Context, Result};
use std::io::Read;

const SYS_BASE: u64 = 0x5000_0000;
const GFX_BASE: u64 = 0x6000_0000;

#[derive(Debug, Clone)]
pub struct Texture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// DXGI format
    pub format: u8,
    pub mips: u8,
    /// where the top mip starts in the graphics section
    data: usize,
}

pub struct Ytd {
    gfx: Vec<u8>,
    pub textures: Vec<Texture>,
}

fn u16_at(d: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(d.get(at..at + 2).context("texture dictionary cut short")?.try_into().unwrap()))
}

fn u64_at(d: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(d.get(at..at + 8).context("texture dictionary cut short")?.try_into().unwrap()))
}

fn sys_off(p: u64, sys: &[u8]) -> Result<usize> {
    let o = p.checked_sub(SYS_BASE).filter(|o| (*o as usize) < sys.len()).context("bad pointer in a texture dictionary")?;
    Ok(o as usize)
}

/// Bytes per 4×4 block (block formats) or per pixel (plain ones), and whether it's a block format.
fn layout(format: u8) -> Option<(usize, bool)> {
    Some(match format {
        70..=72 | 79..=81 => (8, true),          // BC1, BC4
        73..=78 | 82..=84 | 94..=99 => (16, true), // BC2, BC3, BC5, BC6H, BC7
        27..=29 | 87..=93 => (4, false),          // RGBA8, BGRA8, BGRX8
        _ => return None,
    })
}

impl Ytd {
    /// From the bytes of a .ytd, as read from an archive or as a mod ships it.
    pub fn parse(d: &[u8]) -> Result<Ytd> {
        if d.len() < 16 || &d[..4] != b"RSC8" {
            bail!("not a texture dictionary");
        }
        let sys_len = (u32::from_le_bytes(d[8..12].try_into().unwrap()) & !0xF) as usize;
        let gfx_len = (u32::from_le_bytes(d[12..16].try_into().unwrap()) & !0xF) as usize;
        let total = sys_len.checked_add(gfx_len).filter(|n| *n <= 1 << 30).context("texture dictionary too large")?;
        let body = &d[16..];
        let mut all = if body.len() == total {
            body.to_vec()
        } else {
            let mut out = Vec::new();
            out.try_reserve_exact(total).context("texture dictionary too large")?;
            flate2::read::DeflateDecoder::new(body)
                .take(total as u64)
                .read_to_end(&mut out)
                .context("the texture dictionary's data is damaged")?;
            out
        };
        if all.len() < total {
            bail!("texture dictionary cut short");
        }
        let gfx = all.split_off(sys_len);
        let sys = all;
        let arr = sys_off(u64_at(&sys, 0x30)?, &sys)?;
        let count = u16_at(&sys, 0x38)? as usize;
        let mut textures = Vec::with_capacity(count);
        for i in 0..count {
            let t = sys_off(u64_at(&sys, arr + i * 8)?, &sys)?;
            let width = u16_at(&sys, t + 0x18)? as u32;
            let height = u16_at(&sys, t + 0x1A)? as u32;
            let format = *sys.get(t + 0x1F).context("texture dictionary cut short")?;
            let mips = *sys.get(t + 0x22).context("texture dictionary cut short")?;
            let n = sys_off(u64_at(&sys, t + 0x28)?, &sys)?;
            let end = sys[n..].iter().position(|c| *c == 0).map_or(sys.len(), |k| n + k);
            let name = String::from_utf8_lossy(&sys[n..end]).into_owned();
            let data = u64_at(&sys, t + 0x38)?.checked_sub(GFX_BASE).context("bad texture data pointer")? as usize;
            textures.push(Texture { name, width, height, format, mips, data });
        }
        Ok(Ytd { gfx, textures })
    }

    /// The texture called `name` (case ignored).
    pub fn get(&self, name: &str) -> Option<&Texture> {
        self.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// The top mip as RGBA, 8 bits a channel.
    pub fn rgba(&self, t: &Texture) -> Result<Vec<u8>> {
        let (w, h) = (t.width as usize, t.height as usize);
        let (unit, block) = layout(t.format).with_context(|| format!("texture format {} isn't supported", t.format))?;
        let len = if block { w.div_ceil(4) * h.div_ceil(4) * unit } else { w * h * unit };
        let src = self.gfx.get(t.data..t.data + len).context("texture data cut short")?;
        if !block {
            let bgra = (87..=93).contains(&t.format);
            let mut out = src.to_vec();
            for px in out.as_chunks_mut::<4>().0 {
                if bgra {
                    px.swap(0, 2);
                }
                if t.format == 88 || t.format == 93 {
                    px[3] = 255; // BGRX
                }
            }
            return Ok(out);
        }
        let mut img = vec![0u32; w * h];
        let r = match t.format {
            70..=72 => texture2ddecoder::decode_bc1a(src, w, h, &mut img),
            73..=75 => texture2ddecoder::decode_bc2(src, w, h, &mut img),
            76..=78 => texture2ddecoder::decode_bc3(src, w, h, &mut img),
            79..=81 => texture2ddecoder::decode_bc4(src, w, h, &mut img),
            82..=84 => texture2ddecoder::decode_bc5(src, w, h, &mut img),
            94 | 95 => texture2ddecoder::decode_bc6_unsigned(src, w, h, &mut img),
            96 => texture2ddecoder::decode_bc6_signed(src, w, h, &mut img),
            _ => texture2ddecoder::decode_bc7(src, w, h, &mut img),
        };
        r.map_err(|e| anyhow::anyhow!("decoding {}: {e}", t.name))?;
        // the decoder writes B, G, R, A in memory order
        Ok(img.iter().flat_map(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [r, g, b, a]
        }).collect())
    }

    /// The top mip as a PNG.
    pub fn png(&self, t: &Texture) -> Result<Vec<u8>> {
        encode_png(t.width, t.height, &self.rgba(t)?)
    }

    /// The top mip as a PNG without its empty margins (for showing a picture, not for the game).
    pub fn png_trimmed(&self, t: &Texture) -> Result<Vec<u8>> {
        let (w, h, px) = trim(t.width, t.height, &self.rgba(t)?);
        encode_png(w, h, &px)
    }
}

/// Crop RGBA pixels to the part that isn't (nearly) transparent, keeping a small margin.
pub fn trim(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    let solid = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3] > 12;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if solid(x, y) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return (width, height, rgba.to_vec());
    }
    let pad = 2;
    let (x0, y0, x1, y1) = (x0.saturating_sub(pad), y0.saturating_sub(pad), (x1 + pad).min(w), (y1 + pad).min(h));
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&rgba[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    ((x1 - x0) as u32, (y1 - y0) as u32, out)
}

/// RGBA pixels as a PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, width, height);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Balanced);
    e.write_header()?.write_image_data(rgba)?;
    Ok(out)
}

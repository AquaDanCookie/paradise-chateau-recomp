//! CPU-side images: decoding of packed textures and the pixel operations scripts use.
use crate::variant::{Color, Vector2};
use pc_format::reader::Reader;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fmt {
    Rgba8,
    Dxt1,
    Dxt5,
    Rg,
}
#[derive(Clone, Debug)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub fmt: Fmt,
    pub levels: Vec<Vec<u8>>,
}

/// State of a file-backed texture, decoded on first use.
#[derive(Default)]
pub struct Tex {
    pub src: OnceCell<(Vec<u8>, usize, usize)>,
    pub img: OnceCell<Rc<Img>>,
}
/// State of an `Image` object.
#[derive(Default)]
pub struct ImgCell(pub RefCell<Option<Img>>);

impl Tex {
    pub fn size(&self) -> Option<Vector2> {
        self.src.get().map(|s| Vector2::new(s.1 as f32, s.2 as f32))
    }
    pub fn image(&self) -> Option<Rc<Img>> {
        let s = self.src.get()?;
        Some(
            self.img
                .get_or_init(|| {
                    Rc::new(ctex(&s.0).unwrap_or_else(|e| {
                        crate::err(&format!("texture: {e}"));
                        Img::new(4, 4, [255, 0, 255, 255])
                    }))
                })
                .clone(),
        )
    }
}

fn rgba(rgb: &[u8]) -> Vec<u8> {
    rgb.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect()
}
pub fn webp(b: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).map_err(|e| e.to_string())?;
    let (w, h) = d.dimensions();
    let mut v = vec![0; d.output_buffer_size().ok_or("image too large")?];
    d.read_image(&mut v).map_err(|e| e.to_string())?;
    Ok((w as usize, h as usize, if d.has_alpha() { v } else { rgba(&v) }))
}
pub fn png(b: &[u8]) -> Result<Img, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let mut v = vec![0; r.output_buffer_size().ok_or("image too large")?];
    let i = r.next_frame(&mut v).map_err(|e| e.to_string())?;
    let v = match i.color_type {
        png::ColorType::Rgba => v,
        png::ColorType::GrayscaleAlpha => v.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        t => return Err(format!("unexpected png layout {t:?}")),
    };
    Ok(Img { w: i.width as usize, h: i.height as usize, fmt: Fmt::Rgba8, levels: vec![v] })
}
pub fn save_png(path: &std::path::Path, w: usize, h: usize, rgba: &[u8]) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.write_header().and_then(|mut w| w.write_image_data(rgba)).map_err(|e| e.to_string())
}

/// Reads the size out of a packed texture header.
pub fn ctex_size(b: &[u8]) -> Option<(usize, usize)> {
    let mut r = Reader::new(b);
    (r.take(4).ok()? == b"GST2").then_some(())?;
    r.u32().ok()?;
    Some((r.u32().ok()? as usize, r.u32().ok()? as usize))
}
fn ctex(b: &[u8]) -> Result<Img, String> {
    let mut r = Reader::new(b);
    r.take(36)?;
    let kind = r.u32()?;
    let (w, h) = (r.u16()? as usize, r.u16()? as usize);
    let mips = r.u32()? as usize;
    let format = r.u32()?;
    match kind {
        2 | 1 => {
            let levels = (0..=mips)
                .map(|_| {
                    let n = r.u32()? as usize;
                    let d = r.take(n)?;
                    if kind == 2 {
                        webp(d).map(|i| i.2)
                    } else {
                        png(d).map(|mut i| i.levels.remove(0))
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Img { w, h, fmt: Fmt::Rgba8, levels })
        }
        0 => raw(w, h, format, mips, &b[r.p..]),
        k => Err(format!("unsupported texture container {k}")),
    }
}
/// Splits raw pixel data into mip levels.
pub fn raw(w: usize, h: usize, format: u32, mips: usize, b: &[u8]) -> Result<Img, String> {
    let (fmt, block) = match format {
        4 => (Fmt::Rgba8, 3),
        5 => (Fmt::Rgba8, 4),
        17 => (Fmt::Dxt1, 8),
        19 => (Fmt::Dxt5, 16),
        21 => (Fmt::Rg, 16),
        f => return Err(format!("unsupported pixel format {f}")),
    };
    let (mut p, mut mw, mut mh, mut levels) = (0, w, h, vec![]);
    for _ in 0..=mips {
        let n = if fmt == Fmt::Rgba8 { mw * mh * block } else { mw.div_ceil(4) * mh.div_ceil(4) * block };
        let Some(d) = b.get(p..p + n) else { break };
        levels.push(if format == 4 { rgba(d) } else { d.to_vec() });
        p += n;
        (mw, mh) = ((mw >> 1).max(1), (mh >> 1).max(1));
    }
    if levels.is_empty() {
        return Err("truncated pixel data".into());
    }
    Ok(Img { w, h, fmt, levels })
}

fn block_alpha(b: &[u8]) -> [u8; 16] {
    let (a0, a1) = (b[0] as u32, b[1] as u32);
    let bits = (0..6).fold(0u64, |v, i| v | (b[2 + i] as u64) << (8 * i));
    std::array::from_fn(|i| {
        let c = ((bits >> (3 * i)) & 7) as u32;
        (match c {
            0 => a0,
            1 => a1,
            c if a0 > a1 => ((8 - c) * a0 + (c - 1) * a1) / 7,
            6 => 0,
            7 => 255,
            c => ((6 - c) * a0 + (c - 1) * a1) / 5,
        }) as u8
    })
}
fn block_color(b: &[u8], opaque: bool) -> [[u8; 4]; 16] {
    let c = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as u32;
    let ex = |c: u32| [((c >> 11) * 255 + 15) / 31, (((c >> 5) & 63) * 255 + 31) / 63, ((c & 31) * 255 + 15) / 31];
    let (c0, c1) = (c(0), c(2));
    let (p, q) = (ex(c0), ex(c1));
    let mix = |a: u32, b: u32, d: u32| -> [u8; 4] {
        let v: [u32; 3] = std::array::from_fn(|i| (a * p[i] + b * q[i]) / d);
        [v[0] as u8, v[1] as u8, v[2] as u8, 255]
    };
    let pal = if c0 > c1 || opaque {
        [mix(1, 0, 1), mix(0, 1, 1), mix(2, 1, 3), mix(1, 2, 3)]
    } else {
        [mix(1, 0, 1), mix(0, 1, 1), mix(1, 1, 2), [0, 0, 0, 0]]
    };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| pal[((bits >> (2 * i)) & 3) as usize])
}

impl Img {
    pub fn new(w: usize, h: usize, c: [u8; 4]) -> Self {
        Self { w, h, fmt: Fmt::Rgba8, levels: vec![c.repeat(w * h)] }
    }
    /// Uncompressed copy of the top level.
    pub fn decompressed(&self) -> Img {
        if self.fmt == Fmt::Rgba8 {
            return Img { levels: vec![self.levels[0].clone()], ..*self };
        }
        let mut out = vec![0; self.w * self.h * 4];
        let size = if self.fmt == Fmt::Dxt1 { 8 } else { 16 };
        for (n, b) in self.levels[0].chunks_exact(size).enumerate() {
            let (bx, by) = (n % self.w.div_ceil(4) * 4, n / self.w.div_ceil(4) * 4);
            let px: [[u8; 4]; 16] = match self.fmt {
                Fmt::Dxt1 => block_color(b, false),
                Fmt::Dxt5 => {
                    let (a, mut c) = (block_alpha(b), block_color(&b[8..], true));
                    for i in 0..16 {
                        c[i][3] = a[i];
                    }
                    c
                }
                _ => {
                    let (r, g) = (block_alpha(b), block_alpha(&b[8..]));
                    std::array::from_fn(|i| [r[i], g[i], 0, 255])
                }
            };
            for (i, c) in px.iter().enumerate() {
                let (x, y) = (bx + i % 4, by + i / 4);
                if x < self.w && y < self.h {
                    out[(y * self.w + x) * 4..][..4].copy_from_slice(c);
                }
            }
        }
        Img { w: self.w, h: self.h, fmt: Fmt::Rgba8, levels: vec![out] }
    }
    pub fn pixel(&self, x: i64, y: i64) -> Color {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return Color::new(0.0, 0.0, 0.0, 0.0);
        }
        let p = &self.levels[0][(y as usize * self.w + x as usize) * 4..][..4];
        Color::new(p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0)
    }
    pub fn set_pixel(&mut self, x: i64, y: i64, c: Color) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 4;
        self.levels[0][i..i + 4].copy_from_slice(&c.arr().map(|f| (f.clamp(0.0, 1.0) * 255.0).round() as u8));
    }
}

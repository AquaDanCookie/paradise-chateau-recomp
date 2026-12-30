//! Font loading, hinted glyph rasterization and the glyph atlas.
use crate::err;
use crate::names::N;
use crate::object::Obj;
use crate::variant::Variant::*;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use rustc_hash::FxHashMap;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::cell::RefCell;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

pub const PAGE: usize = 1024;
#[derive(Clone, Copy, Default)]
pub struct Glyph {
    pub page: usize,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub left: i32,
    pub top: i32,
}
pub struct Font {
    data: Vec<u8>,
    upem: f32,
    asc: f32,
    desc: f32,
    kern: FxHashMap<(u16, u16), i16>,
    map: RefCell<FxHashMap<char, (u16, f32)>>,
    hint: RefCell<FxHashMap<u32, Option<Rc<HintingInstance>>>>,
}
pub struct Page {
    pub px: Vec<u8>,
    pub version: u32,
}
#[derive(Default)]
struct Atlas {
    pages: Vec<Page>,
    x: usize,
    y: usize,
    row: usize,
    map: FxHashMap<(u64, u16, u32, u8, u32), Option<Glyph>>,
}
thread_local! { static FONTS: RefCell<FxHashMap<u64, Option<Rc<Font>>>> = RefCell::default(); static ATLAS: RefCell<Atlas> = RefCell::default(); }

/// Pair kerning from GPOS lookups in glyph-pair form (PairPos format 1), or the legacy kern table.
fn kerning(f: &FontRef) -> FxHashMap<(u16, u16), i16> {
    let mut m = FxHashMap::default();
    if let Some(d) = f.table_data(skrifa::Tag::new(b"GPOS")) {
        let b = d.as_bytes();
        let u = |o: usize| b.get(o..o + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]])) as usize;
        let list = u(8);
        for l in 0..u(list) {
            let l = list + u(list + 2 + l * 2);
            if u(l) != 2 {
                continue;
            }
            for s in 0..u(l + 4) {
                let s = l + u(l + 6 + s * 2);
                let (cov, f1, f2) = (s + u(s + 2), u(s + 4), u(s + 6));
                if u(s) != 1 || f1 & 4 == 0 {
                    continue;
                }
                let first: Vec<usize> = if u(cov) == 1 {
                    (0..u(cov + 2)).map(|i| u(cov + 4 + i * 2)).collect()
                } else {
                    (0..u(cov + 2)).flat_map(|i| u(cov + 4 + i * 6)..=u(cov + 6 + i * 6)).collect()
                };
                let size = 2 + 2 * (f1.count_ones() + f2.count_ones()) as usize;
                let skip = 2 + 2 * (f1 & 3).count_ones() as usize;
                for (i, g) in first.iter().enumerate().take(u(s + 8)) {
                    let set = s + u(s + 10 + i * 2);
                    for k in 0..u(set) {
                        let r = set + 2 + k * size;
                        m.entry((*g as u16, u(r) as u16)).or_insert(u(r + skip) as u16 as i16);
                    }
                }
            }
        }
        if !m.is_empty() {
            return m;
        }
    }
    let Some(d) = f.table_data(skrifa::Tag::new(b"kern")) else { return m };
    let b = d.as_bytes();
    let u = |o: usize| b.get(o..o + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]));
    let mut o = 4;
    for _ in 0..u(2) {
        let (len, cov) = (u(o + 2) as usize, u(o + 4));
        if cov >> 8 == 0 && cov & 1 == 1 {
            for i in 0..u(o + 6) as usize {
                let e = o + 14 + i * 6;
                m.insert((u(e), u(e + 2)), u(e + 4) as i16);
            }
        }
        o += len.max(6);
    }
    m
}
pub fn get(o: &Obj) -> Option<Rc<Font>> {
    if let Some(f) = FONTS.with(|f| f.borrow().get(&o.id).cloned()) {
        return f;
    }
    let r = (|| {
        let data = match o.p(N::data) {
            PackedByteArray(b) => b.borrow().clone(),
            _ => return None,
        };
        let f = FontRef::new(&data).map_err(|e| err(&format!("font: {e}"))).ok()?;
        let upem = f.head().ok()?.units_per_em() as f32;
        let h = f.hhea().ok()?;
        let (asc, desc, kern) = (h.ascender().to_i16() as f32, -h.descender().to_i16() as f32, kerning(&f));
        Some(Rc::new(Font { data, upem, asc, desc, kern, map: Default::default(), hint: Default::default() }))
    })();
    FONTS.with(|f| f.borrow_mut().insert(o.id, r.clone()));
    r
}
impl Font {
    fn font(&self) -> FontRef<'_> {
        FontRef::new(&self.data).unwrap()
    }
    pub fn ascent(&self, s: u32) -> f32 {
        (self.asc * s as f32 / self.upem).ceil()
    }
    pub fn descent(&self, s: u32) -> f32 {
        (self.desc * s as f32 / self.upem).ceil()
    }
    pub fn height(&self, s: u32) -> f32 {
        self.ascent(s) + self.descent(s)
    }
    fn glyph(&self, c: char) -> (u16, f32) {
        *self.map.borrow_mut().entry(c).or_insert_with(|| {
            let f = self.font();
            let g = f.charmap().map(c).unwrap_or_default();
            (
                g.to_u32() as u16,
                f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(g).unwrap_or(0.0),
            )
        })
    }
    /// Glyph ids and pen advances. Above 20 px advances snap to whole pixels, carrying the remainder forward.
    pub fn shape(&self, text: &str, s: u32) -> Vec<(u16, f32)> {
        // Widths and kerning are rounded to 1/64 pixel the way FreeType and HarfBuzz do it.
        let upem = self.upem as i64;
        let scale = (((s as i64 * 64) << 16) + upem / 2) / upem;
        let width = |v: f32| (((v as i64 * scale + 32) >> 6) + 512) >> 10;
        let em = ((((scale * upem + 0x8000) >> 16) << 16) / upem) as i64;
        let pair = |v: i16| (v as i64 * em + 0x8000) >> 16;
        let g: Vec<_> = text
            .chars()
            .map(|c| {
                if c == '\n' || c == '\t' {
                    let sp = self.glyph(' ');
                    (sp.0, if c == '\t' { sp.1 * 4.0 } else { 0.0 })
                } else {
                    self.glyph(c)
                }
            })
            .collect();
        let mut rest = 0.0;
        (0..g.len())
            .map(|i| {
                let kern = g.get(i + 1).and_then(|n| self.kern.get(&(g[i].0, n.0))).copied().unwrap_or(0);
                let a = (width(g[i].1) + pair(kern)) as f32 / 64.0;
                if s <= 20 {
                    return (g[i].0, a);
                }
                let w = a + rest;
                let r = w.round();
                rest = w - r;
                (g[i].0, r)
            })
            .collect()
    }
    fn hinting(&self, s: u32) -> Option<Rc<HintingInstance>> {
        self.hint
            .borrow_mut()
            .entry(s)
            .or_insert_with(|| {
                let o = HintingOptions {
                    engine: Engine::Auto(None),
                    target: Target::Smooth {
                        mode: SmoothMode::Light,
                        symmetric_rendering: true,
                        preserve_linear_metrics: true,
                    },
                };
                HintingInstance::new(&self.font().outline_glyphs(), Size::new(s as f32), LocationRef::default(), o)
                    .ok()
                    .map(Rc::new)
            })
            .clone()
    }
}

#[derive(Default)]
struct Pen(Vec<zeno::Command>);
impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(zeno::Command::MoveTo([x, y].into()));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(zeno::Command::LineTo([x, y].into()));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.push(zeno::Command::QuadTo([a, b].into(), [x, y].into()));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.push(zeno::Command::CurveTo([a, b].into(), [c, d].into(), [x, y].into()));
    }
    fn close(&mut self) {
        self.0.push(zeno::Command::Close);
    }
}
/// Rasterized glyph in the atlas. `sub` is the horizontal quarter-pixel phase.
pub fn raster(o: &Obj, f: &Font, gid: u16, s: u32, sub: u8, outline: u32) -> Option<Glyph> {
    let key = (o.id, gid, s, sub, outline);
    if let Some(g) = ATLAS.with(|a| a.borrow().map.get(&key).copied()) {
        return g;
    }
    let g = (|| {
        let font = f.font();
        let glyph = font.outline_glyphs().get(GlyphId::new(gid as u32))?;
        let mut pen = Pen::default();
        let ok = match f.hinting(s) {
            Some(h) => glyph.draw(DrawSettings::hinted(&h, false), &mut pen).is_ok(),
            None => false,
        };
        if !ok {
            pen.0.clear();
            glyph.draw(DrawSettings::unhinted(Size::new(s as f32), LocationRef::default()), &mut pen).ok()?;
        }
        if pen.0.is_empty() {
            return None;
        }
        let fix = |p: &zeno::Vector| ((p.x * 64.0).round() as i64 + sub as i64 * 16, (p.y * 64.0).round() as i64);
        let mut ras = crate::gray::Raster::default();
        for c in &pen.0 {
            use zeno::Command::*;
            match c {
                MoveTo(p) => ras.move_to(fix(p)),
                LineTo(p) => ras.line_to(fix(p)),
                QuadTo(a, p) => ras.quad_to(fix(a), fix(p)),
                CurveTo(a, b, p) => ras.cubic_to(fix(a), fix(b), fix(p)),
                Close => ras.close(),
            }
        }
        let crate::gray::Bitmap { mut px, mut w, mut h, mut left, mut top } = ras.finish()?;
        if outline > 0 {
            let mut st = zeno::Stroke::new(outline as f32 * 0.5);
            st.join(zeno::Join::Round).cap(zeno::Cap::Round);
            let mut m = zeno::Mask::new(&pen.0);
            m.origin(zeno::Origin::BottomLeft).offset([sub as f32 * 0.25, 0.0]).style(st);
            let (mut q, r) = m.render();
            // Merge the filled glyph into its stroke so the outline has no hole.
            for y in 0..h {
                for x in 0..w {
                    let (i, j) = (x as i32 + left - r.left, y as i32 + r.top + r.height as i32 - top);
                    if i >= 0 && j >= 0 && (i as u32) < r.width && (j as u32) < r.height {
                        let k = j as usize * r.width as usize + i as usize;
                        q[k] = q[k].max(px[y * w + x]);
                    }
                }
            }
            (px, w, h, left, top) = (q, r.width as usize, r.height as usize, r.left, r.top + r.height as i32);
        }
        if w == 0 || h == 0 || w >= PAGE || h >= PAGE {
            return None;
        }
        ATLAS.with(|a| {
            let mut a = a.borrow_mut();
            if a.x + w + 1 > PAGE {
                a.x = 0;
                a.y += a.row + 1;
                a.row = 0;
            }
            if a.pages.is_empty() || a.y + h + 1 > PAGE {
                a.pages.push(Page { px: vec![0; PAGE * PAGE], version: 0 });
                (a.x, a.y, a.row) = (0, 0, 0);
            }
            let (x, y, page) = (a.x, a.y, a.pages.len() - 1);
            let p = &mut a.pages[page];
            for r in 0..h {
                p.px[(y + r) * PAGE + x..][..w].copy_from_slice(&px[r * w..][..w]);
            }
            p.version += 1;
            a.x += w + 1;
            a.row = a.row.max(h);
            Some(Glyph { page, x, y, w, h, left, top })
        })
    })();
    ATLAS.with(|a| a.borrow_mut().map.insert(key, g));
    g
}
pub fn with_page<R>(i: usize, f: impl FnOnce(&Page) -> R) -> Option<R> {
    ATLAS.with(|a| a.borrow().pages.get(i).map(f))
}

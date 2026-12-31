//! Turns the visible 2D items of a viewport into draw commands.
use crate::canvas::{self, drawn};
use crate::names::{name, Name, N};
use crate::object::Obj;
use crate::ops::iter;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use crate::{control, font, physics2, text, texture, theme};
#[allow(unused_imports)]
use std::string::String;

#[derive(Clone)]
pub enum Tex {
    White,
    Obj(Obj),
    Glyphs(usize),
    Video(Obj),
    View(Obj),
}
#[derive(Clone, Copy)]
#[repr(C)]
pub struct V2 {
    pub p: [f32; 2],
    pub uv: [f32; 2],
    pub c: [f32; 4],
}
#[derive(Clone)]
pub struct Cmd {
    pub tex: Tex,
    pub linear: bool,
    pub repeat: bool,
    pub mat: Option<Obj>,
    pub clip: Option<Rect2>,
    pub first: u32,
    pub count: u32,
    pub node: Option<Obj>,
    pub mask: Mask,
}
/// Child clipping: draw into the mask, draw inside it, or ignore it.
#[derive(Clone, Copy, PartialEq)]
pub enum Mask {
    Off,
    Write,
    Test,
}
#[derive(Default)]
pub struct List {
    pub v: Vec<V2>,
    pub i: Vec<u32>,
    pub cmds: Vec<Cmd>,
}

struct Ctx {
    linear: bool,
    repeat: bool,
    mat: Option<Obj>,
    clip: Option<Rect2>,
    mask: Mask,
}
struct Item {
    o: Obj,
    t: Transform2D,
    c: Color,
    z: i64,
    ctx: Ctx,
}

fn same_tex(a: &Tex, b: &Tex) -> bool {
    match (a, b) {
        (Tex::White, Tex::White) => true,
        (Tex::Obj(a), Tex::Obj(b)) => std::rc::Rc::ptr_eq(a, b),
        (Tex::Glyphs(a), Tex::Glyphs(b)) => a == b,
        _ => false,
    }
}
struct Pen<'a> {
    l: &'a mut List,
    t: Transform2D,
    c: Color,
    ctx: &'a Ctx,
    node: &'a Obj,
}
impl Pen<'_> {
    fn geo(&mut self, tex: Tex, linear: bool, v: &[(Vector2, Vector2, Color)], idx: &[u32]) {
        let b = self.l.v.len() as u32;
        for (p, uv, c) in v {
            let p = self.t.xform(*p);
            self.l.v.push(V2 { p: [p.x, p.y], uv: [uv.x, uv.y], c: c.mul(self.c).arr() });
        }
        self.l.i.extend(idx.iter().map(|i| i + b));
        let first = self.l.i.len() as u32 - idx.len() as u32;
        if let Some(k) = self.l.cmds.last_mut() {
            if same_tex(&k.tex, &tex)
                && k.linear == linear
                && k.repeat == self.ctx.repeat
                && k.clip == self.ctx.clip
                && k.mask == self.ctx.mask
                && k.mat.is_none()
                && self.ctx.mat.is_none()
                && k.node.is_none()
            {
                k.count += idx.len() as u32;
                return;
            }
        }
        self.l.cmds.push(Cmd {
            tex,
            linear,
            repeat: self.ctx.repeat,
            mat: self.ctx.mat.clone(),
            clip: self.ctx.clip,
            first,
            count: idx.len() as u32,
            node: self.ctx.mat.as_ref().map(|_| self.node.clone()),
            mask: self.ctx.mask,
        });
    }
    fn quad(&mut self, tex: Tex, r: Rect2, uv: Rect2, c: Color) {
        self.quad_f(tex, self.ctx.linear, r, uv, c);
    }
    fn quad_f(&mut self, tex: Tex, linear: bool, r: Rect2, uv: Rect2, c: Color) {
        let (a, b, mut u, mut v) = (r.position, r.end(), uv.position, uv.end());
        let s = crate::menu::scale();
        if s.fract() != 0.0 && r.size.x != 0.0 && r.size.y != 0.0 {
            // At uneven scales a pixel can sit exactly on the edge and read the neighbouring tile.
            let by = Vector2::new(uv.size.x / (r.size.x * s).abs(), uv.size.y / (r.size.y * s).abs()) * 0.01;
            (u, v) = (u + by, v - by);
        }
        let k = |x, y, p, q| (Vector2::new(x, y), Vector2::new(p, q), c);
        self.geo(
            tex,
            linear,
            &[k(a.x, a.y, u.x, u.y), k(b.x, a.y, v.x, u.y), k(b.x, b.y, v.x, v.y), k(a.x, b.y, u.x, v.y)],
            &[0, 1, 2, 0, 2, 3],
        );
    }
    fn fill(&mut self, r: Rect2, c: Color) {
        self.quad(Tex::White, r, Rect2::new(0.0, 0.0, 1.0, 1.0), c);
    }
    /// Draws `src` (in pixels of the texture as seen by scripts) into `dst`.
    fn tex(&mut self, t: &Obj, dst: Rect2, src: Option<Rect2>, c: Color) {
        if t.class.name == N::ViewportTexture {
            if let Some(v) = t.po(N::viewport) {
                self.quad(Tex::View(v), dst, Rect2::new(0.0, 0.0, 1.0, 1.0), c);
            }
            return;
        }
        if t.class.name == N::VideoTexture {
            if let Some(v) = t.po(N::player) {
                self.quad(Tex::Video(v), dst, Rect2::new(0.0, 0.0, 1.0, 1.0), c);
            }
            return;
        }
        let (b, base) = texture::source(t);
        let full = texture::size(&b);
        if full.x <= 0.0 || full.y <= 0.0 {
            return;
        }
        let s = src.map_or(base, |s| Rect2::from(base.position + s.position, s.size));
        self.quad(Tex::Obj(b), dst, Rect2::from(s.position / full, s.size / full), c);
    }
    fn nine(&mut self, t: &Obj, dst: Rect2, src: Rect2, m: [f32; 4], modes: (i64, i64), center: bool, c: Color) {
        let xs = [0.0, m[0], (dst.size.x - m[2]).max(m[0]), dst.size.x];
        let ys = [0.0, m[1], (dst.size.y - m[3]).max(m[1]), dst.size.y];
        // When both margins do not fit, the far one loses its inner part.
        let us = [0.0, m[0], src.size.x - (xs[3] - xs[2]), src.size.x];
        let vs = [0.0, m[1], src.size.y - (ys[3] - ys[2]), src.size.y];
        // Splits a middle span into repeats for the tiling modes.
        let cut = |d0: f32, d1: f32, s0: f32, s1: f32, mode: i64| -> Vec<(f32, f32, f32, f32)> {
            let (d, s) = (d1 - d0, s1 - s0);
            if d <= 0.0 || s <= 0.0 {
                return vec![];
            }
            match mode {
                1 => {
                    let n = (d / s).ceil() as usize;
                    (0..n.min(512))
                        .map(|i| {
                            let a = d0 + i as f32 * s;
                            let b = (a + s).min(d1);
                            (a, b, s0, s0 + (b - a))
                        })
                        .collect()
                }
                2 => {
                    let n = (d / s).round().max(1.0);
                    let k = d / n;
                    (0..(n as usize).min(512)).map(|i| (d0 + i as f32 * k, d0 + (i + 1) as f32 * k, s0, s1)).collect()
                }
                _ => vec![(d0, d1, s0, s1)],
            }
        };
        for j in 0..3 {
            for i in 0..3 {
                if i == 1 && j == 1 && !center {
                    continue;
                }
                for (y0, y1, v0, v1) in cut(ys[j], ys[j + 1], vs[j], vs[j + 1], if j == 1 { modes.1 } else { 0 }) {
                    for (x0, x1, u0, u1) in cut(xs[i], xs[i + 1], us[i], us[i + 1], if i == 1 { modes.0 } else { 0 }) {
                        self.tex(
                            t,
                            Rect2::new(dst.position.x + x0, dst.position.y + y0, x1 - x0, y1 - y0),
                            Some(Rect2::new(src.position.x + u0, src.position.y + v0, u1 - u0, v1 - v0)),
                            c,
                        );
                    }
                }
            }
        }
    }
    fn poly(&mut self, p: &[Vector2], c: Color) {
        let ix = triangulate(p);
        let v: Vec<_> = p.iter().map(|p| (*p, Vector2::ZERO, c)).collect();
        self.geo(Tex::White, false, &v, &ix);
    }
    fn style(&mut self, s: &Obj, r: Rect2) {
        match s.class.name {
            N::StyleBoxTexture => {
                let Some(t) = s.po(N::texture) else { return };
                let src = s.p(N::region_rect).rect();
                let src = if src.has_area() { src } else { Rect2::from(Vector2::ZERO, texture::size(&t)) };
                let g = |n| s.pf(n);
                let e = [N::expand_margin_left, N::expand_margin_top, N::expand_margin_right, N::expand_margin_bottom]
                    .map(g);
                let r = Rect2::new(
                    r.position.x - e[0],
                    r.position.y - e[1],
                    r.size.x + e[0] + e[2],
                    r.size.y + e[1] + e[3],
                );
                self.nine(
                    &t,
                    r,
                    src,
                    [N::texture_margin_left, N::texture_margin_top, N::texture_margin_right, N::texture_margin_bottom]
                        .map(g),
                    (s.pi(N::axis_stretch_horizontal), s.pi(N::axis_stretch_vertical)),
                    s.pb(N::draw_center),
                    s.p(N::modulate_color).color(),
                );
            }
            N::StyleBoxFlat => {
                let g = |n| s.pf(n);
                let e = [N::expand_margin_left, N::expand_margin_top, N::expand_margin_right, N::expand_margin_bottom]
                    .map(g);
                let r = Rect2::new(
                    r.position.x - e[0],
                    r.position.y - e[1],
                    r.size.x + e[0] + e[2],
                    r.size.y + e[1] + e[3],
                );
                let b =
                    [N::border_width_left, N::border_width_top, N::border_width_right, N::border_width_bottom].map(g);
                let mut rad = [
                    N::corner_radius_top_left,
                    N::corner_radius_top_right,
                    N::corner_radius_bottom_right,
                    N::corner_radius_bottom_left,
                ]
                .map(g);
                let lim = r.size.x.min(r.size.y) * 0.5;
                for x in &mut rad {
                    *x = x.min(lim);
                }
                let n = s.pi(N::corner_detail).max(1) as usize;
                let inner = Rect2::new(
                    r.position.x + b[0],
                    r.position.y + b[1],
                    r.size.x - b[0] - b[2],
                    r.size.y - b[1] - b[3],
                );
                let ir = [
                    rad[0] - b[0].max(b[1]),
                    rad[1] - b[2].max(b[1]),
                    rad[2] - b[2].max(b[3]),
                    rad[3] - b[0].max(b[3]),
                ]
                .map(|v| v.max(0.0));
                let (out, inn) = (rounded(r, rad, n), rounded(inner, ir, n));
                if s.pb(N::draw_center) && inner.has_area() {
                    self.fan(&inn, s.p(N::bg_color).color());
                }
                if b.iter().any(|v| *v > 0.0) {
                    let c = s.p(N::border_color).color();
                    let k = out.len() as u32;
                    let v: Vec<_> = out.iter().chain(&inn).map(|p| (*p, Vector2::ZERO, c)).collect();
                    let ix: Vec<u32> = (0..k)
                        .flat_map(|i| {
                            let j = (i + 1) % k;
                            [i, j, k + j, i, k + j, k + i]
                        })
                        .collect();
                    self.geo(Tex::White, false, &v, &ix);
                }
            }
            _ => {}
        }
    }
    fn fan(&mut self, p: &[Vector2], c: Color) {
        let v: Vec<_> = p.iter().map(|p| (*p, Vector2::ZERO, c)).collect();
        let ix: Vec<u32> = (2..p.len() as u32).flat_map(|i| [0, i - 1, i]).collect();
        self.geo(Tex::White, false, &v, &ix);
    }
    fn glyphs(&mut self, l: &text::Line, at: Vector2, c: Color, outline: u32, max: Option<usize>, own: bool) {
        // At uneven scales a control can start between two pixels, where a glyph would lose a row of dots.
        let shift = {
            let (t, s) = (&self.t, crate::menu::scale());
            let still = t.basis_xform(Vector2::new(1.0, 0.0)) == Vector2::new(1.0, 0.0);
            let from = t.origin * s;
            if s.fract() == 0.0 || !still {
                Vector2::ZERO
            } else {
                (from.round() - from) / s
            }
        };
        for g in &l.g {
            if max.is_some_and(|m| g.ix >= m) {
                return;
            }
            let c = if own { g.color.map_or(c, |k| Color::new(k.r, k.g, k.b, k.a * c.a)) } else { c };
            if g.underline && own {
                self.fill(Rect2::new(at.x + g.x, (at.y + 2.0).round(), g.adv, 1.0), c);
            }
            if g.blank {
                continue;
            }
            let Some(f) = font::get(&g.font) else { continue };
            let fx = g.fx.map_or(Vector2::ZERO, |f| f.at(at.x + g.x, g.ix, crate::scene::tree().time.get()));
            let x = at.x + g.x + fx.x;
            // Glyphs are drawn at the size they end up on screen, so text gains detail with the resolution.
            let s = crate::menu::scale();
            let size = ((g.size as f32 * s).round() as u32).max(1);
            let x = x * s;
            let (px, sub) = if size <= 16 {
                let q = (x * 4.0 + 0.5).floor();
                ((q / 4.0).floor(), (q.rem_euclid(4.0)) as u8)
            } else if size <= 20 {
                let q = (x * 2.0 + 0.5).floor();
                ((q / 2.0).floor(), (q.rem_euclid(2.0)) as u8 * 2)
            } else {
                (x.round(), 0)
            };
            if let Some(k) = font::raster(&g.font, &f, g.gid, size, sub, (outline as f32 * s).round() as u32) {
                let p = font::PAGE as f32;
                self.quad_f(
                    Tex::Glyphs(k.page),
                    false,
                    Rect2::new(
                        (px + k.left as f32) / s + shift.x,
                        (((at.y + fx.y) * s).round() - k.top as f32) / s + shift.y,
                        k.w as f32 / s,
                        k.h as f32 / s,
                    ),
                    Rect2::new(k.x as f32 / p, k.y as f32 / p, k.w as f32 / p, k.h as f32 / p),
                    c,
                );
            }
        }
    }
}
/// The guest book's paper is a fixed picture made for 640x480, while the book grows with a wider picture. This fills the
/// book again, cropping the paper instead of stretching it.
fn page(o: &Obj, src: Rect2, dst: Rect2) -> (Rect2, Rect2) {
    let extra = (crate::menu::view().x - 640) as f32;
    let Some(p) = o.n().parent().filter(|p| extra > 0.0 && p.class.control) else { return (src, dst) };
    let (now, k, x) = (p.n().place.size.get().x, o.n().place.scale.get().x, o.n().place.pos.get().x);
    let (a, b) = (x + dst.position.x * k, x + dst.end().x * k);
    // Only a picture that used to reach from one edge to the other.
    if k <= 0.0 || (a + b - (now - extra)).abs() > 4.0 || b - a < (now - extra) * 0.8 {
        return (src, dst);
    }
    let part = (b - a) / (now - 2.0 * a);
    let high = src.size.y * part;
    (
        Rect2::new(src.position.x, src.position.y + (src.size.y - high) * 0.5, src.size.x, high),
        Rect2::new(dst.position.x, dst.position.y, dst.size.x / part, dst.size.y),
    )
}
/// Some of the game's screen fades and boards have a fixed size that covers 640x480. In a wider picture they have to
/// cover all of it as well.
fn cover(t: &Transform2D, r: Rect2) -> Rect2 {
    let v = crate::menu::view();
    let (a, b) = (t.xform(r.position), t.xform(r.end()));
    if v.x <= 640 || b.x - a.x < 640.0 || a.y > 0.0 || b.y < v.y as f32 {
        return r;
    }
    let back = t.affine_inverse();
    let from = back.xform(Vector2::new(a.x.min(0.0), a.y));
    Rect2::from(from, back.xform(Vector2::new(b.x.max(v.x as f32), b.y)) - from)
}
fn rounded(r: Rect2, rad: [f32; 4], n: usize) -> Vec<Vector2> {
    let (a, b) = (r.position, r.end());
    let c = [
        Vector2::new(a.x + rad[0], a.y + rad[0]),
        Vector2::new(b.x - rad[1], a.y + rad[1]),
        Vector2::new(b.x - rad[2], b.y - rad[2]),
        Vector2::new(a.x + rad[3], b.y - rad[3]),
    ];
    (0..4)
        .flat_map(|k| {
            (0..=n).map(move |i| {
                let t = std::f32::consts::FRAC_PI_2 * (k as f32 + 2.0 + i as f32 / n as f32);
                c[k] + Vector2::new(t.cos(), t.sin()) * rad[k]
            })
        })
        .collect()
}
/// Ear clipping for simple polygons.
fn triangulate(p: &[Vector2]) -> Vec<u32> {
    let mut ix: Vec<usize> = (0..p.len()).collect();
    let area: f32 = (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum();
    if area < 0.0 {
        ix.reverse();
    }
    let mut out = vec![];
    let mut guard = 0;
    while ix.len() > 2 && guard < 10_000 {
        let n = ix.len();
        let Some(i) = (0..n)
            .find(|i| {
                let (a, b, c) = (p[ix[(i + n - 1) % n]], p[ix[*i]], p[ix[(i + 1) % n]]);
                if (b - a).cross(c - b) <= 0.0 {
                    return false;
                }
                !ix.iter().any(|k| {
                    let q = p[*k];
                    q != a
                        && q != b
                        && q != c
                        && (b - a).cross(q - a) >= 0.0
                        && (c - b).cross(q - b) >= 0.0
                        && (a - c).cross(q - c) >= 0.0
                })
            })
            .or(Some(0))
        else {
            break;
        };
        out.extend([ix[(i + n - 1) % n] as u32, ix[i] as u32, ix[(i + 1) % n] as u32]);
        ix.remove(i);
        guard += 1;
    }
    out
}

fn collect(o: &Obj, t: Transform2D, c: Color, z: i64, ctx: Ctx, out: &mut Vec<Item>) {
    if !o.pb(N::visible) {
        return;
    }
    let t = t.mul(&drawn(o));
    let c = c.mul(o.p(N::modulate).color());
    let z = if o.pb(N::z_as_relative) { z } else { 0 } + o.pi(N::z_index);
    let linear = match o.pi(N::texture_filter) {
        0 => ctx.linear,
        1 | 3 | 5 => false,
        _ => true,
    };
    let repeat = match o.pi(N::texture_repeat) {
        0 => ctx.repeat,
        1 => false,
        _ => true,
    };
    let mat = o.po(N::material).filter(|m| m.is(N::ShaderMaterial)).or_else(|| {
        if o.pb(N::use_parent_material) {
            ctx.mat.clone()
        } else {
            None
        }
    });
    let mut clip = ctx.clip;
    let mk = |linear, repeat, mat: Option<Obj>, clip, mask| Ctx { linear, repeat, mat, clip, mask };
    let cc = o.pi(N::clip_children);
    let own = if cc > 0 { Mask::Write } else { ctx.mask };
    let own_c = c.mul(o.p(N::self_modulate).color());
    // Mode 2 shows the node itself as well as using it as the stencil for its children.
    if cc == 2 {
        out.push(Item { o: o.clone(), t, c: own_c, z, ctx: mk(linear, repeat, mat.clone(), clip, ctx.mask) });
    }
    out.push(Item { o: o.clone(), t, c: own_c, z, ctx: mk(linear, repeat, mat.clone(), clip, own) });
    if o.class.control && o.pb(N::clip_contents) || o.is(N::RichTextLabel) {
        let r = t.xform_rect(Rect2::from(Vector2::ZERO, o.n().place.size.get()));
        clip = Some(clip.map_or(r, |c| c.intersection(r)));
    }
    if o.is(N::RichTextLabel) {
        let i = out.len() - 1;
        out[i].ctx.clip = clip;
    }
    let me = out.len() - 1;
    let mut shift = 0;
    let mask = if cc > 0 { Mask::Test } else { ctx.mask };
    for k in o.n().children.borrow().iter() {
        if !k.class.canvas {
            nested(k, out, z, linear, repeat, clip, mask);
            continue;
        }
        let b = out.len();
        collect(k, t, c, z, mk(linear, repeat, mat.clone(), clip, mask), out);
        // A child flagged to draw behind goes before its parent.
        if out.len() > b && k.pb(N::show_behind_parent) {
            let v: Vec<Item> = out.drain(b..).collect();
            let at = me + shift;
            shift += v.len();
            out.splice(at..at, v);
        }
    }
}
/// Plain nodes between canvas items reset the transform.
fn nested(o: &Obj, out: &mut Vec<Item>, z: i64, linear: bool, repeat: bool, clip: Option<Rect2>, mask: Mask) {
    if o.is(N::CanvasLayer) || o.is(N::Viewport) {
        return;
    }
    for k in o.n().children.borrow().iter() {
        if k.class.canvas {
            collect(k, Transform2D::IDENTITY, Color::WHITE, z, Ctx { linear, repeat, mat: None, clip, mask }, out);
        } else {
            nested(k, out, z, linear, repeat, clip, mask);
        }
    }
}

pub fn build(view: &Obj) -> List {
    let mut l = List::default();
    let mut layers: Vec<(i64, usize, Obj)> = vec![(0, 0, view.clone())];
    fn scan(o: &Obj, out: &mut Vec<(i64, usize, Obj)>) {
        for c in o.n().children.borrow().iter() {
            if c.is(N::Viewport) || (c.class.canvas && !c.pb(N::visible)) {
                continue;
            }
            if c.is(N::CanvasLayer) && c.pb(N::visible) {
                let n = out.len();
                out.push((c.pi(N::layer), n, c.clone()));
            }
            if !c.is(N::CanvasLayer) || c.pb(N::visible) {
                scan(c, out);
            }
        }
    }
    scan(view, &mut layers);
    layers.sort_by_key(|l| (l.0, l.1));
    for (_, _, o) in layers {
        let t = if o.is(N::CanvasLayer) { canvas::layer_xf(&o) } else { crate::camera::canvas2d(&o) };
        let mut items = vec![];
        fn below(o: &Obj, t: Transform2D, out: &mut Vec<Item>) {
            for c in o.n().children.borrow().iter() {
                if c.is(N::Viewport) || c.is(N::CanvasLayer) {
                    continue;
                }
                if c.class.canvas {
                    collect(
                        c,
                        t,
                        Color::WHITE,
                        0,
                        Ctx { linear: false, repeat: false, mat: None, clip: None, mask: Mask::Off },
                        out,
                    );
                } else {
                    below(c, t, out);
                }
            }
        }
        below(&o, t, &mut items);
        items.sort_by_key(|i| i.z);
        for i in &items {
            if i.c.a > 0.0 || i.ctx.mat.is_some() {
                item(i, &mut l);
            }
        }
    }
    l
}

fn item(i: &Item, l: &mut List) {
    let o = &i.o;
    let mut p = Pen { l, t: i.t, c: i.c, ctx: &i.ctx, node: o };
    let size = o.n().place.size.get();
    let full = Rect2::from(Vector2::ZERO, size);
    match o.class.name {
        N::ColorRect => p.fill(cover(&p.t, full), o.p(N::color).color()),
        N::Panel | N::PanelContainer => {
            if let Some(s) = theme::style(o, N::panel) {
                p.style(&s, cover(&p.t, full));
            }
        }
        N::TextureRect => {
            if let Some(t) = o.po(N::texture) {
                fitted(&mut p, o, &t, full, o.pi(N::stretch_mode));
            }
        }
        N::NinePatchRect => {
            if let Some(t) = o.po(N::texture) {
                let r = o.p(N::region_rect).rect();
                let r = if r.has_area() { r } else { Rect2::from(Vector2::ZERO, texture::size(&t)) };
                p.nine(
                    &t,
                    full,
                    r,
                    [N::patch_margin_left, N::patch_margin_top, N::patch_margin_right, N::patch_margin_bottom]
                        .map(|n| o.pf(n)),
                    (o.pi(N::axis_stretch_horizontal), o.pi(N::axis_stretch_vertical)),
                    o.pb(N::draw_center),
                    Color::WHITE,
                );
            }
        }
        N::Label => label(&mut p, o, size),
        N::RichTextLabel => rich(&mut p, o, size),
        N::Button | N::CheckBox | N::CheckButton => button(&mut p, o, full),
        N::TextureButton => {
            let n = match control::draw_mode(o) {
                1 | 4 => [N::texture_pressed, N::texture_hover, N::texture_normal],
                2 => [N::texture_hover, N::texture_normal, N::texture_normal],
                3 => [N::texture_disabled, N::texture_normal, N::texture_normal],
                _ => [N::texture_normal; 3],
            };
            if let Some(t) = n.iter().find_map(|n| o.po(*n)) {
                fitted(&mut p, o, &t, full, o.pi(N::stretch_mode));
            }
            if control::focus_visible(o) {
                if let Some(t) = o.po(N::texture_focused) {
                    fitted(&mut p, o, &t, full, o.pi(N::stretch_mode));
                }
            }
        }
        N::ProgressBar => {
            if let Some(s) = theme::style(o, N::background) {
                p.style(&s, full);
            }
            let w = (size.x * control::ratio(o) as f32).round();
            if w > 0.0 {
                if let Some(s) = theme::style(o, N::fill) {
                    p.style(&s, Rect2::new(0.0, 0.0, w, size.y));
                }
            }
        }
        N::ReferenceRect => {
            if !o.pb(N::editor_only) {
                let w = o.pf(N::border_width);
                let c = o.p(N::border_color).color();
                for r in [
                    Rect2::new(0.0, 0.0, size.x, w),
                    Rect2::new(0.0, size.y - w, size.x, w),
                    Rect2::new(0.0, 0.0, w, size.y),
                    Rect2::new(size.x - w, 0.0, w, size.y),
                ] {
                    p.fill(r, c);
                }
            }
        }
        N::VideoStreamPlayer => {
            if o.ext::<crate::video::Video>().frame.borrow().is_some() {
                let keep = p.ctx.linear;
                p.quad_f(Tex::Video(o.clone()), keep, full, Rect2::new(0.0, 0.0, 1.0, 1.0), Color::WHITE);
            }
        }
        N::SubViewportContainer => {
            for v in o.n().children.borrow().iter() {
                if v.is(N::SubViewport) {
                    let z = if o.pb(N::stretch) { size } else { v.p(N::size).vec2() };
                    p.quad(
                        Tex::View(v.clone()),
                        Rect2::from(Vector2::ZERO, z),
                        Rect2::new(0.0, 0.0, 1.0, 1.0),
                        Color::WHITE,
                    );
                }
            }
        }
        N::TabContainer => tabs(&mut p, o, size),
        N::LineEdit | N::ItemList => {
            p.fill(full, Color::new(0.1, 0.1, 0.1, 0.8));
            items(&mut p, o, size);
        }
        N::Sprite2D | N::AnimatedSprite2D => {
            if let Some((t, src, dst)) = texture::sprite_quad(o) {
                let (src, dst) = page(o, src, dst);
                let f = texture::size(&t);
                let mut uv = Rect2::from(src.position / f, src.size / f);
                if o.pb(N::flip_h) {
                    uv.position.x += uv.size.x;
                    uv.size.x = -uv.size.x;
                }
                if o.pb(N::flip_v) {
                    uv.position.y += uv.size.y;
                    uv.size.y = -uv.size.y;
                }
                // Sprites snap to whole pixels only when unrotated, which nearest sampling does already.
                p.quad(Tex::Obj(t), dst, uv, Color::WHITE);
            }
        }
        N::Polygon2D => {
            if let PackedVector2Array(v) = o.p(N::polygon) {
                let off = o.p(N::offset).vec2();
                let v: Vec<Vector2> = v.borrow().iter().map(|q| *q + off).collect();
                if v.len() > 2 {
                    p.poly(&v, o.p(N::color).color());
                }
            }
        }
        N::Line2D => line(&mut p, o),
        N::TileMapLayer => {
            if let Some(set) = o.po(N::tile_set).filter(|_| o.pb(N::enabled)) {
                let z = physics2::tile_size(o);
                let mut cells: Vec<_> = physics2::tiles(o).iter().map(|(k, t)| (*k, *t)).collect();
                cells.sort_by_key(|c| (c.0 .1, c.0 .0));
                for ((x, y), t) in cells {
                    let Some(a) = physics2::atlas(&set, t.source) else { continue };
                    let Some(tx) = a.po(N::texture) else { continue };
                    let r = physics2::tile_region(&a, t.atlas);
                    let at = (Vector2::new(x as f32, y as f32) + Vector2::splat(0.5)) * z - r.size * 0.5;
                    p.tex(&tx, Rect2::from(at, r.size), Some(r), Color::WHITE);
                }
            }
        }
        N::CPUParticles2D => {
            if !o.has_ext() {
                return;
            }
            let e = o.ext::<physics2::Emitter>();
            let t = o.po(N::texture);
            let z = t.as_ref().map_or(Vector2::ONE, |t| texture::size(t));
            if !o.pb(N::local_coords) {
                p.t = canvas::canvas_xf(o);
            }
            for q in e.list.borrow().iter().filter(|q| q.alive) {
                let s = z * q.size;
                let x = Transform2D::from_rot_scale(q.ang, Vector2::ONE, Vector2::new(q.pos.x, q.pos.y));
                let k = |a: f32, b: f32| {
                    (x.xform(Vector2::new(a, b) * s * 0.5), Vector2::new(a * 0.5 + 0.5, b * 0.5 + 0.5), q.color)
                };
                p.geo(
                    t.as_ref().map_or(Tex::White, |t| Tex::Obj(t.clone())),
                    false,
                    &[k(-1.0, -1.0), k(1.0, -1.0), k(1.0, 1.0), k(-1.0, 1.0)],
                    &[0, 1, 2, 0, 2, 3],
                );
            }
        }
        _ => {}
    }
}
fn fitted(p: &mut Pen, o: &Obj, t: &Obj, full: Rect2, mode: i64) {
    let z = texture::size(t);
    if z.x <= 0.0 || z.y <= 0.0 {
        return;
    }
    let s = full.size;
    let k = (s.x / z.x).min(s.y / z.y);
    let mut src = None;
    let r = match mode {
        0 => full,
        1 => {
            let (nx, ny) = ((s.x / z.x).ceil() as i32, (s.y / z.y).ceil() as i32);
            for y in 0..ny {
                for x in 0..nx {
                    let a = Vector2::new(x as f32 * z.x, y as f32 * z.y);
                    let q = z.min(s - a);
                    p.tex(t, Rect2::from(a, q), Some(Rect2::from(Vector2::ZERO, q)), Color::WHITE);
                }
            }
            return;
        }
        2 => Rect2::from(Vector2::ZERO, z),
        3 => Rect2::from((s - z) * 0.5, z),
        4 => Rect2::from(Vector2::ZERO, z * k),
        5 => Rect2::from((s - z * k) * 0.5, z * k),
        _ => {
            let c = (s.x / z.x).max(s.y / z.y);
            let q = s / c;
            src = Some(Rect2::from((z - q) * 0.5, q));
            full
        }
    };
    let (fh, fv) = (o.pb(N::flip_h), o.pb(N::flip_v));
    if fh || fv {
        let (b, base) = texture::source(t);
        let f = texture::size(&b);
        let q = src.map_or(base, |s| Rect2::from(base.position + s.position, s.size));
        let mut uv = Rect2::from(q.position / f, q.size / f);
        if fh {
            uv.position.x += uv.size.x;
            uv.size.x = -uv.size.x;
        }
        if fv {
            uv.position.y += uv.size.y;
            uv.size.y = -uv.size.y;
        }
        p.quad(Tex::Obj(b), r, uv, Color::WHITE);
    } else {
        p.tex(t, r, src, Color::WHITE);
    }
}
fn lines(
    p: &mut Pen,
    o: &Obj,
    b: &text::Block,
    r: Rect2,
    h: i64,
    v: i64,
    gap: f32,
    color: Color,
    max: Option<usize>,
    rich: bool,
) {
    let c = |n| theme::constant(o, n);
    let total = b.height(gap);
    let y = r.position.y
        + match v {
            1 => ((r.size.y - total) / 2.0).floor(),
            2 => r.size.y - total,
            _ => 0.0,
        };
    let (shadow, outline) = (
        theme::lookup(o, "colors", N::font_shadow_color, None).map_or(Color::new(0.0, 0.0, 0.0, 0.0), |c| c.color()),
        c(N::outline_size) as u32,
    );
    let off = Vector2::new(c(N::shadow_offset_x), c(N::shadow_offset_y));
    for pass in 0..3 {
        let mut y2 = y;
        for l in &b.lines {
            let a = if rich { l.align } else { h };
            let x = r.position.x
                + match a {
                    1 => ((r.size.x - l.w) / 2.0).floor(),
                    2 => r.size.x - l.w,
                    _ => 0.0,
                };
            let at = Vector2::new(x, y2 + l.asc);
            match pass {
                0 if shadow.a > 0.0 => p.glyphs(l, at + off, shadow, 0, max, false),
                1 if outline > 0 => p.glyphs(l, at, theme::color(o, N::font_outline_color), outline, max, false),
                2 => p.glyphs(l, at, color, 0, max, true),
                _ => {}
            }
            y2 += l.h + gap;
        }
    }
}
fn label(p: &mut Pen, o: &Obj, size: Vector2) {
    let b = text::block(o, size.x);
    let st = theme::style(o, N::normal).map_or([0.0; 4], |s| theme::margins(&s));
    let r = Rect2::new(st[0], st[1], size.x - st[0] - st[2], size.y - st[1] - st[3]);
    lines(
        p,
        o,
        &b,
        r,
        o.pi(N::horizontal_alignment),
        o.pi(N::vertical_alignment),
        theme::constant(o, N::line_spacing),
        theme::color(o, N::font_color),
        text::shown(o),
        false,
    );
}
fn rich(p: &mut Pen, o: &Obj, size: Vector2) {
    let b = text::block(o, size.x);
    lines(
        p,
        o,
        &b,
        Rect2::from(Vector2::ZERO, size),
        0,
        o.pi(N::vertical_alignment),
        theme::constant(o, N::line_separation),
        theme::color(o, N::default_color),
        text::shown(o),
        true,
    );
}
fn button(p: &mut Pen, o: &Obj, full: Rect2) {
    let m = control::draw_mode(o);
    let has = |n: Name| theme::lookup(o, "styles", n, None).is_some();
    let (st, col, icon) = match m {
        1 => (N::pressed, N::font_pressed_color, N::icon_pressed_color),
        2 => (N::hover, N::font_hover_color, N::icon_hover_color),
        3 => (N::disabled, N::font_disabled_color, N::icon_disabled_color),
        4 => (
            if has(N::hover_pressed) { N::hover_pressed } else { N::pressed },
            N::font_hover_pressed_color,
            N::icon_hover_pressed_color,
        ),
        _ => (
            N::normal,
            if control::focus_visible(o) { N::font_focus_color } else { N::font_color },
            if control::focus_visible(o) { N::icon_focus_color } else { N::icon_normal_color },
        ),
    };
    let s = theme::style(o, st);
    if !o.pb(N::flat) || m != 0 {
        if let Some(s) = &s {
            p.style(s, full);
        }
    }
    if control::focus_visible(o) {
        if let Some(s) = theme::style(o, N::focus) {
            p.style(&s, full);
        }
    }
    let mg = s.map_or([0.0; 4], |s| theme::margins(&s));
    let mut r = Rect2::new(mg[0], mg[1], full.size.x - mg[0] - mg[2], full.size.y - mg[1] - mg[3]);
    let t = o.ps(N::text);
    if let Some(i) = o.po(N::icon) {
        let z = texture::size(&i);
        let max = theme::constant(o, N::icon_max_width);
        let z = if o.pb(N::expand_icon) {
            let k = (r.size.x / z.x).min(r.size.y / z.y);
            let k = if max > 0.0 { k.min(max / z.x) } else { k };
            z * k
        } else {
            control::icon_size(o).unwrap_or(z)
        };
        let x = match o.pi(N::icon_alignment) {
            1 => (r.size.x - z.x) / 2.0,
            2 => r.size.x - z.x,
            _ => 0.0,
        };
        p.tex(
            &i,
            Rect2::new((r.position.x + x).floor(), (r.position.y + (r.size.y - z.y) / 2.0).floor(), z.x, z.y),
            None,
            theme::color(o, icon),
        );
        if !t.is_empty() {
            let g = z.x + theme::constant(o, N::h_separation).max(0.0);
            if o.pi(N::icon_alignment) == 0 {
                r.position.x += g;
                r.size.x -= g;
            } else if o.pi(N::icon_alignment) == 2 {
                r.size.x -= g;
            }
        }
    }
    if !t.is_empty() {
        let b = text::simple(o, &t, r.size.x, o.pi(N::autowrap_mode));
        lines(p, o, &b, r, o.pi(N::alignment), 1, 0.0, theme::color(o, col), None, false);
    }
}
fn tabs(p: &mut Pen, o: &Obj, size: Vector2) {
    let h = control::tab_height(o);
    if let Some(s) = theme::style(o, N::panel) {
        p.style(&s, Rect2::new(0.0, h, size.x, size.y - h));
    }
    if h <= 0.0 {
        return;
    }
    let spans = control::tab_spans(o);
    for (i, k) in o.n().kids().iter().filter(|k| k.class.control).enumerate() {
        let on = i as i64 == o.pi(N::current_tab);
        let st = theme::style(o, if on { N::tab_selected } else { N::tab_unselected });
        let m = st.as_ref().map_or([0.0; 4], theme::margins);
        let b = text::simple(o, &control::tab_title(k), 0.0, 0);
        let (x, w) = spans[i];
        let r = Rect2::new(x, 0.0, w, h);
        if let Some(s) = st {
            p.style(&s, r);
        }
        lines(
            p,
            o,
            &b,
            Rect2::new(x + m[0], m[1], b.width().ceil(), h - m[1] - m[3]),
            0,
            1,
            0.0,
            theme::color(o, if on { N::font_selected_color } else { N::font_unselected_color }),
            None,
            false,
        );
    }
}
fn items(p: &mut Pen, o: &Obj, size: Vector2) {
    let t: Vec<std::rc::Rc<str>> = if o.is(N::LineEdit) {
        vec![o.ps(N::text)]
    } else {
        iter(&o.stored(name("metadata/_items")).unwrap_or(Variant::from(Vec::<Variant>::new())))
            .map(|v| v.str())
            .collect()
    };
    let mut y = 2.0;
    for s in t {
        let b = text::simple(o, &s, 0.0, 0);
        let h = b.height(0.0);
        if y + h > size.y + 1.0 {
            break;
        }
        lines(p, o, &b, Rect2::new(4.0, y, size.x, h), 0, 0, 0.0, Color::WHITE, None, false);
        y += h + 2.0;
    }
}
fn line(p: &mut Pen, o: &Obj) {
    let PackedVector2Array(v) = o.p(N::points) else { return };
    let v = v.borrow();
    let (w, c) = (o.pf(N::width) * 0.5, o.p(N::default_color).color());
    let disc = |p: &mut Pen, a: Vector2| {
        let q: Vec<Vector2> = (0..12)
            .map(|i| {
                let t = i as f32 / 12.0 * std::f32::consts::TAU;
                a + Vector2::new(t.cos(), t.sin()) * w
            })
            .collect();
        p.fan(&q, c);
    };
    let n = v.len();
    let closed = o.pb(N::closed) && n > 2;
    for i in 0..if closed { n } else { n.saturating_sub(1) } {
        let (a, b) = (v[i], v[(i + 1) % n]);
        let d = (b - a).normalized().orthogonal() * w;
        p.fan(&[a + d, b + d, b - d, a - d], c);
    }
    if o.pi(N::joint_mode) == 2 {
        for i in 1..n.saturating_sub(1) {
            disc(p, v[i]);
        }
    }
    if o.pi(N::begin_cap_mode) == 2 && n > 0 {
        disc(p, v[0]);
    }
    if o.pi(N::end_cap_mode) == 2 && n > 0 {
        disc(p, v[n - 1]);
    }
}

//! Texture resources and script-visible images.
use crate::image::{Fmt, Img, ImgCell, Tex};
use crate::names::{Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::ops::iter;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

pub fn handler(c: Name) -> Option<&'static Handler> {
    static T: Handler = Handler { call: Some(tex_call), ..H };
    static I: Handler = Handler { call: Some(img_call), changed: Some(img_changed), ..H };
    static G: Handler = Handler {
        call: Some(|o, m, a| {
            Some(match m {
                N::sample => gradient(o, a[0].f32()).into(),
                N::add_point => {
                    let (mut f, mut c) = stops(o);
                    f.push(a[0].f32());
                    c.push(a[1].color());
                    o.put(N::offsets, f.into());
                    o.put(N::colors, c.into());
                    Nil
                }
                N::set_color => {
                    let (_, mut c) = stops(o);
                    c[a[0].int() as usize] = a[1].color();
                    o.put(N::colors, c.into());
                    Nil
                }
                N::set_offset => {
                    let (mut f, _) = stops(o);
                    f[a[0].int() as usize] = a[1].f32();
                    o.put(N::offsets, f.into());
                    Nil
                }
                N::get_point_count => Int(stops(o).0.len() as i64),
                _ => return None,
            })
        }),
        ..H
    };
    static C: Handler = Handler {
        call: Some(|o, m, a| {
            Some(match m {
                N::sample | N::sample_baked => curve(o, a[0].f32()).into(),
                N::add_point => {
                    let d = o.p(N::_data);
                    let v = if let Array(v) = d { v } else { shared(vec![]) };
                    v.borrow_mut().extend([
                        a[0].clone(),
                        Float(a.get(1).map_or(0.0, |x| x.float())),
                        Float(a.get(2).map_or(0.0, |x| x.float())),
                        Int(0),
                        Int(0),
                    ]);
                    o.put(N::_data, Array(v));
                    Int(0)
                }
                N::get_point_count => Int(iter(&o.p(N::_data)).count() as i64 / 5),
                _ => return None,
            })
        }),
        ..H
    };
    static M: Handler = Handler {
        call: Some(|o, m, a| {
            let k = |n: &Variant| crate::names::name(&format!("shader_parameter/{}", n.str()));
            Some(match m {
                N::set_shader_parameter => {
                    o.put(k(&a[0]), a[1].clone());
                    Nil
                }
                N::get_shader_parameter => o.stored(k(&a[0])).unwrap_or_default(),
                _ => return None,
            })
        }),
        ..H
    };
    Some(match c {
        N::ShaderMaterial => &M,
        N::Texture2D => &T,
        N::Image => &I,
        N::Gradient => &G,
        N::Curve => &C,
        _ => return None,
    })
}
pub fn copied(from: &Obj, to: &Obj) {
    if from.is(N::Image) {
        *to.ext::<ImgCell>().0.borrow_mut() = image(from);
    }
}

fn stops(o: &Obj) -> (Vec<f32>, Vec<Color>) {
    let f = match o.stored(N::offsets) {
        Some(PackedFloat32Array(a)) => a.borrow().clone(),
        Some(v) => iter(&v).map(|x| x.f32()).collect(),
        None => vec![0.0, 1.0],
    };
    let c = match o.stored(N::colors) {
        Some(PackedColorArray(a)) => a.borrow().clone(),
        Some(v) => iter(&v).map(|x| x.color()).collect(),
        None => vec![Color::default(), Color::WHITE],
    };
    (f, c)
}
pub fn gradient(o: &Obj, t: f32) -> Color {
    let (f, c) = stops(o);
    let n = f.len().min(c.len());
    if n == 0 {
        return Color::default();
    }
    let i = f[..n].partition_point(|x| *x <= t);
    if i == 0 {
        return c[0];
    }
    if i >= n {
        return c[n - 1];
    }
    match o.pi(N::interpolation_mode) {
        1 => c[i - 1],
        _ => c[i - 1].lerp(c[i], (t - f[i - 1]) / (f[i] - f[i - 1]).max(1e-6)),
    }
}
/// Curve resource evaluated with the engine's cubic Bezier segments. Points are (position, tangent in, tangent out, mode, mode).
pub fn curve(o: &Obj, x: f32) -> f32 {
    let d: Vec<Variant> = iter(&o.p(N::_data)).collect();
    let p: Vec<(Vector2, f32, f32)> = d.chunks_exact(5).map(|c| (c[0].vec2(), c[1].f32(), c[2].f32())).collect();
    let Some(l) = p.last() else { return 0.0 };
    let i = p.partition_point(|q| q.0.x <= x);
    if i == 0 {
        return p[0].0.y;
    }
    if i >= p.len() {
        return l.0.y;
    }
    let (a, b) = (p[i - 1], p[i]);
    let w = b.0.x - a.0.x;
    if w <= 0.0 {
        return b.0.y;
    }
    let t = (x - a.0.x) / w;
    let s = w / 3.0;
    let (y0, y1, y2, y3) = (a.0.y, a.0.y + s * a.2, b.0.y - s * b.1, b.0.y);
    let u = 1.0 - t;
    u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y3
}

pub fn size(t: &Obj) -> Vector2 {
    match t.class.name {
        N::CompressedTexture2D => t.ext::<Tex>().size().unwrap_or_default(),
        N::AtlasTexture => {
            let r = t.p(N::region).rect().size;
            let m = t.p(N::margin).rect().size;
            let s = t.po(N::atlas).map_or(Vector2::ZERO, |a| size(&a));
            Vector2::new(if r.x == 0.0 { s.x } else { r.x }, if r.y == 0.0 { s.y } else { r.y }) + m
        }
        N::ImageTexture => t
            .po(N::image)
            .and_then(|i| {
                let c = i.ext::<ImgCell>();
                let c = c.0.borrow();
                c.as_ref().map(|i| Vector2::new(i.w as f32, i.h as f32))
            })
            .unwrap_or_default(),
        N::GradientTexture2D => Vector2::new(t.pf(N::width), t.pf(N::height)),
        N::ViewportTexture => t.po(N::viewport).map_or(Vector2::ZERO, |v| crate::camera::viewport_size(&v)),
        N::VideoTexture => crate::video::texture_size(t),
        _ => Vector2::ZERO,
    }
}
/// Pixels of a texture on the CPU, uncompressed.
pub fn pixels(t: &Obj) -> Option<Img> {
    match t.class.name {
        N::CompressedTexture2D => t.ext::<Tex>().image().map(|i| i.decompressed()),
        N::ImageTexture => image(&t.po(N::image)?).map(|i| i.decompressed()),
        N::AtlasTexture => {
            let s = pixels(&t.po(N::atlas)?)?;
            let r = t.p(N::region).rect();
            let z = size(t);
            Some(crop(&s, r.position.x as i64, r.position.y as i64, z.x as usize, z.y as usize))
        }
        N::GradientTexture2D => Some(gradient_image(t)),
        N::ViewportTexture => crate::render::read_viewport(&t.po(N::viewport)?),
        _ => None,
    }
}
fn crop(s: &Img, x: i64, y: i64, w: usize, h: usize) -> Img {
    let mut o = Img::new(w, h, [0; 4]);
    for j in 0..h {
        for i in 0..w {
            o.set_pixel(i as i64, j as i64, s.pixel(x + i as i64, y + j as i64));
        }
    }
    o
}
pub fn gradient_image(t: &Obj) -> Img {
    let (w, h) = (t.pi(N::width) as usize, t.pi(N::height) as usize);
    let mut o = Img::new(w, h, [0; 4]);
    let Some(g) = t.po(N::gradient) else { return o };
    let (a, b) = (t.p(N::fill_from).vec2(), t.p(N::fill_to).vec2());
    for y in 0..h {
        for x in 0..w {
            let p = Vector2::new(x as f32 / (w.max(2) - 1) as f32, y as f32 / (h.max(2) - 1) as f32);
            let f = match t.pi(N::fill) {
                0 => {
                    let d = b - a;
                    (p - a).dot(d) / d.length_squared().max(1e-9)
                }
                1 => (p - a).length() / (b - a).length().max(1e-9),
                _ => {
                    let d = (p - a).abs();
                    d.x.max(d.y) / (b - a).abs().x.max((b - a).abs().y).max(1e-9)
                }
            };
            let f = match t.pi(N::repeat) {
                0 => f.clamp(0.0, 1.0),
                1 => f.rem_euclid(1.0),
                _ => {
                    let q = f.rem_euclid(2.0);
                    if q > 1.0 {
                        2.0 - q
                    } else {
                        q
                    }
                }
            };
            o.set_pixel(x as i64, y as i64, gradient(&g, f));
        }
    }
    o
}
fn tex_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = size(o);
    Some(match m {
        N::get_size => s.into(),
        N::get_width => Int(s.x as i64),
        N::get_height => Int(s.y as i64),
        N::get_image => {
            let i = new_object(N::Image);
            *i.ext::<ImgCell>().0.borrow_mut() = Some(pixels(o)?);
            i.into()
        }
        N::has_alpha => Bool(true),
        N::set_image | N::update if o.class.name == N::ImageTexture => {
            let c = new_object(N::Image);
            *c.ext::<ImgCell>().0.borrow_mut() = image(a[0].obj()?);
            o.put(N::image, c.into());
            Nil
        }
        _ => return None,
    })
}
/// Pixel data of an `Image` object, reading the serialized form on first use.
pub fn image(o: &Obj) -> Option<Img> {
    img_changed(o, N::data);
    let c = o.ext::<ImgCell>();
    let r = c.0.borrow().clone();
    r
}
fn img_changed(o: &Obj, n: Name) {
    if n != N::data {
        return;
    }
    let c = o.ext::<ImgCell>();
    if c.0.borrow().is_some() {
        return;
    }
    let Some(Dictionary(d)) = o.stored(N::data) else { return };
    let d = d.borrow();
    let g = |k: &str| d.get(&Variant::from(k)).cloned().unwrap_or_default();
    let f = match &*g("format").str() {
        "RGB8" => 4,
        "RGBA8" => 5,
        "DXT1" => 17,
        "DXT5" => 19,
        "RGTC_RG" => 21,
        _ => return,
    };
    let PackedByteArray(b) = g("data") else { return };
    let r = crate::image::raw(
        g("width").int() as usize,
        g("height").int() as usize,
        f,
        if g("mipmaps").truthy() { 16 } else { 0 },
        &b.borrow(),
    );
    match r {
        Ok(i) => *c.0.borrow_mut() = Some(i),
        Err(e) => crate::err(&e),
    }
}
fn img_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    image(o);
    let c = o.ext::<ImgCell>();
    let mut c = c.0.borrow_mut();
    let xy = || {
        if let Variant::Vector2i(_) | Variant::Vector2(_) = a[0] {
            let v = a[0].vec2i();
            (v.x as i64, v.y as i64, 1)
        } else {
            (a[0].int(), a[1].int(), 2)
        }
    };
    let new = |i: Img| {
        let n = new_object(N::Image);
        *n.ext::<ImgCell>().0.borrow_mut() = Some(i);
        Variant::from(n)
    };
    let i = c.as_mut()?;
    Some(match m {
        N::get_width => Int(i.w as i64),
        N::get_height => Int(i.h as i64),
        N::get_size => Vector2i::new(i.w as i32, i.h as i32).into(),
        N::is_empty => Bool(i.w == 0),
        N::is_compressed => Bool(i.fmt != Fmt::Rgba8),
        N::decompress => {
            *i = i.decompressed();
            Int(0)
        }
        N::get_pixel | N::get_pixelv => {
            let (x, y, _) = xy();
            i.pixel(x, y).into()
        }
        N::set_pixel | N::set_pixelv => {
            let (x, y, k) = xy();
            i.set_pixel(x, y, a[k].color());
            o.touch();
            Nil
        }
        N::fill => {
            let p = a[0].color().arr().map(|f| (f.clamp(0.0, 1.0) * 255.0).round() as u8);
            i.levels = vec![p.repeat(i.w * i.h)];
            o.touch();
            Nil
        }
        N::get_region => {
            let r = a[0].rect();
            new(crop(&i.decompressed(), r.position.x as i64, r.position.y as i64, r.size.x as usize, r.size.y as usize))
        }
        N::duplicate => new(i.clone()),
        N::convert | N::generate_mipmaps | N::clear_mipmaps | N::lock | N::unlock => Int(0),
        N::get_format => Int(5),
        N::has_mipmaps => Bool(i.levels.len() > 1),
        N::get_used_rect => {
            let (mut lo, mut hi) = ((i.w, i.h), (0, 0));
            for y in 0..i.h {
                for x in 0..i.w {
                    if i.levels[0][(y * i.w + x) * 4 + 3] > 0 {
                        lo = (lo.0.min(x), lo.1.min(y));
                        hi = (hi.0.max(x + 1), hi.1.max(y + 1));
                    }
                }
            }
            if hi.0 == 0 {
                Rect2i::default().into()
            } else {
                Rect2i {
                    position: Vector2i::new(lo.0 as i32, lo.1 as i32),
                    size: Vector2i::new((hi.0 - lo.0) as i32, (hi.1 - lo.1) as i32),
                }
                .into()
            }
        }
        N::resize => {
            let (w, h) = (a[0].int().max(1) as usize, a[1].int().max(1) as usize);
            let s = i.decompressed();
            let mut n = Img::new(w, h, [0; 4]);
            for y in 0..h {
                for x in 0..w {
                    n.set_pixel(x as i64, y as i64, s.pixel((x * s.w / w) as i64, (y * s.h / h) as i64));
                }
            }
            *i = n;
            o.touch();
            Nil
        }
        N::blit_rect | N::blend_rect => {
            let s = image(a[0].obj()?)?.decompressed();
            let (r, d) = (a[1].rect(), a[2].vec2i());
            for y in 0..r.size.y as i64 {
                for x in 0..r.size.x as i64 {
                    let p = s.pixel(r.position.x as i64 + x, r.position.y as i64 + y);
                    if m == N::blit_rect || p.a > 0.0 {
                        i.set_pixel(d.x as i64 + x, d.y as i64 + y, p);
                    }
                }
            }
            o.touch();
            Nil
        }
        _ => return None,
    })
}
pub fn statics(c: Name, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match (c, m) {
        (N::Image, N::create | N::create_empty) => {
            let o = new_object(N::Image);
            *o.ext::<ImgCell>().0.borrow_mut() = Some(Img::new(a[0].int() as usize, a[1].int() as usize, [0; 4]));
            o.into()
        }
        (N::ImageTexture, N::create_from_image) => {
            let o = new_object(N::ImageTexture);
            tex_call(&o, N::set_image, a);
            o.into()
        }
        (N::PhysicsRayQueryParameters3D, N::create) => {
            let o = new_object(c);
            o.put(N::from, a[0].clone());
            o.put(N::to, a[1].clone());
            if let Some(m) = a.get(2) {
                o.put(N::collision_mask, m.clone());
            }
            if let Some(e) = a.get(3) {
                o.put(N::exclude, e.clone());
            }
            o.into()
        }
        _ => return None,
    })
}

/// Texture to sample and the region of it to show, looking through atlases.
pub fn source(t: &Obj) -> (Obj, Rect2) {
    if t.class.name == N::AtlasTexture {
        if let Some(a) = t.po(N::atlas) {
            let (b, o) = source(&a);
            let r = t.p(N::region).rect();
            return (b, Rect2::from(o.position + r.position, size(t) - t.p(N::margin).rect().size));
        }
    }
    (t.clone(), Rect2::from(Vector2::ZERO, size(t)))
}
pub fn sprite_tex(o: &Obj) -> Option<Obj> {
    if o.is(N::AnimatedSprite3D) || o.is(N::AnimatedSprite2D) {
        crate::anim::sprite_texture(o)
    } else {
        o.po(N::texture)
    }
}
/// Source texture, source region and destination rectangle of a sprite, in pixels.
pub fn sprite_quad(o: &Obj) -> Option<(Obj, Rect2, Rect2)> {
    let t = sprite_tex(o)?;
    let full = size(&t);
    let anim = o.is(N::AnimatedSprite3D) || o.is(N::AnimatedSprite2D);
    let mut r = Rect2::from(Vector2::ZERO, full);
    if !anim {
        if o.pb(N::region_enabled) {
            r = o.p(N::region_rect).rect();
        }
        let (h, v) = (o.pi(N::hframes).max(1), o.pi(N::vframes).max(1));
        let f = o.pi(N::frame);
        let z = Vector2::new(r.size.x / h as f32, r.size.y / v as f32);
        r = Rect2::from(r.position + Vector2::new((f % h) as f32 * z.x, (f / h) as f32 * z.y), z);
    }
    let mut at = o.p(N::offset).vec2();
    if o.pb(N::centered) {
        at -= r.size * 0.5;
    }
    let (b, base) = source(&t);
    Some((b, Rect2::from(base.position + r.position, r.size), Rect2::from(at, r.size)))
}
pub fn sprite_rect(o: &Obj) -> Rect2 {
    sprite_quad(o).map_or(Rect2::default(), |q| q.2)
}
pub fn same(a: &Option<Obj>, b: &Option<Obj>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

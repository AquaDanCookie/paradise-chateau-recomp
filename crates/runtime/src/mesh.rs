//! Mesh data: packed surfaces, primitives, constructive solids, and the script-side mesh builders.
use crate::err;
use crate::names::{name, Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::ops::{dict, iter};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::RefCell;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

#[derive(Clone, Default)]
pub struct Surf {
    pub pos: Vec<Vector3>,
    pub nrm: Vec<Vector3>,
    pub tan: Vec<Vector4>,
    pub uv: Vec<Vector2>,
    pub uv2: Vec<Vector2>,
    pub col: Vec<Color>,
    pub idx: Vec<u32>,
    pub mat: Option<Obj>,
    pub lines: bool,
    /// Simplified index lists with the size of the detail each one drops, finest first.
    pub lods: Vec<(f32, Vec<u32>)>,
}
impl Surf {
    pub fn aabb(&self) -> Aabb {
        Aabb::from_points(&self.pos)
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.idx.extend([a, b, c, b, d, c]);
    }
}
#[derive(Default)]
struct Cache(RefCell<Option<(u32, Rc<Vec<Surf>>)>>);

pub fn handler(c: Name) -> Option<&'static Handler> {
    static M: Handler = Handler { call: Some(mesh_call), ..H };
    static A: Handler = Handler { call: Some(array_call), ..H };
    static S: Handler = Handler { call: Some(tool_call), ..H };
    static MM: Handler = Handler {
        call: Some(multi_call),
        changed: Some(|o, n| {
            if n == N::instance_count {
                let k = o.pi(n) as usize;
                let m = o.ext::<Multi>();
                m.xf.borrow_mut().resize(k, Transform3D::IDENTITY);
                m.col.borrow_mut().resize(k, Color::WHITE);
                m.data.borrow_mut().resize(k, Color::new(0.0, 0.0, 0.0, 0.0));
            }
        }),
        ..H
    };
    static I: Handler = Handler { call: Some(instance_call), ..H };
    static C: Handler = Handler {
        call: Some(|o, m, _| {
            Some(match m {
                N::is_root_shape => Bool(csg_root(o)),
                N::get_aabb => bounds(o).into(),
                _ => return None,
            })
        }),
        changed: Some(|o, _| csg_dirty(o)),
        ..H
    };
    static P: Handler = Handler {
        call: Some(crate::physics2::particle_call),
        changed: Some(crate::physics2::particle_changed),
        process: Some(crate::physics2::particle_step),
        ..H
    };
    Some(match c {
        N::Mesh => &M,
        N::ArrayMesh => &A,
        N::SurfaceTool => &S,
        N::MultiMesh => &MM,
        N::VisualInstance3D => &I,
        N::CSGShape3D => &C,
        N::CPUParticles3D | N::CPUParticles2D => &P,
        _ => return None,
    })
}

/// Surfaces of any mesh resource, decoded once per version.
pub fn surfaces(m: &Obj) -> Rc<Vec<Surf>> {
    let c = m.ext::<Cache>();
    if let Some((v, s)) = &*c.0.borrow() {
        if *v == m.version.get() {
            return s.clone();
        }
    }
    let mat = || m.po(N::material);
    let one = |mut s: Surf| {
        s.mat = mat();
        if m.pb(N::flip_faces) {
            s.idx.chunks_exact_mut(3).for_each(|t| t.swap(0, 1));
            s.nrm.iter_mut().for_each(|n| *n = -*n);
        }
        vec![s]
    };
    let f = |n| m.pf(n);
    let s = match m.class.name {
        N::ArrayMesh => iter(&m.p(N::_surfaces)).map(|d| unpack(&d)).collect(),
        N::BoxMesh => one(cube(m.p(N::size).vec3())),
        N::QuadMesh | N::PlaneMesh => {
            let s = m.p(N::size).vec2();
            one(plane(
                s,
                m.p(N::center_offset).vec3(),
                if m.class.name == N::QuadMesh { 2 } else { m.pi(N::orientation) },
            ))
        }
        N::SphereMesh => one(sphere(
            f(N::radius),
            f(N::height),
            m.pi(N::radial_segments) as u32,
            m.pi(N::rings) as u32,
            m.pb(N::is_hemisphere),
        )),
        N::CylinderMesh => one(cylinder(
            f(N::top_radius),
            f(N::bottom_radius),
            f(N::height),
            m.pi(N::radial_segments) as u32,
            m.pi(N::rings) as u32,
        )),
        N::TorusMesh => {
            one(torus(f(N::inner_radius), f(N::outer_radius), m.pi(N::rings) as u32, m.pi(N::ring_segments) as u32))
        }
        n => {
            err(&format!("mesh type {n} is not supported"));
            vec![]
        }
    };
    let s = Rc::new(s);
    *c.0.borrow_mut() = Some((m.version.get(), s.clone()));
    s
}

fn oct(x: f32, y: f32) -> Vector3 {
    let (x, y) = (x * 2.0 - 1.0, y * 2.0 - 1.0);
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).clamp(0.0, 1.0);
    Vector3::new(x + if x >= 0.0 { -t } else { t }, y + if y >= 0.0 { -t } else { t }, z).normalized()
}
fn unpack(d: &Variant) -> Surf {
    let Dictionary(d) = d else { return Surf::default() };
    let d = d.borrow();
    let g = |k: &str| d.get(&Variant::from(k)).cloned().unwrap_or_default();
    let bytes = |k: &str| match g(k) {
        PackedByteArray(b) => b.borrow().clone(),
        _ => vec![],
    };
    let (fmt, n) = (g("format").int() as u64, g("vertex_count").int() as usize);
    let (vb, ab, ib) = (bytes("vertex_data"), bytes("attribute_data"), bytes("index_data"));
    let has = |b: u32| fmt >> b & 1 != 0;
    let packed = has(29);
    let bb = g("aabb").aabb();
    let uvs = g("uv_scale").vec4();
    let u16_ = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as f32 / 65535.0;
    let f = |b: &[u8], o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let mut s = Surf { mat: g("material").obj().cloned(), lines: g("primitive").int() == 1, ..Default::default() };
    let vs = if packed || has(25) { 8 } else { 12 };
    let ns = if packed { 4 } else { has(1) as usize * 4 + has(2) as usize * 4 };
    let nb = vs * n;
    for i in 0..n {
        let o = i * vs;
        if packed {
            s.pos.push(Vector3::new(u16_(&vb, o), u16_(&vb, o + 2), u16_(&vb, o + 4)) * bb.size + bb.position);
            if has(1) {
                let a = nb + i * ns;
                let axis = oct(u16_(&vb, a), u16_(&vb, a + 2));
                let w = u16_(&vb, o + 6);
                let b = Basis::from_axis_angle(axis, (w * 2.0 - 1.0).abs() * std::f32::consts::PI);
                s.nrm.push(b.rows[2]);
                let t = b.rows[0];
                s.tan.push(Vector4::new(t.x, t.y, t.z, if w > 0.5 { 1.0 } else { -1.0 }));
            }
        } else {
            s.pos.push(Vector3::new(f(&vb, o), f(&vb, o + 4), if vs == 12 { f(&vb, o + 8) } else { 0.0 }));
            if has(1) {
                let a = nb + i * ns;
                s.nrm.push(oct(u16_(&vb, a), u16_(&vb, a + 2)));
            }
            if has(2) {
                let a = nb + i * ns + 4;
                let y = u16_(&vb, a + 2) * 2.0 - 1.0;
                let t = oct(u16_(&vb, a), y.abs());
                s.tan.push(Vector4::new(t.x, t.y, t.z, if y >= 0.0 { 1.0 } else { -1.0 }));
            }
        }
    }
    let us = if packed { 4 } else { 8 };
    let custom: usize = (0..4)
        .filter(|c| has(6 + c))
        .map(|c| match (fmt >> (13 + 3 * c)) & 7 {
            3 => 8,
            t @ 4..=7 => (t as usize - 3) * 4,
            _ => 4,
        })
        .sum();
    let st = has(3) as usize * 4 + has(4) as usize * us + has(5) as usize * us + custom;
    let uv = |o: usize, sx: f32, sy: f32| {
        if packed {
            let v = Vector2::new(u16_(&ab, o), u16_(&ab, o + 2));
            if uvs.is_zero_approx() {
                v
            } else {
                (v - Vector2::splat(0.5)) * Vector2::new(sx, sy)
            }
        } else {
            Vector2::new(f(&ab, o), f(&ab, o + 4))
        }
    };
    for i in 0..n {
        let mut o = i * st;
        if has(3) {
            let c = &ab[o..o + 4];
            s.col.push(Color::new(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, c[3] as f32 / 255.0));
            o += 4;
        }
        if has(4) {
            s.uv.push(uv(o, uvs.x, uvs.y));
            o += us;
        }
        if has(5) {
            s.uv2.push(uv(o, uvs.z, uvs.w));
        }
    }
    let ni = g("index_count").int() as usize;
    let indices = |b: &[u8]| -> Vec<u32> {
        if n <= 1 << 16 {
            b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect()
        } else {
            b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
        }
    };
    s.idx = if ni == 0 { (0..n as u32).collect() } else { indices(&ib) };
    s.idx.truncate(if ni == 0 { n } else { ni });
    let lods: Vec<Variant> = Some(g("lods")).filter(|l| !l.is_nil()).iter().flat_map(iter).collect();
    for l in lods.chunks_exact(2) {
        if let PackedByteArray(b) = &l[1] {
            s.lods.push((l[0].f32(), indices(&b.borrow())));
        }
    }
    s
}

// Primitives (vertex order and UV layout follow the engine's)

fn grid(s: &mut Surf, p: [Vector3; 4], n: Vector3, uv: Rect2) {
    let b = s.pos.len() as u32;
    s.pos.extend(p);
    s.nrm.extend([n; 4]);
    let t = (p[1] - p[0]).normalized();
    s.tan.extend([Vector4::new(t.x, t.y, t.z, 1.0); 4]);
    let (a, e) = (uv.position, uv.end());
    s.uv.extend([a, Vector2::new(e.x, a.y), Vector2::new(a.x, e.y), e]);
    s.quad(b, b + 1, b + 2, b + 3);
}
fn cube(size: Vector3) -> Surf {
    let mut s = Surf::default();
    let h = size * 0.5;
    let v = Vector3::new;
    let t = 1.0 / 3.0;
    let r = |x: f32, y: f32| Rect2::new(x * t, y, t, 0.5);
    grid(
        &mut s,
        [v(-h.x, h.y, h.z), v(h.x, h.y, h.z), v(-h.x, -h.y, h.z), v(h.x, -h.y, h.z)],
        v(0.0, 0.0, 1.0),
        r(0.0, 0.0),
    );
    grid(
        &mut s,
        [v(h.x, h.y, -h.z), v(-h.x, h.y, -h.z), v(h.x, -h.y, -h.z), v(-h.x, -h.y, -h.z)],
        v(0.0, 0.0, -1.0),
        r(2.0, 0.0),
    );
    grid(
        &mut s,
        [v(h.x, h.y, h.z), v(h.x, h.y, -h.z), v(h.x, -h.y, h.z), v(h.x, -h.y, -h.z)],
        v(1.0, 0.0, 0.0),
        r(1.0, 0.0),
    );
    grid(
        &mut s,
        [v(-h.x, h.y, -h.z), v(-h.x, h.y, h.z), v(-h.x, -h.y, -h.z), v(-h.x, -h.y, h.z)],
        v(-1.0, 0.0, 0.0),
        r(0.0, 0.5),
    );
    grid(
        &mut s,
        [v(h.x, h.y, h.z), v(-h.x, h.y, h.z), v(h.x, h.y, -h.z), v(-h.x, h.y, -h.z)],
        v(0.0, 1.0, 0.0),
        r(1.0, 0.5),
    );
    grid(
        &mut s,
        [v(-h.x, -h.y, h.z), v(h.x, -h.y, h.z), v(-h.x, -h.y, -h.z), v(h.x, -h.y, -h.z)],
        v(0.0, -1.0, 0.0),
        r(2.0, 0.5),
    );
    s
}
fn plane(z: Vector2, off: Vector3, o: i64) -> Surf {
    let mut s = Surf::default();
    let h = z * 0.5;
    let v = Vector3::new;
    let (p, n) = match o {
        0 => ([v(off.x, h.y, h.x), v(off.x, h.y, -h.x), v(off.x, -h.y, h.x), v(off.x, -h.y, -h.x)], v(1.0, 0.0, 0.0)),
        1 => ([v(-h.x, 0.0, -h.y), v(h.x, 0.0, -h.y), v(-h.x, 0.0, h.y), v(h.x, 0.0, h.y)], Vector3::UP),
        _ => ([v(-h.x, h.y, 0.0), v(h.x, h.y, 0.0), v(-h.x, -h.y, 0.0), v(h.x, -h.y, 0.0)], v(0.0, 0.0, 1.0)),
    };
    grid(&mut s, p.map(|p| p + off), n, Rect2::new(0.0, 0.0, 1.0, 1.0));
    s
}
fn rows(s: &mut Surf, rows: u32, per: u32, base: u32) {
    for j in 1..rows {
        for i in 1..per {
            let (p, t) = (base + (j - 1) * per, base + j * per);
            s.quad(p + i - 1, p + i, t + i - 1, t + i);
        }
    }
}
fn sphere(r: f32, h: f32, seg: u32, rings: u32, hemi: bool) -> Surf {
    let mut s = Surf::default();
    let (pi, tau) = (std::f32::consts::PI, std::f32::consts::TAU);
    let sc = h * if hemi { 1.0 } else { 0.5 };
    for j in 0..=rings + 1 {
        let v = j as f32 / (rings + 1) as f32;
        let (w, y) = (r * (pi * v).sin(), sc * (pi * v).cos());
        for i in 0..=seg {
            let u = i as f32 / seg as f32;
            let (x, z) = ((u * tau).sin(), (u * tau).cos());
            let p = if hemi && y < 0.0 { Vector3::new(x * r, 0.0, z * r) } else { Vector3::new(x * w, y, z * w) };
            s.pos.push(p);
            s.nrm.push(if hemi && y < 0.0 {
                Vector3::new(0.0, -1.0, 0.0)
            } else {
                Vector3::new(x * w * sc, r * y, z * w * sc).normalized()
            });
            s.tan.push(Vector4::new(z, 0.0, -x, 1.0));
            s.uv.push(Vector2::new(u, v));
        }
    }
    rows(&mut s, rings + 2, seg + 1, 0);
    s
}
fn cylinder(top: f32, bot: f32, h: f32, seg: u32, rings: u32) -> Surf {
    let mut s = Surf::default();
    let tau = std::f32::consts::TAU;
    let sy = (bot - top) / h;
    for j in 0..=rings + 1 {
        let v = j as f32 / (rings + 1) as f32;
        let r = top + (bot - top) * v;
        for i in 0..=seg {
            let u = i as f32 / seg as f32;
            let (x, z) = ((u * tau).sin(), (u * tau).cos());
            s.pos.push(Vector3::new(x * r, h * 0.5 - h * v, z * r));
            s.nrm.push(Vector3::new(x, sy, z).normalized());
            s.tan.push(Vector4::new(z, 0.0, -x, 1.0));
            s.uv.push(Vector2::new(u, v * 0.5));
        }
    }
    rows(&mut s, rings + 2, seg + 1, 0);
    for (r, y, up, cx) in [(top, h * 0.5, true, 0.25), (bot, -h * 0.5, false, 0.75)] {
        if r <= 0.0 {
            continue;
        }
        let b = s.pos.len() as u32;
        let n = Vector3::new(0.0, if up { 1.0 } else { -1.0 }, 0.0);
        s.pos.push(Vector3::new(0.0, y, 0.0));
        s.uv.push(Vector2::new(cx, 0.75));
        for i in 0..=seg {
            let a = i as f32 / seg as f32 * tau;
            s.pos.push(Vector3::new(a.sin() * r, y, a.cos() * r));
            s.uv.push(Vector2::new(cx + a.sin() * 0.25, 0.75 + a.cos() * if up { 0.25 } else { -0.25 }));
            if i > 0 {
                s.idx.extend(if up { [b, b + i + 1, b + i] } else { [b, b + i, b + i + 1] });
            }
        }
        s.nrm.resize(s.pos.len(), n);
        s.tan.resize(s.pos.len(), Vector4::new(1.0, 0.0, 0.0, 1.0));
    }
    s
}
fn torus(inner: f32, outer: f32, rings: u32, seg: u32) -> Surf {
    let mut s = Surf::default();
    let tau = std::f32::consts::TAU;
    let (lo, hi) = (inner.min(outer), inner.max(outer));
    let r = (hi - lo) * 0.5;
    for i in 0..=rings {
        let u = i as f32 / rings as f32;
        let (nx, nz) = (-(u * tau).sin(), -(u * tau).cos());
        for j in 0..=seg {
            let v = j as f32 / seg as f32;
            let (a, b) = (-(v * tau).cos() * r, (v * tau).sin() * r);
            let n = Vector3::new(nx * a, b, nz * a);
            s.pos.push(n + Vector3::new(nx, 0.0, nz) * (lo + r));
            s.nrm.push(n.normalized());
            s.tan.push(Vector4::new((u * tau).cos(), 0.0, -(u * tau).sin(), 1.0));
            s.uv.push(Vector2::new(u, v));
        }
    }
    let per = seg + 1;
    for i in 0..rings {
        for j in 0..seg {
            let (a, b) = (i * per + j, (i + 1) * per + j);
            s.idx.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    s
}

// Constructive solids

#[derive(Clone)]
struct Vtx {
    p: Vector3,
    n: Vector3,
    uv: Vector2,
}
#[derive(Clone)]
struct Face {
    v: Vec<Vtx>,
    n: Vector3,
    d: f32,
    mat: Option<Obj>,
}
impl Face {
    fn new(v: Vec<Vtx>, mat: Option<Obj>) -> Option<Self> {
        let n = (v[0].p - v[2].p).cross(v[0].p - v[1].p);
        if n.length_squared() < 1e-14 {
            return None;
        }
        let n = n.normalized();
        Some(Face { d: n.dot(v[0].p), n, v, mat })
    }
    fn flip(&mut self) {
        self.v.reverse();
        for v in &mut self.v {
            v.n = -v.n;
        }
        self.n = -self.n;
        self.d = -self.d;
    }
}
#[derive(Default)]
struct Bsp {
    plane: Option<(Vector3, f32)>,
    front: Option<Box<Bsp>>,
    back: Option<Box<Bsp>>,
    on: Vec<Face>,
}
fn split(n: Vector3, d: f32, f: Face, cf: &mut Vec<Face>, cb: &mut Vec<Face>, fr: &mut Vec<Face>, bk: &mut Vec<Face>) {
    let side: Vec<i32> =
        f.v.iter()
            .map(|v| {
                let t = n.dot(v.p) - d;
                if t < -1e-5 {
                    2
                } else if t > 1e-5 {
                    1
                } else {
                    0
                }
            })
            .collect();
    match side.iter().fold(0, |a, b| a | b) {
        0 => {
            if n.dot(f.n) > 0.0 {
                cf.push(f)
            } else {
                cb.push(f)
            }
        }
        1 => fr.push(f),
        2 => bk.push(f),
        _ => {
            let (mut a, mut b) = (vec![], vec![]);
            for i in 0..f.v.len() {
                let j = (i + 1) % f.v.len();
                let (x, y) = (&f.v[i], &f.v[j]);
                if side[i] != 2 {
                    a.push(x.clone());
                }
                if side[i] != 1 {
                    b.push(x.clone());
                }
                if side[i] | side[j] == 3 {
                    let t = (d - n.dot(x.p)) / n.dot(y.p - x.p);
                    let v = Vtx { p: x.p.lerp(y.p, t), n: x.n.lerp(y.n, t).normalized(), uv: x.uv.lerp(y.uv, t) };
                    a.push(v.clone());
                    b.push(v);
                }
            }
            if a.len() >= 3 {
                fr.push(Face { v: a, ..f.clone() });
            }
            if b.len() >= 3 {
                bk.push(Face { v: b, ..f });
            }
        }
    }
}
impl Bsp {
    fn new(f: Vec<Face>) -> Self {
        let mut b = Bsp::default();
        b.add(f);
        b
    }
    fn add(&mut self, f: Vec<Face>) {
        if f.is_empty() {
            return;
        }
        let (n, d) = *self.plane.get_or_insert((f[0].n, f[0].d));
        let (mut a, mut b, mut c, mut e) = (vec![], vec![], vec![], vec![]);
        for x in f {
            split(n, d, x, &mut a, &mut b, &mut c, &mut e);
        }
        self.on.append(&mut a);
        self.on.append(&mut b);
        if !c.is_empty() {
            self.front.get_or_insert_default().add(c);
        }
        if !e.is_empty() {
            self.back.get_or_insert_default().add(e);
        }
    }
    fn invert(&mut self) {
        self.on.iter_mut().for_each(Face::flip);
        if let Some(p) = &mut self.plane {
            *p = (-p.0, -p.1);
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(f) = &mut self.back {
            f.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }
    fn clip(&self, f: Vec<Face>) -> Vec<Face> {
        let Some((n, d)) = self.plane else { return f };
        let (mut a, mut b) = (vec![], vec![]);
        for x in f {
            let (mut c, mut e) = (vec![], vec![]);
            split(n, d, x, &mut c, &mut e, &mut a, &mut b);
            a.append(&mut c);
            b.append(&mut e);
        }
        if let Some(f) = &self.front {
            a = f.clip(a);
        }
        b = match &self.back {
            Some(k) => k.clip(b),
            None => vec![],
        };
        a.append(&mut b);
        a
    }
    fn clip_to(&mut self, o: &Bsp) {
        self.on = o.clip(std::mem::take(&mut self.on));
        if let Some(f) = &mut self.front {
            f.clip_to(o);
        }
        if let Some(f) = &mut self.back {
            f.clip_to(o);
        }
    }
    fn all(self) -> Vec<Face> {
        let mut v = self.on;
        if let Some(f) = self.front {
            v.extend(f.all());
        }
        if let Some(f) = self.back {
            v.extend(f.all());
        }
        v
    }
}
fn combine(a: Vec<Face>, b: Vec<Face>, op: i64) -> Vec<Face> {
    if a.is_empty() {
        return if op == 0 { b } else { vec![] };
    }
    if b.is_empty() {
        return if op == 1 { vec![] } else { a };
    }
    let (mut a, mut b) = (Bsp::new(a), Bsp::new(b));
    match op {
        0 => {
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            let mut v = a.all();
            v.extend(b.all());
            v
        }
        1 => {
            a.invert();
            b.clip_to(&a);
            b.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            let mut v = a.all();
            v.extend(b.all());
            v.iter_mut().for_each(Face::flip);
            v
        }
        _ => {
            a.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            let mut v = a.all();
            v.extend(b.all());
            v.iter_mut().for_each(Face::flip);
            v
        }
    }
}
fn csg_faces(o: &Obj) -> Vec<Face> {
    let f = |n| o.pf(n);
    let s = match o.class.name {
        N::CSGBox3D => {
            let z = o.p(N::size).vec3();
            let mut s = cube(z);
            for q in s.uv.chunks_exact_mut(4) {
                q.copy_from_slice(&[Vector2::ZERO, Vector2::new(1.0, 0.0), Vector2::new(0.0, 1.0), Vector2::ONE]);
            }
            s
        }
        N::CSGSphere3D => sphere(
            f(N::radius),
            f(N::radius) * 2.0,
            o.pi(N::radial_segments) as u32,
            (o.pi(N::rings) - 1).max(1) as u32,
            false,
        ),
        N::CSGCylinder3D => {
            let r = f(N::radius);
            cylinder(if o.pb(N::cone) { 0.0 } else { r }, r, f(N::height), o.pi(N::sides) as u32, 0)
        }
        _ => Surf::default(),
    };
    let smooth = o.class.name != N::CSGBox3D && o.pb(N::smooth_faces);
    let mat = o.po(N::material);
    let mut out: Vec<Face> = s
        .idx
        .chunks_exact(3)
        .filter_map(|t| {
            let v: Vec<Vtx> = t
                .iter()
                .map(|i| {
                    let i = *i as usize;
                    Vtx { p: s.pos[i], n: s.nrm[i], uv: s.uv[i] }
                })
                .collect();
            let mut f = Face::new(v, mat.clone())?;
            if !smooth {
                let n = f.n;
                f.v.iter_mut().for_each(|v| v.n = n);
            }
            Some(f)
        })
        .collect();
    for c in o.n().kids() {
        if !c.is(N::CSGShape3D) || !c.pb(N::visible) {
            continue;
        }
        let t = c.n().xf.get();
        let flip = t.basis.determinant() < 0.0;
        let nb = t.basis.inverse().transposed();
        let k: Vec<Face> = csg_faces(&c)
            .into_iter()
            .filter_map(|f| {
                let mut v: Vec<Vtx> =
                    f.v.into_iter().map(|v| Vtx { p: t.xform(v.p), n: nb.xform(v.n).normalized(), uv: v.uv }).collect();
                if flip {
                    v.reverse();
                }
                Face::new(v, f.mat)
            })
            .collect();
        out = combine(out, k, c.pi(N::operation));
    }
    out
}
pub fn csg_root(o: &Obj) -> bool {
    !o.n().parent().is_some_and(|p| p.is(N::CSGShape3D))
}
fn csg_dirty(o: &Obj) {
    let mut c = o.clone();
    while !csg_root(&c) {
        c = c.n().parent().unwrap();
    }
    c.touch();
}
/// Final mesh of a root shape, grouped by material.
pub fn csg(o: &Obj) -> Rc<Vec<Surf>> {
    let c = o.ext::<Cache>();
    if let Some((v, s)) = &*c.0.borrow() {
        if *v == o.version.get() {
            return s.clone();
        }
    }
    let mut out: Vec<Surf> = vec![];
    for f in csg_faces(o) {
        let same = |a: &Option<Obj>, b: &Option<Obj>| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let i = out.iter().position(|s| same(&s.mat, &f.mat)).unwrap_or_else(|| {
            out.push(Surf { mat: f.mat.clone(), ..Default::default() });
            out.len() - 1
        });
        let s = &mut out[i];
        let b = s.pos.len() as u32;
        for v in &f.v {
            s.pos.push(v.p);
            s.nrm.push(v.n);
            s.uv.push(v.uv);
            s.tan.push(Vector4::new(1.0, 0.0, 0.0, 1.0));
        }
        for k in 2..f.v.len() as u32 {
            s.idx.extend([b, b + k - 1, b + k]);
        }
    }
    let s = Rc::new(out);
    *c.0.borrow_mut() = Some((o.version.get(), s.clone()));
    s
}

// Script API

pub fn aabb(m: &Obj) -> Aabb {
    surfaces(m).iter().filter(|s| !s.pos.is_empty()).map(|s| s.aabb()).reduce(|a, b| a.merge(b)).unwrap_or_default()
}
fn mesh_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = || surfaces(o);
    let i = || a.first().map_or(0, |v| v.int()) as usize;
    Some(match m {
        N::get_surface_count => Int(s().len() as i64),
        N::get_aabb => aabb(o).into(),
        N::surface_get_material => s().get(i()).and_then(|x| x.mat.clone()).into(),
        N::surface_get_arrays | N::get_mesh_arrays => arrays(s().get(i())?),
        N::get_faces => s()
            .iter()
            .flat_map(|x| x.idx.iter().map(|i| x.pos[*i as usize]).collect::<Vec<_>>())
            .collect::<Vec<_>>()
            .into(),
        N::surface_set_material => {
            let Array(v) = o.p(N::_surfaces) else { return Some(Nil) };
            if let Some(Dictionary(d)) = v.borrow().get(i()) {
                d.borrow_mut().insert("material".into(), a[1].clone());
            }
            o.touch();
            Nil
        }
        _ => return None,
    })
}
fn arrays(s: &Surf) -> Variant {
    let mut v = vec![Nil; 13];
    v[0] = s.pos.clone().into();
    v[1] = s.nrm.clone().into();
    v[2] = s.tan.iter().flat_map(|t| [t.x, t.y, t.z, t.w]).collect::<Vec<f32>>().into();
    v[4] = s.uv.clone().into();
    v[12] = s.idx.iter().map(|i| *i as i32).collect::<Vec<_>>().into();
    if !s.col.is_empty() {
        v[3] = s.col.clone().into();
    }
    if !s.uv2.is_empty() {
        v[5] = s.uv2.clone().into();
    }
    v.into()
}
/// Stores a surface in the same uncompressed layout the data files use.
fn pack(s: &Surf, prim: i64) -> Variant {
    let mut f: u64 = 1;
    let (mut vb, mut nb, mut ab) = (vec![], vec![], vec![]);
    let enc = |n: Vector3| {
        let l = n.x.abs() + n.y.abs() + n.z.abs();
        let n = if l > 0.0 { n / l } else { n };
        let (x, y) = if n.z >= 0.0 {
            (n.x, n.y)
        } else {
            (
                (1.0 - n.y.abs()) * if n.x >= 0.0 { 1.0 } else { -1.0 },
                (1.0 - n.x.abs()) * if n.y >= 0.0 { 1.0 } else { -1.0 },
            )
        };
        (x * 0.5 + 0.5, y * 0.5 + 0.5)
    };
    let q = |b: &mut Vec<u8>, v: f32| b.extend(((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes());
    for (on, bit) in [
        (!s.nrm.is_empty(), 1),
        (!s.tan.is_empty(), 2),
        (!s.col.is_empty(), 3),
        (!s.uv.is_empty(), 4),
        (!s.uv2.is_empty(), 5),
        (!s.idx.is_empty(), 12),
    ] {
        if on {
            f |= 1 << bit;
        }
    }
    for i in 0..s.pos.len() {
        for c in [s.pos[i].x, s.pos[i].y, s.pos[i].z] {
            vb.extend(c.to_le_bytes());
        }
        if let Some(n) = s.nrm.get(i) {
            let (x, y) = enc(*n);
            q(&mut nb, x);
            q(&mut nb, y);
        }
        if let Some(t) = s.tan.get(i) {
            let (x, y) = enc(Vector3::new(t.x, t.y, t.z));
            q(&mut nb, x);
            let y = y.max(1.0 / 32767.0);
            q(&mut nb, if t.w >= 0.0 { y * 0.5 + 0.5 } else { (1.0 - y) * 0.5 });
        }
        if let Some(c) = s.col.get(i) {
            ab.extend(c.arr().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
        for u in [s.uv.get(i), s.uv2.get(i)].into_iter().flatten() {
            ab.extend(u.x.to_le_bytes());
            ab.extend(u.y.to_le_bytes());
        }
    }
    vb.extend(nb);
    let ib: Vec<u8> = if s.pos.len() <= 1 << 16 {
        s.idx.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect()
    } else {
        s.idx.iter().flat_map(|i| i.to_le_bytes()).collect()
    };
    let kv: Vec<(&str, Variant)> = vec![
        ("format", Int(f as i64)),
        ("primitive", Int(prim)),
        ("vertex_data", vb.into()),
        ("attribute_data", ab.into()),
        ("vertex_count", s.pos.len().into()),
        ("index_data", ib.into()),
        ("index_count", s.idx.len().into()),
        ("aabb", s.aabb().into()),
        ("uv_scale", Variant::Vector4(Vector4::default())),
        ("material", s.mat.clone().into()),
    ];
    dict(kv.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn from_arrays(a: &Variant) -> Surf {
    let g = |i: usize| crate::ops::ix(a, &Int(i as i64));
    let v3 = |v: Variant| match v {
        PackedVector3Array(p) => p.borrow().clone(),
        _ => vec![],
    };
    let v2 = |v: Variant| match v {
        PackedVector2Array(p) => p.borrow().clone(),
        _ => vec![],
    };
    let f: Vec<f32> = match g(2) {
        PackedFloat32Array(p) => p.borrow().clone(),
        PackedFloat64Array(p) => p.borrow().iter().map(|v| *v as f32).collect(),
        _ => vec![],
    };
    Surf {
        pos: v3(g(0)),
        nrm: v3(g(1)),
        tan: f.chunks_exact(4).map(|c| Vector4::new(c[0], c[1], c[2], c[3])).collect(),
        col: match g(3) {
            PackedColorArray(p) => p.borrow().clone(),
            _ => vec![],
        },
        uv: v2(g(4)),
        uv2: v2(g(5)),
        idx: match g(12) {
            PackedInt32Array(p) => p.borrow().iter().map(|i| *i as u32).collect(),
            _ => vec![],
        },
        mat: None,
        lines: false,
        lods: vec![],
    }
}
fn add_surface(o: &Obj, s: &Surf, prim: i64) {
    let v = o.p(N::_surfaces);
    let v = if let Array(v) = v { v } else { shared(vec![]) };
    v.borrow_mut().push(pack(s, prim));
    o.put(N::_surfaces, Array(v));
}
fn array_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    match m {
        N::add_surface_from_arrays => {
            let s = from_arrays(&a[1]);
            add_surface(o, &s, a[0].int());
        }
        N::clear_surfaces => o.put(N::_surfaces, Variant::from(Vec::<Variant>::new())),
        N::surface_set_name | N::regen_normal_maps => {}
        _ => return None,
    }
    Some(Nil)
}

#[derive(Default)]
struct Tool {
    s: RefCell<Surf>,
    n: RefCell<Option<Vector3>>,
    uv: RefCell<Option<Vector2>>,
    uv2: RefCell<Option<Vector2>>,
    col: RefCell<Option<Color>>,
    prim: std::cell::Cell<i64>,
    ix: RefCell<Vec<u32>>,
}
fn tool_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let t = o.ext::<Tool>();
    let mut s = t.s.borrow_mut();
    match m {
        N::begin => {
            *s = Surf::default();
            t.ix.borrow_mut().clear();
            t.prim.set(a[0].int());
        }
        N::clear => *s = Surf::default(),
        N::set_normal => *t.n.borrow_mut() = Some(a[0].vec3()),
        N::set_uv => *t.uv.borrow_mut() = Some(a[0].vec2()),
        N::set_uv2 => *t.uv2.borrow_mut() = Some(a[0].vec2()),
        N::set_color => *t.col.borrow_mut() = Some(a[0].color()),
        N::set_material => s.mat = a[0].obj().cloned(),
        N::set_smooth_group
        | N::set_tangent
        | N::set_custom
        | N::set_custom_format
        | N::index
        | N::optimize_indices_for_cache => {}
        N::add_vertex => {
            s.pos.push(a[0].vec3());
            if let Some(n) = *t.n.borrow() {
                s.nrm.push(n);
            }
            if let Some(n) = *t.uv.borrow() {
                s.uv.push(n);
            }
            if let Some(n) = *t.uv2.borrow() {
                s.uv2.push(n);
            }
            if let Some(n) = *t.col.borrow() {
                s.col.push(n);
            }
        }
        N::add_index => t.ix.borrow_mut().push(a[0].int() as u32),
        N::generate_normals => {
            s.nrm = vec![Vector3::ZERO; s.pos.len()];
            let ix = tool_index(&s, &t);
            for f in ix.chunks_exact(3) {
                let [p, q, r] = [f[0], f[1], f[2]].map(|i| s.pos[i as usize]);
                let n = (p - r).cross(p - q);
                for i in f {
                    s.nrm[*i as usize] += n;
                }
            }
            s.nrm.iter_mut().for_each(|n| *n = n.normalized());
        }
        N::generate_tangents => {
            let ix = tool_index(&s, &t);
            let mut acc = vec![(Vector3::ZERO, Vector3::ZERO); s.pos.len()];
            if s.uv.len() == s.pos.len() {
                for f in ix.chunks_exact(3) {
                    let [i, j, k] = [f[0] as usize, f[1] as usize, f[2] as usize];
                    let (e1, e2, d1, d2) =
                        (s.pos[j] - s.pos[i], s.pos[k] - s.pos[i], s.uv[j] - s.uv[i], s.uv[k] - s.uv[i]);
                    let r = d1.x * d2.y - d2.x * d1.y;
                    if r.abs() < 1e-12 {
                        continue;
                    }
                    let (tn, bt) = ((e1 * d2.y - e2 * d1.y) / r, (e2 * d1.x - e1 * d2.x) / r);
                    for v in f {
                        acc[*v as usize].0 += tn;
                        acc[*v as usize].1 += bt;
                    }
                }
            }
            s.tan = acc
                .iter()
                .enumerate()
                .map(|(i, (x, b))| {
                    let n = s.nrm.get(i).copied().unwrap_or(Vector3::UP);
                    let t = (*x - n * n.dot(*x)).normalized();
                    Vector4::new(t.x, t.y, t.z, if n.cross(t).dot(*b) < 0.0 { 1.0 } else { -1.0 })
                })
                .collect();
        }
        N::commit => {
            let mut c = s.clone();
            c.idx = tool_index(&s, &t);
            let me = a.first().and_then(|v| v.obj()).cloned().unwrap_or_else(|| new_object(N::ArrayMesh));
            if !c.pos.is_empty() {
                add_surface(&me, &c, t.prim.get());
            }
            return Some(me.into());
        }
        N::commit_to_arrays => return Some(arrays(&s)),
        _ => return None,
    }
    Some(Nil)
}
fn tool_index(s: &Surf, t: &Tool) -> Vec<u32> {
    let i = t.ix.borrow();
    if i.is_empty() {
        (0..s.pos.len() as u32).collect()
    } else {
        i.clone()
    }
}

#[derive(Default)]
pub struct Multi {
    pub xf: RefCell<Vec<Transform3D>>,
    pub col: RefCell<Vec<Color>>,
    pub data: RefCell<Vec<Color>>,
}
fn multi_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let x = o.ext::<Multi>();
    let i = a.first().map_or(0, |v| v.int()) as usize;
    match m {
        N::set_instance_transform => {
            if let Some(t) = x.xf.borrow_mut().get_mut(i) {
                *t = a[1].xf3();
            }
        }
        N::get_instance_transform => return Some(x.xf.borrow().get(i).copied().unwrap_or_default().into()),
        N::set_instance_color => {
            if let Some(t) = x.col.borrow_mut().get_mut(i) {
                *t = a[1].color();
            }
        }
        N::set_instance_custom_data => {
            if let Some(t) = x.data.borrow_mut().get_mut(i) {
                *t = a[1].color();
            }
        }
        N::get_instance_color => return Some(x.col.borrow().get(i).copied().unwrap_or_default().into()),
        N::get_instance_custom_data => return Some(x.data.borrow().get(i).copied().unwrap_or_default().into()),
        N::get_aabb => return Some(Aabb::default().into()),
        _ => return None,
    }
    o.touch();
    Some(Nil)
}

/// Local bounds of a visual node.
pub fn bounds(o: &Obj) -> Aabb {
    match o.class.name {
        N::MeshInstance3D => o.po(N::mesh).map_or(Aabb::default(), |m| aabb(&m)),
        N::Sprite3D | N::AnimatedSprite3D => {
            let r = crate::texture::sprite_rect(o);
            let s = o.pf(N::pixel_size);
            let (p, z) = (r.position * s, r.size * s);
            let d = if o.pi(N::billboard) != 0 { p.abs().max((p + z).abs()).length() } else { 0.0 };
            if d > 0.0 {
                Aabb { position: Vector3::splat(-d), size: Vector3::splat(d * 2.0) }
            } else {
                Aabb { position: Vector3::new(p.x, p.y, -0.01), size: Vector3::new(z.x, z.y, 0.02) }
            }
        }
        _ if o.is(N::CSGShape3D) => csg(o).iter().map(|s| s.aabb()).reduce(|a, b| a.merge(b)).unwrap_or_default(),
        N::MultiMeshInstance3D => o
            .po(N::multimesh)
            .and_then(|mm| {
                let b = aabb(&mm.po(N::mesh)?);
                let m = mm.ext::<Multi>();
                let r = m.xf.borrow().iter().map(|t| t.xform_aabb(b)).reduce(|a, b| a.merge(b));
                r
            })
            .unwrap_or_default(),
        N::OmniLight3D => {
            let r = o.pf(N::omni_range);
            Aabb { position: Vector3::splat(-r), size: Vector3::splat(r * 2.0) }
        }
        N::SpotLight3D => {
            let (l, a) = (o.pf(N::spot_range), o.pf(N::spot_angle).to_radians());
            let r = a.sin() * l;
            Aabb { position: Vector3::new(-r, -r, -l), size: Vector3::new(r * 2.0, r * 2.0, l) }
        }
        _ => Aabb::default(),
    }
}
fn instance_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let key = |i: &Variant| name(&format!("surface_material_override/{}", i.int()));
    Some(match m {
        N::get_aabb => bounds(o).into(),
        N::set_surface_override_material => {
            o.put(key(&a[0]), a[1].clone());
            Nil
        }
        N::get_surface_override_material => o.stored(key(&a[0])).unwrap_or_default(),
        N::get_surface_override_material_count => Int(o.po(N::mesh).map_or(0, |m| surfaces(&m).len()) as i64),
        N::get_active_material => {
            let r = o.po(N::material_override).or_else(|| o.stored(key(&a[0])).and_then(|v| v.obj().cloned()));
            r.or_else(|| surfaces(&o.po(N::mesh)?).get(a[0].int() as usize)?.mat.clone()).into()
        }
        N::set_layer_mask_value => {
            let b = 1i64 << (a[0].int() - 1);
            let v = o.pi(N::layers);
            o.put(N::layers, Int(if a[1].truthy() { v | b } else { v & !b }));
            Nil
        }
        N::set_instance_shader_parameter => {
            o.put(name(&format!("instance_shader_parameters/{}", a[0].str())), a[1].clone());
            Nil
        }
        N::get_instance_shader_parameter => {
            o.stored(name(&format!("instance_shader_parameters/{}", a[0].str()))).unwrap_or_default()
        }
        N::get_instance | N::get_base => RID(o.id),
        _ => return None,
    })
}

//! 3D collision. Static geometry is a triangle soup; the only moving body type is a capsule.
use crate::names::{Name, N};
use crate::native::{gx, set_global3, Handler, H};
use crate::object::*;
use crate::ops::{dict, iter};
use crate::scene::tree;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

const EPSILON: f32 = 1e-5;
type Tri = [Vector3; 3];

/// Triangles with a bounding volume tree.
#[derive(Default)]
pub struct Soup {
    tris: Vec<Tri>,
    nodes: Vec<(Aabb, u32, u32)>,
    solid: bool,
    back: bool,
}
impl Soup {
    pub fn new(mut tris: Vec<Tri>, solid: bool, back: bool) -> Self {
        let mut nodes = vec![];
        if !tris.is_empty() {
            let n = tris.len();
            Self::build(&mut tris, 0, n, &mut nodes);
        }
        Self { tris, nodes, solid, back }
    }
    /// Leaves store (start, count | LEAF); inner nodes store (right child, 0) with the left child next to them.
    fn build(t: &mut [Tri], b: usize, e: usize, out: &mut Vec<(Aabb, u32, u32)>) {
        let bb = Aabb::from_points(t[b..e].iter().flatten());
        let i = out.len();
        out.push((bb, b as u32, (e - b) as u32));
        if e - b <= 4 {
            return;
        }
        let ax = if bb.size.x > bb.size.y && bb.size.x > bb.size.z {
            0
        } else if bb.size.y > bb.size.z {
            1
        } else {
            2
        };
        let m = (b + e) / 2;
        t[b..e].select_nth_unstable_by(m - b, |p, q| {
            let c = |t: &Tri| t[0].get(ax) + t[1].get(ax) + t[2].get(ax);
            c(p).total_cmp(&c(q))
        });
        Self::build(t, b, m, out);
        out[i] = (bb, out.len() as u32, 0);
        Self::build(t, m, e, out);
    }
    pub fn bounds(&self) -> Aabb {
        self.nodes.first().map_or(Aabb::default(), |n| n.0)
    }
    fn query(&self, keep: &dyn Fn(&Aabb) -> bool, f: &mut dyn FnMut(&Tri)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let (bb, a, n) = &self.nodes[i];
            if !keep(bb) {
                continue;
            }
            if *n > 0 {
                for t in &self.tris[*a as usize..(*a + *n) as usize] {
                    f(t);
                }
            } else {
                stack.push(*a as usize);
                stack.push(i + 1);
            }
        }
    }
}
/// Front-face normal. Front faces wind clockwise.
fn normal(t: &Tri) -> Vector3 {
    (t[0] - t[2]).cross(t[0] - t[1]).normalized()
}

struct Part {
    node: Obj,
    soup: Soup,
}
struct Body {
    o: Obj,
    parts: Vec<Part>,
    bb: Aabb,
}
#[derive(Default)]
struct World {
    bodies: RefCell<Vec<Rc<Body>>>,
    stale: RefCell<Vec<Obj>>,
    areas: RefCell<Vec<Obj>>,
}
thread_local!(static W: World = World::default());

fn body_of(o: &Obj) -> Option<Obj> {
    if o.is(N::CollisionObject3D) {
        Some(o.clone())
    } else {
        o.n().parent().filter(|p| p.is(N::CollisionObject3D))
    }
}
pub fn mark(o: &Obj) {
    if let Some(b) = body_of(o) {
        if b.n().inside.get() {
            W.with(|w| {
                let mut s = w.stale.borrow_mut();
                if !s.iter().any(|x| Rc::ptr_eq(x, &b)) {
                    s.push(b);
                }
            });
        }
    }
}

pub fn handler(c: Name) -> Option<&'static Handler> {
    static CO: Handler = Handler {
        enter: Some(|o| {
            mark_enter(o);
            if o.is(N::Area3D) {
                W.with(|w| w.areas.borrow_mut().push(o.clone()));
            }
        }),
        exit: Some(leave),
        call: Some(object_call),
        changed: Some(|o, n| {
            if n == N::collision_layer {
                mark(o);
            }
        }),
        ..H
    };
    static CS: Handler = Handler {
        enter: Some(mark),
        exit: Some(mark),
        changed: Some(|o, n| {
            if matches!(n, N::shape | N::disabled) {
                mark(o);
            }
        }),
        ..H
    };
    static CB: Handler = Handler { call: Some(char_call), ..H };
    static PB: Handler = Handler { call: Some(phys_call), ..H };
    static AR: Handler = Handler { call: Some(area_call), ..H };
    static RC: Handler = Handler {
        call: Some(ray_call),
        physics: Some(|o, _| {
            if o.pb(N::enabled) {
                cast(o);
            }
        }),
        ..H
    };
    static KC: Handler = Handler { call: Some(hit_call), ..H };
    Some(match c {
        N::CollisionObject3D => &CO,
        N::CollisionShape3D => &CS,
        N::CharacterBody3D => &CB,
        N::PhysicsBody3D => &PB,
        N::Area3D => &AR,
        N::RayCast3D => &RC,
        N::KinematicCollision3D | N::PhysicsTestMotionResult3D => &KC,
        _ => return None,
    })
}
fn mark_enter(o: &Obj) {
    W.with(|w| w.stale.borrow_mut().push(o.clone()));
}
fn leave(o: &Obj) {
    W.with(|w| {
        w.bodies.borrow_mut().retain(|b| !Rc::ptr_eq(&b.o, o));
        w.stale.borrow_mut().retain(|b| !Rc::ptr_eq(b, o));
        w.areas.borrow_mut().retain(|b| !Rc::ptr_eq(b, o));
    });
}
fn object_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let p = |s: &str| if s.contains("mask") { N::collision_mask } else { N::collision_layer };
    Some(match m {
        N::set_collision_layer_value | N::set_collision_mask_value => {
            let k = p(m.as_str());
            let b = 1i64 << (a[0].int() - 1);
            let v = o.pi(k);
            set_native(o, k, Int(if a[1].truthy() { v | b } else { v & !b }));
            Nil
        }
        N::get_collision_layer_value | N::get_collision_mask_value => {
            Bool(o.pi(p(m.as_str())) & (1i64 << (a[0].int() - 1)) != 0)
        }
        N::get_rid => RID(o.id),
        _ => return None,
    })
}

// Shapes

pub fn box_tris(s: Vector3) -> Vec<Tri> {
    let h = s * 0.5;
    let v = |i: usize| {
        Vector3::new(
            if i & 1 != 0 { h.x } else { -h.x },
            if i & 2 != 0 { h.y } else { -h.y },
            if i & 4 != 0 { h.z } else { -h.z },
        )
    };
    let mut out = vec![];
    for f in [[0, 1, 3, 2], [5, 4, 6, 7], [4, 0, 2, 6], [1, 5, 7, 3], [2, 3, 7, 6], [4, 5, 1, 0]] {
        out.push([v(f[0]), v(f[2]), v(f[1])]);
        out.push([v(f[0]), v(f[3]), v(f[2])]);
    }
    fix(out)
}
/// Orients the triangles of a convex solid around the origin outward.
fn fix(mut t: Vec<Tri>) -> Vec<Tri> {
    for t in &mut t {
        if normal(t).dot(t[0] + t[1] + t[2]) < 0.0 {
            t.swap(1, 2);
        }
    }
    t
}
fn lathe(profile: &[(f32, f32)], seg: usize) -> Vec<Tri> {
    let p = |i: usize, s: usize| {
        let a = s as f32 / seg as f32 * std::f32::consts::TAU;
        Vector3::new(a.sin() * profile[i].0, profile[i].1, a.cos() * profile[i].0)
    };
    let mut out = vec![];
    for i in 0..profile.len() - 1 {
        for s in 0..seg {
            let q = [p(i, s), p(i, s + 1), p(i + 1, s + 1), p(i + 1, s)];
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                if (t[1] - t[0]).cross(t[2] - t[0]).length_squared() > 1e-14 {
                    out.push(t);
                }
            }
        }
    }
    fix(out)
}
fn shape_tris(s: &Obj) -> (Vec<Tri>, bool, bool) {
    let arc = |r: f32, c: f32, a: f32, b: f32| {
        (0..=6)
            .map(move |i| {
                let t = a + (b - a) * i as f32 / 6.0;
                (r * t.cos(), c + r * t.sin())
            })
            .collect::<Vec<_>>()
    };
    let q = std::f32::consts::FRAC_PI_2;
    match s.class.name {
        N::BoxShape3D => (box_tris(s.p(N::size).vec3()), true, false),
        N::SphereShape3D => {
            let r = s.pf(N::radius);
            let mut p = arc(r, 0.0, -q, 0.0);
            p.extend(arc(r, 0.0, 0.0, q));
            (lathe(&p, 16), true, false)
        }
        N::CapsuleShape3D => {
            let (r, h) = (s.pf(N::radius), s.pf(N::height));
            let c = (h * 0.5 - r).max(0.0);
            let mut p = arc(r, -c, -q, 0.0);
            p.extend(arc(r, c, 0.0, q));
            (lathe(&p, 16), true, false)
        }
        N::CylinderShape3D => {
            let (r, h) = (s.pf(N::radius), s.pf(N::height) * 0.5);
            (lathe(&[(0.0, -h), (r, -h), (r, h), (0.0, h)], 24), true, false)
        }
        N::ConcavePolygonShape3D => {
            let v = if let PackedVector3Array(a) = s.p(N::data) {
                a.borrow().chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
            } else {
                vec![]
            };
            (v, false, s.pb(N::backface_collision))
        }
        n => {
            crate::err(&format!("collision shape {n} is not supported"));
            (vec![], false, false)
        }
    }
}
fn refresh() {
    let stale = W.with(|w| w.stale.take());
    for o in stale {
        if !o.alive() || !o.n().inside.get() {
            continue;
        }
        let mut parts = vec![];
        for c in o.n().kids() {
            if c.class.name != N::CollisionShape3D || c.pb(N::disabled) {
                continue;
            }
            let Some(s) = c.po(N::shape) else { continue };
            let t = gx(&c);
            let flip = t.basis.determinant() < 0.0;
            let (tris, solid, back) = shape_tris(&s);
            let tris = tris
                .into_iter()
                .map(|p| {
                    let p = p.map(|v| t.xform(v));
                    if flip {
                        [p[0], p[2], p[1]]
                    } else {
                        p
                    }
                })
                .collect();
            parts.push(Part { node: c, soup: Soup::new(tris, solid, back) });
        }
        let bb = parts.iter().map(|p| p.soup.bounds()).reduce(|a, b| a.merge(b)).unwrap_or_default();
        W.with(|w| {
            let mut b = w.bodies.borrow_mut();
            let n = Rc::new(Body { o: o.clone(), parts, bb });
            match b.iter().position(|x| Rc::ptr_eq(&x.o, &o)) {
                Some(i) => b[i] = n,
                None => b.push(n),
            }
        });
    }
}
fn overlap(a: &Aabb, b: &Aabb) -> bool {
    let (e, f) = (a.end(), b.end());
    a.position.x <= f.x
        && e.x >= b.position.x
        && a.position.y <= f.y
        && e.y >= b.position.y
        && a.position.z <= f.z
        && e.z >= b.position.z
}

// Capsule against triangle

fn point_tri(p: Vector3, t: &Tri) -> Vector3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let d = 1.0 / (va + vb + vc);
    a + ab * (vb * d) + ac * (vc * d)
}
fn seg_seg(p1: Vector3, q1: Vector3, p2: Vector3, q2: Vector3) -> (Vector3, Vector3) {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let (s, t);
    if a <= 1e-12 {
        s = 0.0;
        t = if e > 1e-12 { (f / e).clamp(0.0, 1.0) } else { 0.0 };
    } else {
        let c = d1.dot(r);
        if e <= 1e-12 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let s0 = if den > 1e-12 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            } else {
                t = t0;
                s = s0;
            }
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}
/// Closest points (on the segment, on the triangle).
fn seg_tri(p: Vector3, q: Vector3, t: &Tri) -> (Vector3, Vector3) {
    if let Some(h) = ray_tri(p, q - p, t) {
        if h <= 1.0 {
            let x = p + (q - p) * h;
            return (x, x);
        }
    }
    let mut best = (p, point_tri(p, t));
    let mut d = best.0.distance_squared_to(best.1);
    let mut test = |c: (Vector3, Vector3)| {
        let e = c.0.distance_squared_to(c.1);
        if e < d {
            d = e;
            best = c;
        }
    };
    test((q, point_tri(q, t)));
    for i in 0..3 {
        test(seg_seg(p, q, t[i], t[(i + 1) % 3]));
    }
    best
}
fn ray_tri(o: Vector3, d: Vector3, t: &Tri) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = o - t[0];
    let u = s.dot(p) / det;
    if !(-1e-6..=1.000001).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    if v < -1e-6 || u + v > 1.000001 {
        return None;
    }
    let h = e2.dot(q) / det;
    (h >= 0.0).then_some(h)
}

#[derive(Clone, Copy)]
struct Capsule {
    a: Vector3,
    b: Vector3,
    r: f32,
}
impl Capsule {
    fn moved(self, d: Vector3) -> Self {
        Self { a: self.a + d, b: self.b + d, r: self.r }
    }
    fn bounds(self, m: f32) -> Aabb {
        let e = Vector3::splat(self.r + m);
        let p = self.a.min(self.b) - e;
        Aabb { position: p, size: self.a.max(self.b) + e - p }
    }
    /// Distance from the surface to a triangle, and the direction away from the triangle.
    fn gap(self, t: &Tri) -> (f32, Vector3, Vector3) {
        let (s, p) = seg_tri(self.a, self.b, t);
        let d = s - p;
        let l = d.length();
        if l > 1e-6 {
            (l - self.r, d / l, p)
        } else {
            let n = normal(t);
            let n = if ((self.a + self.b) * 0.5 - t[0]).dot(n) < 0.0 { -n } else { n };
            (-self.r, n, p)
        }
    }
}
/// Collision capsules of a body placed at `at`.
fn capsules(o: &Obj, at: &Transform3D) -> Vec<Capsule> {
    let inv = gx(o).affine_inverse();
    o.n()
        .kids()
        .iter()
        .filter(|c| c.class.name == N::CollisionShape3D && !c.pb(N::disabled))
        .filter_map(|c| {
            let s = c.po(N::shape)?;
            let t = at.mul(&inv.mul(&gx(c)));
            let (r, h) = match s.class.name {
                N::CapsuleShape3D | N::CylinderShape3D => (s.pf(N::radius), s.pf(N::height)),
                N::SphereShape3D => (s.pf(N::radius), 0.0),
                _ => {
                    crate::err("moving bodies must use capsule shapes");
                    return None;
                }
            };
            let k = t.basis.xform(Vector3::new(0.0, (h * 0.5 - r).max(0.0), 0.0));
            Some(Capsule { a: t.origin - k, b: t.origin + k, r })
        })
        .collect()
}

#[derive(Clone)]
pub struct Hit {
    normal: Vector3,
    point: Vector3,
    depth: f32,
    body: Obj,
    part: Obj,
}
#[derive(Clone, Default)]
struct Motion {
    travel: Vector3,
    rest: Vector3,
    safe: f32,
    unsafe_: f32,
    hits: Vec<Hit>,
    hit: bool,
}

struct Filter {
    mask: i64,
    skip: Vec<u64>,
}
fn solids(f: &Filter, bb: &Aabb, areas: bool, bodies: bool) -> Vec<Rc<Body>> {
    W.with(|w| {
        w.bodies
            .borrow()
            .iter()
            .filter(|b| {
                overlap(&b.bb, bb)
                    && !b.parts.is_empty()
                    && b.o.pi(N::collision_layer) & f.mask != 0
                    && !f.skip.contains(&b.o.id)
                    && if b.o.class.name == N::Area3D { areas } else { bodies }
            })
            .cloned()
            .collect()
    })
}
/// Contacts closer than `reach`. Edges and corners that belong to a neighbouring face already in contact are left out,
/// so walking across a flat tiled floor never catches on the seams.
fn contacts(caps: &[Capsule], reach: f32, set: &[Rc<Body>], f: &mut dyn FnMut(Hit) -> bool) {
    for c in caps {
        let bb = c.bounds(reach);
        for b in set {
            let mut seen: Vec<Vector3> = vec![];
            let mut later: Vec<(f32, Vector3, Vector3, Tri, usize)> = vec![];
            let mut faces: Vec<(f32, Vector3, Vector3, usize)> = vec![];
            for (i, p) in b.parts.iter().enumerate() {
                p.soup.query(&|x| overlap(x, &bb), &mut |t| {
                    let (g, n, at) = c.gap(t);
                    if g > reach {
                        return;
                    }
                    let k = normal(t);
                    if !p.soup.solid && !p.soup.back && k.dot(n) < 0.0 {
                        return;
                    }
                    if k.dot(n) > 0.999848 {
                        faces.push((g, n, at, i));
                        seen.extend(t);
                    } else {
                        later.push((g, n, at, *t, i));
                    }
                });
            }
            let mut hit = |(g, n, at, i): (f32, Vector3, Vector3, usize)| {
                f(Hit { normal: n, point: at, depth: -g, body: b.o.clone(), part: b.parts[i].node.clone() })
            };
            for x in faces {
                if !hit(x) {
                    return;
                }
            }
            later.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (g, n, at, t, i) in later {
                let known = |v: Vector3| seen.iter().any(|s| s.distance_squared_to(v) < 1e-8);
                let (_, e) = (0..3)
                    .map(|i| (at.distance_squared_to(on_edge(at, t[i], t[(i + 1) % 3])), i))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap();
                let (v, w) = (t[e], t[(e + 1) % 3]);
                let k = (at - v).dot(w - v) / (w - v).length_squared().max(1e-12);
                let inner = if k < 1e-6 {
                    known(v)
                } else if k > 1.0 - 1e-6 {
                    known(w)
                } else {
                    known(v) && known(w)
                };
                if !inner && !hit((g, n, at, i)) {
                    return;
                }
                seen.extend(t);
            }
        }
    }
}
fn on_edge(p: Vector3, a: Vector3, b: Vector3) -> Vector3 {
    let d = b - a;
    a + d * ((p - a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0)
}
fn test_motion(o: &Obj, from: &Transform3D, motion: Vector3, margin: f32, max: usize, recovery_hits: bool) -> Motion {
    refresh();
    let margin = margin.max(0.0001);
    let caps = capsules(o, from);
    if caps.is_empty() {
        return Motion { travel: motion, safe: 1.0, unsafe_: 1.0, ..Default::default() };
    }
    let f = Filter { mask: o.pi(N::collision_mask), skip: vec![o.id] };
    let bb = caps.iter().map(|c| c.bounds(margin * 2.0 + 0.2)).reduce(|a, b| a.merge(b)).unwrap();
    let swept = bb.merge(Aabb { position: bb.position + motion, size: bb.size });
    let set = solids(&f, &swept, false, true);

    // Push out of anything closer than the margin.
    let mut rec = Vector3::ZERO;
    let mut recovered = false;
    for _ in 0..4 {
        let c: Vec<_> = caps.iter().map(|c| c.moved(rec)).collect();
        let mut step = Vector3::ZERO;
        let mut any = false;
        contacts(&c, margin, &set, &mut |h| {
            any = true;
            let d = h.depth + margin - step.dot(h.normal);
            if d > 0.0 {
                step += h.normal * d * 0.4;
            }
            true
        });
        if !any {
            break;
        }
        recovered = true;
        if step == Vector3::ZERO {
            break;
        }
        rec += step;
    }

    // Binary search for the first touch, one body at a time, to about a millimetre.
    let len = motion.length();
    let (mut safe, mut unsafe_) = (1.0f32, 1.0f32);
    let mut hit = false;
    if len > 0.0 {
        let steps = ((1000.0 * len).log2() as i32).clamp(4, 16);
        for c in &caps {
            for b in &set {
                let b = std::slice::from_ref(b);
                let hits = |t: f32| {
                    let mut any = false;
                    contacts(&[c.moved(rec + motion * t)], 0.0, b, &mut |_| {
                        any = true;
                        false
                    });
                    any
                };
                if !hits(1.0) {
                    continue;
                }
                let (mut lo, mut hi, mut k) = (0.0f32, 1.0f32, 0.5f32);
                for j in 0..steps {
                    let t = lo + (hi - lo) * k;
                    if hits(t) {
                        hit = true;
                        hi = t;
                        k = if j == 0 || lo > 0.0 { 0.5 } else { 0.25 };
                    } else {
                        lo = t;
                        k = if j == 0 || hi < 1.0 { 0.5 } else { 0.75 };
                    }
                }
                if lo < safe {
                    (safe, unsafe_) = (lo, hi);
                }
            }
        }
    }
    let mut hits: Vec<Hit> = vec![];
    if hit || (recovered && recovery_hits) {
        let c: Vec<_> = caps.iter().map(|c| c.moved(rec + motion * unsafe_)).collect();
        let dir = motion.normalized();
        contacts(&c, margin, &set, &mut |mut h| {
            h.depth += margin;
            if h.depth <= 0.0 || (len > 0.0 && dir.dot(h.normal) >= -1e-5) {
                return true;
            }
            match hits.iter_mut().find(|x| Rc::ptr_eq(&x.body, &h.body) && x.normal.dot(h.normal) > 0.999) {
                Some(x) => {
                    if h.depth > x.depth {
                        *x = h
                    }
                }
                None => hits.push(h),
            }
            true
        });
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        hits.truncate(max);
    }
    if hits.is_empty() {
        return Motion { travel: rec + motion, safe: 1.0, unsafe_: 1.0, ..Default::default() };
    }
    Motion { travel: rec + motion * safe, rest: motion * (1.0 - safe), safe, unsafe_, hits, hit: true }
}

// Character controller

#[derive(Default)]
struct Char {
    floor: Cell<bool>,
    wall: Cell<bool>,
    ceiling: Cell<bool>,
    floor_n: Cell<Vector3>,
    wall_n: Cell<Vector3>,
    last: Cell<Vector3>,
    real: Cell<Vector3>,
    slides: RefCell<Vec<Motion>>,
}
const ALL: (bool, bool, bool) = (true, true, true);
fn slide(v: Vector3, n: Vector3) -> Vector3 {
    v.slide(n)
}
fn move_and_collide(
    o: &Obj,
    motion: Vector3,
    max: usize,
    recovery: bool,
    test: bool,
    cancel: bool,
    from: Option<Transform3D>,
) -> Motion {
    let from = from.unwrap_or_else(|| gx(o));
    let margin = o.pf(N::safe_margin).max(0.0001);
    let mut r = test_motion(o, &from, motion, margin, max, recovery);
    let len = motion.length();
    if cancel {
        let mut precision = 0.001;
        let mut c = true;
        if r.hit {
            precision += len * (r.unsafe_ - r.safe);
            if r.hits[0].depth > margin * 1.5 + precision {
                c = false;
            }
        }
        if c {
            let n = if len > EPSILON { motion / len } else { Vector3::ZERO };
            let p = r.travel.dot(n);
            if (r.travel - n * p).length() < margin + precision {
                r.travel = n * p;
                r.rest = motion - r.travel;
            }
        }
    }
    if !test {
        set_global3(o, Transform3D::new(from.basis, from.origin + r.travel));
    }
    r
}
/// Classifies contacts as floor, wall or ceiling. `apply` selects which body state to update.
fn classify(o: &Obj, c: &Char, r: &Motion, apply: (bool, bool, bool)) -> (bool, bool, bool) {
    let up = o.p(N::up_direction).vec3();
    let max = o.pf(N::floor_max_angle) + 0.01;
    let (mut floor, mut wall, mut ceil) = (false, false, false);
    let (mut fd, mut wd) = (-1.0, -1.0);
    let (was_wall, prev) = (c.wall.get(), c.wall_n.get());
    let (mut n, mut sum, mut last) = (0, Vector3::ZERO, Vector3::ZERO);
    for h in r.hits.iter().rev() {
        let ang = |u: Vector3| h.normal.dot(u).clamp(-1.0, 1.0).acos();
        if ang(up) <= max {
            floor = true;
            if apply.0 && h.depth > fd {
                c.floor.set(true);
                c.floor_n.set(h.normal);
                fd = h.depth;
            }
            continue;
        }
        if ang(-up) <= max {
            ceil = true;
            if apply.2 {
                c.ceiling.set(true);
            }
            continue;
        }
        wall = true;
        if apply.1 && h.depth > wd {
            c.wall.set(true);
            wd = h.depth;
            c.wall_n.set(h.normal);
        }
        if !h.normal.is_equal_approx(last) {
            last = h.normal;
            sum += h.normal;
            n += 1;
        }
    }
    if wall && n > 1 && !floor {
        let s = sum.normalized();
        if s.dot(up).clamp(-1.0, 1.0).acos() <= max {
            if apply.0 {
                c.floor.set(true);
                c.floor_n.set(s);
            }
            if apply.1 {
                c.wall.set(was_wall);
                c.wall_n.set(prev);
            }
            return (true, false, ceil);
        }
    }
    (floor, wall, ceil)
}
fn floor_snap(o: &Obj, c: &Char) {
    if c.floor.get() {
        return;
    }
    let up = o.p(N::up_direction).vec3();
    let len = o.pf(N::floor_snap_length).max(o.pf(N::safe_margin));
    let from = gx(o);
    let r = move_and_collide(o, -up * len, 4, true, true, false, None);
    if r.hit && classify(o, c, &r, (true, false, false)).0 {
        // Only follow the floor along the up axis so recovery does not drag the body sideways.
        let t = if r.travel.length() > o.pf(N::safe_margin) { up * up.dot(r.travel) } else { Vector3::ZERO };
        set_global3(o, Transform3D::new(from.basis, from.origin + t));
    }
}
fn move_and_slide(o: &Obj) -> bool {
    let c = o.ext::<Char>();
    let delta = if tree().in_physics.get() { tree().physics_delta.get() } else { tree().delta.get() } as f32;
    let up = o.p(N::up_direction).vec3();
    let start = gx(o).origin;
    let mut vel = o.p(N::velocity).vec3();
    let was_floor = c.floor.get();
    let prev_floor = c.floor_n.get();
    c.floor.set(false);
    c.wall.set(false);
    c.ceiling.set(false);
    c.floor_n.set(Vector3::ZERO);
    c.wall_n.set(Vector3::ZERO);
    c.slides.borrow_mut().clear();
    let mut motion = vel * delta;
    let slide_up = slide(motion, up);
    let stop_on_slope = o.pb(N::floor_stop_on_slope);
    let margin = o.pf(N::safe_margin);
    let (block, constant, on_ceiling, min_angle) = (
        o.pb(N::floor_block_on_wall),
        o.pb(N::floor_constant_speed),
        o.pb(N::slide_on_ceiling),
        o.pf(N::wall_min_slide_angle),
    );
    let mut sliding = !stop_on_slope;
    let mut can_const = sliding;
    let mut first = true;
    let rising = vel.dot(up) > 0.0;
    let mut total = Vector3::ZERO;
    let shift = |d: Vector3| {
        let g = gx(o);
        set_global3(o, Transform3D::new(g.basis, g.origin + d));
    };
    for _ in 0..o.pi(N::max_slides) {
        let mut r = move_and_collide(o, motion, 6, true, false, !sliding, None);
        c.last.set(r.travel);
        let mut collided = r.hit;
        if collided {
            c.slides.borrow_mut().push(r.clone());
            let prev_wall = c.wall.get();
            let (_, rwall, rceil) = classify(o, &c, &r, ALL);
            if c.floor.get() && stop_on_slope && (vel.normalized() + up).length() < 0.01 {
                if r.travel.length() <= margin + EPSILON {
                    shift(-r.travel);
                }
                vel = Vector3::ZERO;
                c.last.set(Vector3::ZERO);
                break;
            }
            if r.rest.is_zero_approx() {
                break;
            }
            let mut default = true;
            if rwall && slide_up.dot(c.wall_n.get()) <= 0.0 {
                let wn = c.wall_n.get();
                if block {
                    let h = slide(wn, up).normalized();
                    if (-h.dot(slide(motion, up).normalized())).clamp(-1.0, 1.0).acos() < std::f32::consts::FRAC_PI_2 {
                        default = false;
                        if was_floor && !rising {
                            let t = r.travel.length();
                            if t <= margin + EPSILON {
                                shift(-r.travel);
                                r.travel = Vector3::ZERO;
                            } else if t < (margin * 20.0).min(0.1) {
                                shift(-slide(r.travel, up));
                                motion = slide(motion, up);
                                r.travel = Vector3::ZERO;
                            } else {
                                r.travel = slide(r.travel, up);
                                motion = r.rest;
                            }
                            if !c.floor.get() {
                                floor_snap(o, &c);
                            }
                        } else {
                            motion = r.rest;
                        }
                        let fwd = h;
                        motion = slide(motion, fwd);
                        vel = if rising {
                            let s = slide(vel, r.hits[0].normal);
                            up * up.dot(vel) + slide(s, up)
                        } else {
                            slide(vel, fwd)
                        };
                        if was_floor && !rising && motion.dot(up) > 0.0 {
                            let side = prev_floor.cross(wn);
                            if side != Vector3::ZERO {
                                motion = side * motion.dot(side);
                            }
                        }
                        let mut stop = prev_wall && !rising;
                        if !c.floor.get() && motion.dot(up) < 0.0 {
                            let s = slide(motion, wn);
                            if s.dot(up) < 0.0 {
                                stop = false;
                                motion = s;
                            }
                        }
                        if stop {
                            motion = Vector3::ZERO;
                            vel = Vector3::ZERO;
                        }
                    }
                }
                if was_floor && min_angle > 0.0 && rwall {
                    let h = slide(wn, up).normalized();
                    if (-h.dot(slide_up.normalized())).clamp(-1.0, 1.0).acos() < min_angle {
                        motion = up * motion.dot(up);
                        vel = up * vel.dot(up);
                        default = false;
                    }
                }
            }
            if default {
                if (sliding || !c.floor.get()) && (!c.ceiling.get() || on_ceiling || !rising) {
                    let n = r.hits[0].normal;
                    let mut s = slide(r.rest, n);
                    if c.floor.get() && !c.wall.get() && !slide_up.is_zero_approx() {
                        let l = s.length();
                        s = up.cross(r.rest).cross(c.floor_n.get()).normalized() * l;
                    }
                    motion = if s.dot(vel) > 0.0 { s } else { Vector3::ZERO };
                    if on_ceiling && rceil {
                        vel = if rising { slide(vel, n) } else { up * up.dot(vel) };
                    }
                } else {
                    motion = r.rest;
                    if rceil && !on_ceiling && rising {
                        vel = slide(vel, up);
                        motion = slide(motion, up);
                    }
                }
            }
            total += r.travel;
            if was_floor && constant && can_const && c.floor.get() && !motion.is_zero_approx() {
                motion = motion.normalized() * (slide_up.length() - slide(total, up).length()).max(0.0);
            }
        } else if constant && first && was_floor && !rising && {
            let t = move_and_collide(o, -up * o.pf(N::floor_snap_length).max(margin), 4, true, true, false, None);
            t.hit && classify(o, &c, &t, (false, false, false)).0
        } {
            can_const = false;
            sliding = true;
            shift(-r.travel);
            motion = up.cross(motion).cross(prev_floor).normalized() * slide_up.length();
            collided = true;
        }
        if !collided || motion.is_zero_approx() {
            break;
        }
        can_const = !can_const && !sliding;
        sliding = true;
        first = false;
    }
    if was_floor && !rising {
        floor_snap(o, &c);
    }
    if c.floor.get() && !rising {
        vel = slide(vel, up);
    }
    o.put(N::velocity, vel.into());
    c.real.set((gx(o).origin - start) / delta.max(1e-6));
    let hit = !c.slides.borrow().is_empty();
    hit
}
fn char_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let c = o.ext::<Char>();
    let (f, w, l) = (c.floor.get(), c.wall.get(), c.ceiling.get());
    Some(match m {
        N::move_and_slide => Bool(move_and_slide(o)),
        N::is_on_floor => Bool(f),
        N::is_on_wall => Bool(w),
        N::is_on_ceiling => Bool(l),
        N::is_on_floor_only => Bool(f && !w && !l),
        N::is_on_wall_only => Bool(w && !f && !l),
        N::apply_floor_snap => {
            floor_snap(o, &c);
            Nil
        }
        N::get_floor_normal => c.floor_n.get().into(),
        N::get_wall_normal => c.wall_n.get().into(),
        N::get_last_motion => c.last.get().into(),
        N::get_real_velocity => c.real.get().into(),
        N::get_floor_angle => c.floor_n.get().angle_to(Vector3::UP).into(),
        N::get_slide_collision_count => Int(c.slides.borrow().len() as i64),
        N::get_slide_collision => {
            let s = c.slides.borrow().get(a[0].int() as usize)?.clone();
            collision(&new_object(N::KinematicCollision3D), s)
        }
        _ => return None,
    })
}
fn phys_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::test_move => {
            let mg = a.get(3).map_or(0.001, |v| v.f32());
            let r = test_motion(
                o,
                &a[0].xf3(),
                a[1].vec3(),
                mg,
                a.get(5).map_or(1, |v| v.int() as usize),
                a.get(4).is_some_and(|v| v.truthy()),
            );
            let h = r.hit;
            if let Some(c) = a.get(2).and_then(|v| v.obj()) {
                collision(c, r);
            }
            Bool(h)
        }
        N::move_and_collide => {
            let r = move_and_collide(o, a[0].vec3(), 1, false, a.get(1).is_some_and(|v| v.truthy()), true, None);
            if r.hit {
                collision(&new_object(N::KinematicCollision3D), r)
            } else {
                Nil
            }
        }
        N::add_collision_exception_with | N::remove_collision_exception_with => Nil,
        _ => return None,
    })
}
#[derive(Default)]
struct Coll(RefCell<Motion>);
fn collision(o: &Obj, m: Motion) -> Variant {
    *o.ext::<Coll>().0.borrow_mut() = m;
    o.into()
}
fn hit_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let c = o.ext::<Coll>();
    let c = c.0.borrow();
    let h = c.hits.get(a.first().map_or(0, |v| v.int() as usize));
    Some(match m {
        N::get_travel => c.travel.into(),
        N::get_remainder => c.rest.into(),
        N::get_collision_count => Int(c.hits.len() as i64),
        N::get_normal | N::get_collision_normal => h.map_or(Vector3::ZERO, |h| h.normal).into(),
        N::get_position | N::get_collision_point => h.map_or(Vector3::ZERO, |h| h.point).into(),
        N::get_depth | N::get_collision_depth => h.map_or(0.0, |h| h.depth).into(),
        N::get_collider => h.map(|h| h.body.clone()).into(),
        N::get_collider_shape => h.map(|h| h.part.clone()).into(),
        N::get_angle => h.map_or(0.0, |h| h.normal.angle_to(a.get(1).map_or(Vector3::UP, |u| u.vec3()))).into(),
        N::get_collision_safe_fraction => c.safe.into(),
        N::get_collision_unsafe_fraction => c.unsafe_.into(),
        _ => return None,
    })
}

// Rays

struct RayHit {
    t: f32,
    point: Vector3,
    normal: Vector3,
    body: Obj,
}
fn ray(from: Vector3, to: Vector3, f: &Filter, bodies: bool, areas: bool) -> Option<RayHit> {
    refresh();
    let d = to - from;
    let p = from.min(to);
    let bb = Aabb { position: p, size: from.max(to) - p };
    let mut best: Option<RayHit> = None;
    let inv = Vector3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
    let slab = |b: &Aabb, max: f32| {
        let (lo, hi) = ((b.position - from) * inv, (b.end() - from) * inv);
        let (mn, mx) = (lo.min(hi), lo.max(hi));
        let near = mn.x.max(mn.y).max(mn.z).max(0.0);
        near <= mx.x.min(mx.y).min(mx.z) + 1e-5 && near <= max
    };
    for b in solids(f, &bb, areas, bodies) {
        for p in &b.parts {
            let max = best.as_ref().map_or(1.0, |h| h.t);
            let mut near = (max, None);
            p.soup.query(&|x| overlap(x, &bb) && slab(&x.grow(1e-4), max), &mut |t| {
                let n = normal(t);
                if n.dot(d) > 0.0 && (p.soup.solid || !p.soup.back) {
                    return;
                }
                if let Some(h) = ray_tri(from, d, t) {
                    if h < near.0 || (h <= near.0 && near.1.is_none()) {
                        near = (h, Some(if n.dot(d) > 0.0 { -n } else { n }));
                    }
                }
            });
            if let (t, Some(n)) = near {
                best = Some(RayHit { t, point: from + d * t, normal: n, body: b.o.clone() });
            }
        }
    }
    best
}
pub fn server(m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::intersect_ray => {
            let q = a[0].obj()?;
            let skip = iter(&q.p(N::exclude))
                .map(|v| match v {
                    Object(o) => o.id,
                    v => v.int() as u64,
                })
                .collect();
            match ray(
                q.p(N::from).vec3(),
                q.p(N::to).vec3(),
                &Filter { mask: q.pi(N::collision_mask), skip },
                q.pb(N::collide_with_bodies),
                q.pb(N::collide_with_areas),
            ) {
                Some(h) => dict(vec![
                    ("position".into(), h.point.into()),
                    ("normal".into(), h.normal.into()),
                    ("collider".into(), (&h.body).into()),
                    ("collider_id".into(), Int(h.body.id as i64)),
                    ("rid".into(), RID(h.body.id)),
                    ("shape".into(), Int(0)),
                    ("face_index".into(), Int(-1)),
                ]),
                None => dict(vec![]),
            }
        }
        N::body_test_motion => {
            let id = a[0].int() as u64;
            let o = W.with(|w| w.bodies.borrow().iter().find(|b| b.o.id == id).map(|b| b.o.clone()))?;
            let p = a[1].obj()?;
            let r = test_motion(
                &o,
                &p.p(N::from).xf3(),
                p.p(N::motion).vec3(),
                p.pf(N::margin),
                p.pi(N::max_collisions) as usize,
                p.pb(N::recovery_as_collision),
            );
            let h = r.hit;
            if let Some(x) = a.get(2).and_then(|v| v.obj()) {
                collision(x, r);
            }
            Bool(h)
        }
        _ => return None,
    })
}
#[derive(Default)]
struct RayState(RefCell<Option<RayHit>>);
fn cast(o: &Obj) {
    let t = gx(o);
    let mut skip = vec![];
    if o.pb(N::exclude_parent) {
        if let Some(p) = o.n().parent().filter(|p| p.is(N::CollisionObject3D)) {
            skip.push(p.id);
        }
    }
    *o.ext::<RayState>().0.borrow_mut() = ray(
        t.origin,
        t.xform(o.p(N::target_position).vec3()),
        &Filter { mask: o.pi(N::collision_mask), skip },
        o.pb(N::collide_with_bodies),
        o.pb(N::collide_with_areas),
    );
}
fn ray_call(o: &Obj, m: Name, _: &[Variant]) -> Option<Variant> {
    if m == N::force_raycast_update {
        cast(o);
        return Some(Nil);
    }
    let s = o.ext::<RayState>();
    let s = s.0.borrow();
    let h = s.as_ref();
    Some(match m {
        N::is_colliding => Bool(h.is_some()),
        N::get_collider => h.map(|h| h.body.clone()).into(),
        N::get_collision_normal => h.map_or(Vector3::ZERO, |h| h.normal).into(),
        N::get_collision_point => h.map_or(Vector3::ZERO, |h| h.point).into(),
        N::add_exception | N::clear_exceptions => Nil,
        _ => return None,
    })
}

// Areas

#[derive(Default)]
struct AreaState {
    inside: RefCell<Vec<Obj>>,
}
fn area_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = o.ext::<AreaState>();
    let list = |area: bool| -> Vec<Variant> {
        s.inside.borrow().iter().filter(|x| x.alive() && x.is(N::Area3D) == area).map(|x| x.into()).collect()
    };
    Some(match m {
        N::get_overlapping_bodies => list(false).into(),
        N::get_overlapping_areas => list(true).into(),
        N::has_overlapping_bodies => Bool(!list(false).is_empty()),
        N::has_overlapping_areas => Bool(!list(true).is_empty()),
        N::overlaps_body | N::overlaps_area => {
            Bool(s.inside.borrow().iter().any(|x| a[0].obj().is_some_and(|y| Rc::ptr_eq(x, y))))
        }
        _ => return None,
    })
}
fn touches(b: &Body, caps: &[Capsule]) -> bool {
    caps.iter().any(|c| {
        let bb = c.bounds(0.0);
        overlap(&b.bb, &bb)
            && b.parts.iter().any(|p| {
                let mut hit = false;
                p.soup.query(&|x| overlap(x, &bb), &mut |t| hit |= c.gap(t).0 <= 0.0);
                hit || (p.soup.solid && p.soup.tris.iter().all(|t| normal(t).dot(c.a - t[0]) <= 0.0))
            })
    })
}
/// Updates area overlaps and emits enter and exit signals.
pub fn step_areas() {
    refresh();
    let areas = W.with(|w| w.areas.borrow().clone());
    let movers: Vec<(Obj, Vec<Capsule>)> = W
        .with(|w| {
            w.bodies
                .borrow()
                .iter()
                .filter(|b| b.o.class.name == N::CharacterBody3D)
                .map(|b| b.o.clone())
                .collect::<Vec<_>>()
        })
        .into_iter()
        .map(|o| {
            let c = capsules(&o, &gx(&o));
            (o, c)
        })
        .collect();
    for a in areas {
        if !a.alive() || !a.n().inside.get() {
            continue;
        }
        let s = a.ext::<AreaState>();
        let mut now = vec![];
        if a.pb(N::monitoring) {
            let mask = a.pi(N::collision_mask);
            let body = W.with(|w| w.bodies.borrow().iter().find(|b| Rc::ptr_eq(&b.o, &a)).cloned());
            if let Some(b) = body {
                for (m, c) in &movers {
                    if m.pi(N::collision_layer) & mask != 0 && touches(&b, c) {
                        now.push(m.clone());
                    }
                }
            }
        }
        let old = s.inside.replace(now.clone());
        for o in &old {
            if !now.iter().any(|n| Rc::ptr_eq(n, o)) && a.alive() {
                emit(&a, N::body_exited, &[o.into()]);
            }
        }
        for n in &now {
            if !old.iter().any(|o| Rc::ptr_eq(n, o)) && a.alive() {
                emit(&a, N::body_entered, &[n.into()]);
            }
        }
    }
}
/// Drops cached geometry for a changed shape resource.
pub fn shape_changed(s: &Obj) {
    let users: Vec<Obj> = W.with(|w| {
        w.bodies
            .borrow()
            .iter()
            .filter(|b| b.parts.iter().any(|p| p.node.po(N::shape).is_some_and(|x| Rc::ptr_eq(&x, s))))
            .map(|b| b.o.clone())
            .collect()
    });
    for u in users {
        mark(&u);
    }
}

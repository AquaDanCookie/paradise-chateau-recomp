//! Navigation meshes: polygon graph search with string pulling, and path-following agents.
use crate::names::{Name, N};
use crate::native::{gx, Handler, H};
use crate::object::*;
use crate::ops::iter;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

struct Poly {
    v: Vec<Vector3>,
    links: Vec<(usize, Vector3, Vector3)>,
    region: u64,
    layers: i64,
    link: bool,
}
/// Largest gap bridged between the borders of two regions, and largest distance from a link's end to a polygon.
const MARGIN: f32 = 0.25;
const LINK_RADIUS: f32 = 1.0;
#[derive(Default)]
struct Map {
    placed: RefCell<Vec<Transform3D>>,
    regions: RefCell<Vec<Obj>>,
    links: RefCell<Vec<Obj>>,
    polys: RefCell<Rc<Vec<Poly>>>,
    dirty: Cell<bool>,
    iteration: Cell<i64>,
}
thread_local!(static M: Map = Map::default());

pub fn handler(c: Name) -> Option<&'static Handler> {
    static R: Handler = Handler {
        enter: Some(|o| {
            M.with(|m| {
                m.regions.borrow_mut().push(o.clone());
                m.dirty.set(true);
            })
        }),
        exit: Some(|o| {
            M.with(|m| {
                m.regions.borrow_mut().retain(|r| !Rc::ptr_eq(r, o));
                m.dirty.set(true);
            })
        }),
        changed: Some(|_, n| {
            if matches!(n, N::navigation_mesh | N::enabled) {
                M.with(|m| m.dirty.set(true))
            }
        }),
        call: Some(|o, m, _| {
            Some(match m {
                N::get_rid | N::get_region_rid => RID(o.id),
                N::get_navigation_map => RID(1),
                _ => return None,
            })
        }),
        ..H
    };
    static L: Handler = Handler {
        enter: Some(|o| {
            M.with(|m| {
                m.links.borrow_mut().push(o.clone());
                m.dirty.set(true);
            })
        }),
        exit: Some(|o| {
            M.with(|m| {
                m.links.borrow_mut().retain(|r| !Rc::ptr_eq(r, o));
                m.dirty.set(true);
            })
        }),
        changed: Some(|_, _| M.with(|m| m.dirty.set(true))),
        ..H
    };
    static MESH: Handler = Handler { call: Some(mesh_call), changed: Some(|_, _| M.with(|m| m.dirty.set(true))), ..H };
    static A: Handler = Handler {
        call: Some(agent_call),
        changed: Some(|o, n| {
            if n == N::target_position {
                let s = o.ext::<Agent>();
                s.submitted.set(true);
                reset(&s);
            }
        }),
        ..H
    };
    match c {
        N::NavigationRegion3D => Some(&R),
        N::NavigationAgent3D => Some(&A),
        N::NavigationLink3D => Some(&L),
        N::NavigationMesh => Some(&MESH),
        _ => None,
    }
}

fn mesh_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::add_polygon => {
            let mut v: Vec<Variant> = iter(&o.p(N::polygons)).collect();
            v.push(a[0].clone());
            o.put(N::polygons, v.into());
            M.with(|m| m.dirty.set(true));
            Nil
        }
        N::clear_polygons => {
            o.put(N::polygons, Vec::<Variant>::new().into());
            M.with(|m| m.dirty.set(true));
            Nil
        }
        N::get_polygon_count => Int(iter(&o.p(N::polygons)).count() as i64),
        N::get_polygon => iter(&o.p(N::polygons)).nth(a[0].int() as usize)?,
        _ => return None,
    })
}

/// Rebuilds the polygon graph if any region changed. Runs once per physics step, like the original server.
pub fn sync() {
    M.with(|m| {
        let placed: Vec<Transform3D> = m.regions.borrow().iter().chain(m.links.borrow().iter()).map(gx).collect();
        if !m.dirty.replace(false) && placed == *m.placed.borrow() {
            return;
        }
        *m.placed.borrow_mut() = placed;
        let mut polys: Vec<Poly> = vec![];
        for r in m.regions.borrow().iter() {
            let Some(mesh) = r.po(N::navigation_mesh).filter(|_| r.pb(N::enabled)) else { continue };
            let t = gx(r);
            let PackedVector3Array(v) = mesh.p(N::vertices) else { continue };
            let v: Vec<Vector3> = v.borrow().iter().map(|p| t.xform(*p)).collect();
            for p in iter(&mesh.p(N::polygons)) {
                let ix: Vec<Vector3> = iter(&p).filter_map(|i| v.get(i.int() as usize).copied()).collect();
                if ix.len() >= 3 {
                    polys.push(Poly {
                        v: ix,
                        links: vec![],
                        region: r.id,
                        layers: r.pi(N::navigation_layers),
                        link: false,
                    });
                }
            }
        }
        let q = |v: Vector3| ((v.x * 100.0).floor() as i32, (v.y * 100.0).floor() as i32, (v.z * 100.0).floor() as i32);
        let mut edges: FxHashMap<_, Vec<(usize, usize)>> = Default::default();
        for (i, p) in polys.iter().enumerate() {
            for e in 0..p.v.len() {
                let (a, b) = (q(p.v[e]), q(p.v[(e + 1) % p.v.len()]));
                edges.entry(if a < b { (a, b) } else { (b, a) }).or_default().push((i, e));
            }
        }
        let mut free = vec![];
        for l in edges.values() {
            let side = |k: usize| {
                let (i, e) = l[k];
                let v = &polys[i].v;
                (i, v[e], v[(e + 1) % v.len()])
            };
            if l.len() < 2 {
                free.push(side(0));
                continue;
            }
            let ((i, a, b), (j, c, d)) = (side(0), side(1));
            polys[i].links.push((j, c, d));
            polys[j].links.push((i, a, b));
        }
        free.sort_by_key(|f| f.0);
        for (k, &(i, a, b)) in free.iter().enumerate() {
            for (n, &(j, c, d)) in free.iter().enumerate() {
                if k == n || polys[i].region == polys[j].region {
                    continue;
                }
                let e = b - a;
                let l = e.length_squared();
                let (r1, r2) = (e.dot(c - a) / l, e.dot(d - a) / l);
                if (r1 < 0.0 && r2 < 0.0) || (r1 > 1.0 && r2 > 1.0) {
                    continue;
                }
                let on = |r: f32, p: Vector3, t: f32| {
                    (
                        a + e * r.clamp(0.0, 1.0),
                        if (0.0..=1.0).contains(&r) { p } else { c + (d - c) * ((t - r1) / (r2 - r1)) },
                    )
                };
                let (s1, o1) = on(r1, c, 1.0);
                let (s2, o2) = on(r2, d, 0.0);
                if o1.distance_to(s1) > MARGIN || o2.distance_to(s2) > MARGIN {
                    continue;
                }
                polys[i].links.push((j, (s1 + o1) * 0.5, (s2 + o2) * 0.5));
            }
        }
        for l in m.links.borrow().iter().filter(|l| l.pb(N::enabled)) {
            let t = gx(l);
            let near = |p: Vector3| closest(&polys, p, -1, None).filter(|c| c.1.distance_to(p) < LINK_RADIUS);
            let (Some((i, a)), Some((j, b))) =
                (near(t.xform(l.p(N::start_position).vec3())), near(t.xform(l.p(N::end_position).vec3())))
            else {
                continue;
            };
            let n = polys.len();
            let mut out = vec![(j, b, b)];
            polys[i].links.push((n, a, a));
            if l.pb(N::bidirectional) {
                polys[j].links.push((n, b, b));
                out.push((i, a, a));
            }
            polys.push(Poly {
                v: vec![a, a, b, b],
                links: out,
                region: l.id,
                layers: l.pi(N::navigation_layers),
                link: true,
            });
        }
        *m.polys.borrow_mut() = Rc::new(polys);
        m.iteration.set(m.iteration.get() + 1);
    });
}
fn on_seg(p: Vector3, a: Vector3, b: Vector3) -> Vector3 {
    let d = b - a;
    let l = d.length_squared();
    if l < 1e-12 {
        a
    } else {
        a + d * ((p - a).dot(d) / l).clamp(0.0, 1.0)
    }
}
fn on_tri(p: Vector3, a: Vector3, b: Vector3, c: Vector3) -> Vector3 {
    let n = (b - a).cross(c - a);
    let l = n.length_squared();
    if l > 1e-14 {
        let q = p - n * ((p - a).dot(n) / l);
        if (b - a).cross(q - a).dot(n) >= 0.0
            && (c - b).cross(q - b).dot(n) >= 0.0
            && (a - c).cross(q - c).dot(n) >= 0.0
        {
            return q;
        }
    }
    [on_seg(p, a, b), on_seg(p, b, c), on_seg(p, c, a)]
        .into_iter()
        .min_by(|x, y| p.distance_squared_to(*x).total_cmp(&p.distance_squared_to(*y)))
        .unwrap()
}
fn closest_in(p: Vector3, q: &Poly) -> Vector3 {
    (2..q.v.len())
        .map(|i| on_tri(p, q.v[0], q.v[i - 1], q.v[i]))
        .min_by(|x, y| p.distance_squared_to(*x).total_cmp(&p.distance_squared_to(*y)))
        .unwrap()
}
fn closest(polys: &[Poly], p: Vector3, layers: i64, only: Option<&[bool]>) -> Option<(usize, Vector3)> {
    let mut best: Option<(usize, Vector3)> = None;
    let mut d = f32::INFINITY;
    for (i, q) in polys.iter().enumerate() {
        if q.link || q.layers & layers == 0 || only.is_some_and(|o| !o[i]) {
            continue;
        }
        let c = closest_in(p, q);
        let e = p.distance_squared_to(c);
        if e < d {
            d = e;
            best = Some((i, c));
        }
    }
    best
}
/// A polygon on the search front: how it was reached and at what cost.
#[derive(Clone)]
struct Step {
    back: usize,
    a: Vector3,
    b: Vector3,
    entry: Vector3,
    cost: f32,
    left: f32,
    open: bool,
}
const NONE: usize = usize::MAX;

/// Shortest corridor search and string pulling, following the engine's server step by step so routes match.
pub fn path(from: Vector3, to: Vector3, optimize: bool, layers: i64) -> Vec<Vector3> {
    let polys = M.with(|m| m.polys.borrow().clone());
    let (Some((begin, begin_at)), Some((mut end, mut end_at))) =
        (closest(&polys, from, layers, None), closest(&polys, to, layers, None))
    else {
        return vec![];
    };
    if begin == end {
        return vec![begin_at, end_at];
    }
    let fresh = Step { back: NONE, a: begin_at, b: begin_at, entry: begin_at, cost: f32::MAX, left: 0.0, open: false };
    let mut n = vec![fresh; polys.len()];
    n[begin].cost = 0.0;
    let mut open: Vec<usize> = vec![];
    let mut at = begin;
    let mut reachable = true;
    let mut nearest: Option<(usize, f32)> = None;
    let found = loop {
        for (j, a, b) in &polys[at].links {
            if polys[*j].layers & layers == 0 {
                continue;
            }
            let entry = on_seg(n[at].entry, *a, *b);
            let cost = n[at].entry.distance_to(entry) + n[at].cost;
            if cost < n[*j].cost {
                let open_before = n[*j].open;
                n[*j] = Step { back: at, a: *a, b: *b, entry, cost, left: entry.distance_to(end_at), open: true };
                if !open_before {
                    open.push(*j);
                }
            }
        }
        if open.is_empty() {
            // Unreachable: aim for the reached polygon nearest to the target instead.
            if !reachable {
                break false;
            }
            reachable = false;
            let Some((p, _)) = nearest.take() else { break false };
            end = p;
            end_at = closest_in(to, &polys[p]);
            let own = closest_in(to, &polys[begin]);
            if own.distance_squared_to(to) < end_at.distance_squared_to(to) {
                return vec![begin_at, own];
            }
            for s in &mut n {
                s.cost = f32::MAX;
                s.back = NONE;
            }
            n[begin].cost = 0.0;
            at = begin;
            continue;
        }
        let k = (0..open.len())
            .min_by(|x, y| {
                let (x, y) = (&n[open[*x]], &n[open[*y]]);
                (x.cost + x.left).total_cmp(&(y.cost + y.left)).then(x.left.total_cmp(&y.left))
            })
            .unwrap();
        at = open.swap_remove(k);
        n[at].open = false;
        if reachable {
            let d = n[at].entry.distance_squared_to(to);
            if nearest.is_none_or(|x| x.1 > d) {
                nearest = Some((at, d));
            }
        }
        if at == end {
            break true;
        }
    };
    if !found {
        return vec![begin_at, closest_in(to, &polys[begin])];
    }
    let mut out = if optimize {
        funnel(&n, at, begin_at, end_at)
    } else {
        let mut v = vec![end_at];
        while n[at].back != NONE {
            v.push((n[at].a + n[at].b) * 0.5);
            at = n[at].back;
        }
        v.push(begin_at);
        v
    };
    out.reverse();
    out
}
/// Signed area of the turn a, b, c seen from above.
fn turn(a: Vector3, b: Vector3, c: Vector3) -> f32 {
    (c - a).cross(b - a).y
}
/// Pulls the path tight, from the end back to the start. Points come out in that order.
fn funnel(n: &[Step], last: usize, begin_at: Vector3, end_at: Vector3) -> Vec<Vector3> {
    let mut apex = last;
    if end_at.is_equal_approx(on_seg(end_at, n[apex].a, n[apex].b)) && n[apex].back != NONE {
        apex = n[apex].back;
    }
    let mut point = end_at;
    let (mut lp, mut rp) = (apex, apex);
    let (mut l, mut r) = (point, point);
    let mut out = vec![end_at];
    let mut p = apex;
    loop {
        let (mut left, mut right) = (n[p].a, n[p].b);
        if turn(point, left, right) < 0.0 {
            std::mem::swap(&mut left, &mut right);
        }
        let mut skip = false;
        if turn(point, l, left) >= 0.0 {
            if l == point || turn(point, left, r) > 0.0 {
                lp = p;
                l = left;
            } else {
                clip(n, &mut out, apex, r, rp);
                point = r;
                (p, lp, apex) = (rp, rp, rp);
                (l, r) = (point, point);
                out.push(point);
                skip = true;
            }
        }
        if !skip && turn(point, r, right) <= 0.0 {
            if r == point || turn(point, right, l) < 0.0 {
                rp = p;
                r = right;
            } else {
                clip(n, &mut out, apex, l, lp);
                point = l;
                (p, rp, apex) = (lp, lp, lp);
                (l, r) = (point, point);
                out.push(point);
            }
        }
        if n[p].back == NONE {
            break;
        }
        p = n[p].back;
    }
    if out.last() != Some(&begin_at) {
        out.push(begin_at);
    }
    out
}
/// Adds the points where the straight run to `to` crosses polygon borders, so the path follows the floor's height.
fn clip(n: &[Step], out: &mut Vec<Vector3>, mut p: usize, to: Vector3, last: usize) {
    let from = *out.last().unwrap();
    if from.is_equal_approx(to) {
        return;
    }
    let normal = (from - to).cross(Vector3::UP);
    if normal == Vector3::ZERO {
        return;
    }
    let normal = normal.normalized();
    let d = normal.dot(from);
    while p != last {
        let (a, b) = (n[p].a, n[p].b);
        if n[p].back == NONE {
            return;
        }
        p = n[p].back;
        if a.is_equal_approx(b) {
            continue;
        }
        let den = normal.dot(a - b);
        if den.abs() <= 1e-5 {
            continue;
        }
        let t = (normal.dot(a) - d) / den;
        if !(-1e-5..=1.0 + 1e-5).contains(&t) {
            continue;
        }
        let x = a - (a - b) * t;
        if !x.is_equal_approx(to) && !x.is_equal_approx(*out.last().unwrap()) {
            out.push(x);
        }
    }
}

pub fn server(m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::map_get_closest_point => {
            let p = a[1].vec3();
            M.with(|m| closest(&m.polys.borrow(), p, -1, None)).map_or(Vector3::ZERO, |c| c.1).into()
        }
        N::map_get_path => path(a[1].vec3(), a[2].vec3(), a[3].truthy(), a.get(4).map_or(1, |v| v.int())).into(),
        N::map_get_regions => M.with(|m| m.regions.borrow().iter().map(|r| RID(r.id)).collect::<Vec<_>>()).into(),
        N::map_get_iteration_id => Int(M.with(|m| m.iteration.get())),
        N::map_force_update => {
            M.with(|m| m.dirty.set(true));
            sync();
            Nil
        }
        N::map_is_active => Bool(true),
        N::map_set_cell_size | N::map_set_cell_height | N::map_set_active | N::region_set_enabled => Nil,
        N::map_get_closest_point_owner => {
            let p = a[1].vec3();
            M.with(|m| {
                let q = m.polys.borrow();
                closest(&q, p, -1, None).map_or(RID(0), |c| RID(q[c.0].region))
            })
        }
        _ => return None,
    })
}

#[derive(Default)]
struct Agent {
    path: RefCell<Vec<Vector3>>,
    ix: Cell<usize>,
    submitted: Cell<bool>,
    reached: Cell<bool>,
    last: Cell<bool>,
    finished: Cell<bool>,
    map: Cell<i64>,
}
fn reset(s: &Agent) {
    s.path.borrow_mut().clear();
    s.ix.set(0);
    s.reached.set(false);
    s.last.set(false);
    s.finished.set(false);
}
fn update(o: &Obj) {
    let s = o.ext::<Agent>();
    let Some(p) = o.n().parent().filter(|p| p.class.n3d && p.n().inside.get()) else { return };
    if !s.submitted.get() {
        return;
    }
    let at = gx(&p).origin;
    let it = M.with(|m| m.iteration.get());
    let i = s.ix.get();
    let reload = {
        let v = s.path.borrow();
        s.map.get() != it
            || v.is_empty()
            || (i > 0 && i < v.len() && on_seg(at, v[i - 1], v[i]).distance_to(at) >= o.pf(N::path_max_distance))
    };
    let target = o.p(N::target_position).vec3();
    if reload {
        s.map.set(it);
        *s.path.borrow_mut() = path(at, target, true, o.pi(N::navigation_layers));
        s.finished.set(false);
        s.last.set(false);
        s.ix.set(0);
        emit(o, N::path_changed, &[]);
    }
    let v = s.path.borrow().clone();
    if v.is_empty() || s.finished.get() {
        return;
    }
    while !s.last.get() && at.distance_to(v[s.ix.get()]) < o.pf(N::path_desired_distance) {
        if s.ix.get() + 1 >= v.len() {
            s.last.set(true);
        } else {
            s.ix.set(s.ix.get() + 1);
        }
    }
    let near = o.pf(N::target_desired_distance);
    let arrived = at.distance_to(target) < near;
    if arrived {
        s.reached.set(true);
        emit(o, N::target_reached, &[]);
    }
    if arrived || (s.last.get() && near < v[v.len() - 1].distance_to(target)) {
        s.finished.set(true);
        s.submitted.set(false);
        emit(o, N::navigation_finished, &[]);
    }
}
fn agent_call(o: &Obj, m: Name, _: &[Variant]) -> Option<Variant> {
    let s = o.ext::<Agent>();
    let here = || o.n().parent().filter(|p| p.class.n3d).map_or(Vector3::ZERO, |p| gx(&p).origin);
    Some(match m {
        N::get_next_path_position => {
            update(o);
            let v = s.path.borrow();
            v.get(s.ix.get()).copied().unwrap_or_else(here).into()
        }
        N::is_navigation_finished => {
            update(o);
            Bool(s.finished.get())
        }
        N::is_target_reached => Bool(s.reached.get()),
        N::is_target_reachable => {
            update(o);
            Bool(
                s.path
                    .borrow()
                    .last()
                    .is_some_and(|e| e.distance_to(o.p(N::target_position).vec3()) <= o.pf(N::target_desired_distance)),
            )
        }
        N::get_final_position => {
            update(o);
            s.path.borrow().last().copied().unwrap_or_default().into()
        }
        N::distance_to_target => here().distance_to(o.p(N::target_position).vec3()).into(),
        N::get_current_navigation_path => s.path.borrow().clone().into(),
        N::get_current_navigation_path_index => Int(s.ix.get() as i64),
        N::get_navigation_map => RID(1),
        N::set_navigation_map => Nil,
        _ => return None,
    })
}

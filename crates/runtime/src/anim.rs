//! Animation playback: AnimationPlayer, AnimationTree state machines, and animated sprites.
use crate::err;
use crate::names::{name, Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::ops::iter;
use crate::scene::find_node;
use crate::tween::mix;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

pub fn handler(c: Name) -> Option<&'static Handler> {
    static P: Handler = Handler {
        call: Some(player_call),
        get: Some(player_get),
        set: Some(player_set),
        ready: Some(|o| {
            let a = o.p(N::autoplay).name();
            if !a.is_empty() && find_anim(o, a).is_some() {
                play(o, a, 1.0, false);
                started(o, &find_anim(o, a).unwrap());
            }
        }),
        process: Some(|o, d| {
            if o.p(N::callback_mode_process).int() != 0 {
                step(o, d)
            }
        }),
        physics: Some(|o, d| {
            if o.p(N::callback_mode_process).int() == 0 {
                step(o, d)
            }
        }),
        ..H
    };
    static T: Handler = Handler { get: Some(tree_get), process: Some(tree_step), ..H };
    static B: Handler = Handler { call: Some(playback_call), ..H };
    static A: Handler = Handler { call: Some(anim_call), get: Some(anim_get), ..H };
    static F: Handler = Handler { call: Some(frames_call), ..H };
    static S: Handler = Handler {
        call: Some(sprite_call),
        changed: Some(sprite_changed),
        ready: Some(|o| {
            let a = o.p(N::autoplay).name();
            if !a.is_empty() {
                sprite_call(o, N::play, &[a.into()]);
            }
        }),
        process: Some(sprite_step),
        ..H
    };
    static L: Handler = Handler {
        call: Some(|o, m, a| {
            let Dictionary(d) = o.p(N::_data) else { return None };
            let d = d.borrow();
            Some(match m {
                N::get_animation => d.get(&a[0]).cloned().unwrap_or_default(),
                N::has_animation => Bool(d.contains_key(&a[0])),
                N::get_animation_list => d.keys().cloned().collect::<Vec<_>>().into(),
                _ => return None,
            })
        }),
        ..H
    };
    Some(match c {
        N::AnimationPlayer => &P,
        N::AnimationTree => &T,
        N::AnimationNodeStateMachinePlayback => &B,
        N::Animation => &A,
        N::AnimationLibrary => &L,
        N::SpriteFrames => &F,
        N::AnimatedSprite3D | N::AnimatedSprite2D => &S,
        _ => return None,
    })
}

enum Keys {
    Value { discrete: bool, vals: Vec<Variant> },
    Bezier(Vec<[f32; 5]>),
    Method(Vec<(Name, Vec<Variant>)>),
    Vec(Vec<Variant>),
}
struct Track {
    path: Rc<str>,
    prop: Rc<str>,
    times: Vec<f32>,
    trans: Vec<f32>,
    interp: i64,
    keys: Keys,
}
#[derive(Default)]
struct Data(OnceCell<Vec<Track>>);

fn floats(v: &Variant) -> Vec<f32> {
    match v {
        PackedFloat32Array(a) => a.borrow().clone(),
        v => iter(v).map(|x| x.f32()).collect(),
    }
}
fn tracks(o: &Obj) -> Rc<Data> {
    let d = o.ext::<Data>();
    d.0.get_or_init(|| {
        let mut out = vec![];
        for i in 0.. {
            let g = |k: &str| o.stored(name(&format!("tracks/{i}/{k}")));
            let Some(ty) = g("type") else { break };
            if g("enabled").is_some_and(|e| !e.truthy()) {
                continue;
            }
            let path = g("path").unwrap_or_default().str();
            let (node, prop) = path.split_once(':').unwrap_or((&path, ""));
            let k = g("keys").unwrap_or_default();
            let field = |n: &str| match &k {
                Dictionary(d) => d.borrow().get(&Variant::from(n)).cloned().unwrap_or_default(),
                _ => Nil,
            };
            let interp = g("interp").map_or(1, |v| v.int());
            let vecs = |n: usize| -> (Vec<f32>, Vec<f32>, Vec<Variant>) {
                let f = floats(&k);
                let c = f.chunks_exact(n + 2);
                (
                    c.clone().map(|c| c[0]).collect(),
                    c.clone().map(|c| c[1]).collect(),
                    c.map(|c| {
                        if n == 3 {
                            Vector3::new(c[2], c[3], c[4]).into()
                        } else {
                            Quaternion::new(c[2], c[3], c[4], c[5]).into()
                        }
                    })
                    .collect(),
                )
            };
            let (times, trans, prop, keys) = match &*ty.str() {
                "value" => (
                    floats(&field("times")),
                    floats(&field("transitions")),
                    prop,
                    Keys::Value { discrete: field("update").int() == 1, vals: iter(&field("values")).collect() },
                ),
                "bezier" => (
                    floats(&field("times")),
                    vec![],
                    prop,
                    Keys::Bezier(
                        floats(&field("points")).chunks_exact(5).map(|c| [c[0], c[1], c[2], c[3], c[4]]).collect(),
                    ),
                ),
                "method" => (
                    floats(&field("times")),
                    vec![],
                    prop,
                    Keys::Method(
                        iter(&field("values"))
                            .map(|v| (get(&v, N::method).name(), iter(&get(&v, N::args)).collect()))
                            .collect(),
                    ),
                ),
                "position_3d" => {
                    let (t, r, v) = vecs(3);
                    (t, r, "position", Keys::Vec(v))
                }
                "rotation_3d" => {
                    let (t, r, v) = vecs(4);
                    (t, r, "quaternion", Keys::Vec(v))
                }
                "scale_3d" => {
                    let (t, r, v) = vecs(3);
                    (t, r, "scale", Keys::Vec(v))
                }
                t => {
                    err(&format!("animation track type '{t}' is not supported"));
                    continue;
                }
            };
            out.push(Track { path: node.into(), prop: prop.into(), times, trans, interp, keys });
        }
        out
    });
    d
}
fn ease(x: f64, c: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if c > 0.0 {
        if c < 1.0 {
            1.0 - (1.0 - x).powf(1.0 / c)
        } else {
            x.powf(c)
        }
    } else if c < 0.0 {
        if x < 0.5 {
            (x * 2.0).powf(-c) * 0.5
        } else {
            (1.0 - (1.0 - (x - 0.5) * 2.0).powf(-c)) * 0.5 + 0.5
        }
    } else {
        0.0
    }
}
fn length(a: &Obj) -> f64 {
    a.p(N::length).float()
}

impl Track {
    fn at(&self, t: f64) -> Option<usize> {
        let i = self.times.partition_point(|k| (*k as f64) <= t + 1e-6);
        if i == 0 {
            if self.times.is_empty() {
                None
            } else {
                Some(0)
            }
        } else {
            Some(i - 1)
        }
    }
    fn sample(&self, t: f64, looped: bool, len: f64) -> Option<Variant> {
        let i = self.at(t)?;
        let n = self.times.len();
        let vals = match &self.keys {
            Keys::Value { discrete: true, vals } => return vals.get(i).cloned(),
            Keys::Value { vals, .. } | Keys::Vec(vals) => vals,
            Keys::Bezier(k) => {
                if i + 1 >= n || t <= self.times[0] as f64 {
                    return Some(Float(k[i][0] as f64));
                }
                let (a, b) = (k[i], k[i + 1]);
                let (x0, x3) = (self.times[i] as f64, self.times[i + 1] as f64);
                let d = x3 - x0;
                let p = [
                    (0.0, a[0] as f64),
                    (a[3] as f64, (a[0] + a[4]) as f64),
                    (d + b[1] as f64, (b[0] + b[2]) as f64),
                    (d, b[0] as f64),
                ];
                let t = (t - x0) as f32;
                let bz = |u: f32, f: &dyn Fn(usize) -> f32| {
                    let v = 1.0 - u;
                    f(0) * (v * v * v) + f(1) * (v * v) * u * 3.0 + f(2) * v * (u * u) * 3.0 + f(3) * (u * u * u)
                };
                let (x, y) = (|i: usize| p[i].0 as f32, |i: usize| p[i].1 as f32);
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..10 {
                    let m = (lo + hi) / 2.0;
                    if bz(m, &x) < t {
                        lo = m
                    } else {
                        hi = m
                    }
                }
                let (a, b) = (bz(lo, &x), bz(hi, &x));
                let (c, d) = (bz(lo, &y), bz(hi, &y));
                return Some(Float((c + (d - c) * ((t - a) / (b - a))) as f64));
            }
            Keys::Method(_) => return None,
        };
        if self.interp == 0 {
            return vals.get(i).cloned();
        }
        let (t0, next, t1) = if t < self.times[0] as f64 {
            return vals.first().cloned();
        } else if i + 1 < n {
            (self.times[i] as f64, i + 1, self.times[i + 1] as f64)
        } else if looped && n > 1 && len > t {
            (self.times[i] as f64, 0, len + self.times[0] as f64)
        } else {
            return vals.get(i).cloned();
        };
        let k = if t1 > t0 { (t - t0) as f32 / (t1 - t0) as f32 } else { 0.0 } as f64;
        let tr = self.trans.get(i).copied().unwrap_or(1.0) as f64;
        let k = if tr == 1.0 { k } else { ease(k, tr) as f32 as f64 };
        if tr == 0.0 {
            return vals.get(i).cloned();
        }
        if self.interp != 2 {
            return Some(mix(&vals[i], &vals[next], k));
        }
        // Cubic: the curve also passes through the keys before and after this pair.
        let (n, m) = (n as i64, i as i64);
        let key = |k: i64| if looped { k.rem_euclid(n) } else { k.clamp(0, n - 1) };
        let time = |k: i64| {
            let laps = if looped { k.div_euclid(n) as f64 * len } else { 0.0 };
            (laps + self.times[key(k) as usize] as f64 - t0) as f32 as f64
        };
        let val = |k: i64| &vals[key(k) as usize];
        Some(cubic([val(m - 1), val(m), val(m + 1), val(m + 2)], k, [time(m - 1), time(m + 1), time(m + 2)]))
    }
}
/// Barry-Goldman interpolation between the middle two values. Times are relative to the second value.
fn cubic(v: [&Variant; 4], k: f64, [pre, to, post]: [f64; 3]) -> Variant {
    let f = |a: f64, b: f64, c: f64, d: f64| {
        let mix = |a: f64, b: f64, k: f64| a + (b - a) * k;
        let or = |n: f64, d: f64, e: f64| if d == 0.0 { e } else { n / d };
        let t = to * k;
        let x = mix(a, b, or(t - pre, -pre, 0.0));
        let y = mix(b, c, or(t, to, 0.5));
        let z = mix(c, d, or(t - to, post - to, 1.0));
        mix(mix(x, y, or(t - pre, to - pre, 0.0)), mix(y, z, or(t, post, 1.0)), or(t, to, 0.5))
    };
    let g = |a: f32, b: f32, c: f32, d: f32| f(a as f64, b as f64, c as f64, d as f64) as f32;
    match v {
        [Color(a), Color(b), Color(c), Color(d)] => {
            Color::new(g(a.r, b.r, c.r, d.r), g(a.g, b.g, c.g, d.g), g(a.b, b.b, c.b, d.b), g(a.a, b.a, c.a, d.a))
                .into()
        }
        [Vector2(a), Vector2(b), Vector2(c), Vector2(d)] => {
            Vector2::new(g(a.x, b.x, c.x, d.x), g(a.y, b.y, c.y, d.y)).into()
        }
        [Vector3(a), Vector3(b), Vector3(c), Vector3(d)] => {
            Vector3::new(g(a.x, b.x, c.x, d.x), g(a.y, b.y, c.y, d.y), g(a.z, b.z, c.z, d.z)).into()
        }
        [Float(_) | Int(_), Float(_) | Int(_), Float(_) | Int(_), Float(_) | Int(_)] => {
            Float(f(v[0].float(), v[1].float(), v[2].float(), v[3].float()))
        }
        _ => mix(v[1], v[2], k),
    }
}

#[derive(Default)]
struct Player {
    cur: Cell<Name>,
    anim: RefCell<Option<Obj>>,
    pos: Cell<f64>,
    on: Cell<bool>,
    speed: Cell<f64>,
    queue: RefCell<Vec<Name>>,
    fresh: Cell<bool>,
    cache: RefCell<Vec<(u64, usize, Option<Obj>)>>,
    last: RefCell<Vec<(usize, usize)>>,
}

fn find_anim(o: &Obj, n: Name) -> Option<Obj> {
    let (lib, a) = n.as_str().split_once('/').unwrap_or(("", n.as_str()));
    let l = o.stored(name(&format!("libraries/{lib}"))).or_else(|| match o.p(N::libraries) {
        Dictionary(d) => d.borrow().get(&Variant::from(lib)).cloned(),
        _ => None,
    })?;
    let Dictionary(d) = l.obj()?.p(N::_data) else { return None };
    let r = d.borrow().get(&Variant::from(a)).and_then(|v| v.obj().cloned());
    r
}
fn play(o: &Obj, n: Name, speed: f64, end: bool) {
    let p = o.ext::<Player>();
    let n = if n.is_empty() { p.cur.get() } else { n };
    let Some(a) = find_anim(o, n) else {
        err(&format!("no animation '{n}'"));
        return;
    };
    let same = p.cur.get() == n && p.anim.borrow().is_some();
    p.speed.set(speed);
    let len = length(&a);
    if !same || !p.on.get() && (p.pos.get() >= len && speed >= 0.0) {
        p.pos.set(if end || speed < 0.0 { len } else { 0.0 });
        p.last.borrow_mut().clear();
    }
    if end && p.pos.get() <= 0.0 {
        p.pos.set(len);
    }
    p.cur.set(n);
    *p.anim.borrow_mut() = Some(a);
    p.on.set(true);
    p.fresh.set(true);
    if !same {
        emit(o, N::current_animation_changed, &[n.as_str().into()]);
    }
    emit(o, N::animation_started, &[n.into()]);
}
fn apply(o: &Obj, a: &Obj, prev: f64, pos: f64, seek: bool) {
    let root = find_node(o, &o.stored(N::root_node).map_or("..".into(), |v| v.str())).unwrap_or_else(|| o.clone());
    let data = tracks(a);
    let p = o.ext::<Player>();
    let looped = a.pi(N::loop_mode) == 1;
    for (i, t) in data.0.get().unwrap().iter().enumerate() {
        let hit = p.cache.borrow().iter().find(|c| c.0 == a.id && c.1 == i).map(|c| c.2.clone());
        let target = match hit {
            Some(Some(n)) if n.alive() => Some(n),
            _ => {
                let n = find_node(&root, &t.path);
                if n.is_none() {
                    err(&format!("animation target '{}' not found", t.path));
                }
                p.cache.borrow_mut().push((a.id, i, n.clone()));
                n
            }
        };
        let Some(n) = target else { continue };
        match &t.keys {
            Keys::Method(m) => {
                if !seek {
                    for (k, tm) in t.times.iter().enumerate() {
                        let tm = *tm as f64;
                        if (tm > prev && tm <= pos) || (prev == 0.0 && tm == 0.0) {
                            callv(&n, m[k].0, &m[k].1);
                        }
                    }
                }
            }
            Keys::Value { discrete: true, vals } => {
                // Discrete keys fire once when crossed, so scripts can override the value afterwards.
                let Some(k) = t.at(pos) else { continue };
                let mut last = p.last.borrow_mut();
                let e = last.iter().position(|l| l.0 == i);
                if !seek && e.is_some_and(|e| last[e].1 == k) && pos >= prev {
                    continue;
                }
                match e {
                    Some(e) => last[e].1 = k,
                    None => last.push((i, k)),
                }
                drop(last);
                set_path(&n, &t.prop, vals[k].clone());
            }
            _ => {
                if let Some(v) = t.sample(pos, looped, length(a)) {
                    set_path(&n, &t.prop, v);
                }
            }
        }
    }
}
/// Moves the playhead, returning the new position and whether the end was reached.
fn advance_pos(a: &Obj, pos: f64, d: f64) -> (f64, bool, bool) {
    let len = length(a);
    let n = pos + d;
    match a.pi(N::loop_mode) {
        0 => {
            if n >= len && d >= 0.0 {
                (len, true, false)
            } else if n <= 0.0 && d < 0.0 {
                (0.0, true, false)
            } else {
                (n, false, false)
            }
        }
        _ => {
            if len > 0.0 {
                (n.rem_euclid(len), false, n >= len || n < 0.0)
            } else {
                (0.0, false, false)
            }
        }
    }
}
/// Shows the first frame of an animation that was started but not processed yet, as the engine does before
/// any seek. Without this the playhead would lose a frame.
fn started(o: &Obj, a: &Obj) {
    let p = o.ext::<Player>();
    if p.on.get() && p.fresh.replace(false) {
        apply(o, a, p.pos.get(), p.pos.get(), false);
    }
}
fn step(o: &Obj, d: f64) {
    if !o.has_ext() {
        return;
    }
    let p = o.ext::<Player>();
    if !p.on.get() || !o.pb(N::active) {
        return;
    }
    let Some(a) = p.anim.borrow().clone() else { return };
    let prev = p.pos.get();
    let d = if p.fresh.replace(false) { 0.0 } else { d * (p.speed.get() as f32 * o.pf(N::speed_scale)) as f64 };
    let (pos, done, wrapped) = advance_pos(&a, prev, d);
    p.pos.set(pos);
    let cur = p.cur.get();
    if wrapped {
        p.last.borrow_mut().clear();
    }
    apply(o, &a, if wrapped { 0.0 } else { prev }, pos, false);
    if done && o.alive() && p.on.get() && p.cur.get() == cur {
        p.on.set(false);
        let q = if p.queue.borrow().is_empty() { None } else { Some(p.queue.borrow_mut().remove(0)) };
        if let Some(q) = q {
            play(o, q, 1.0, false);
            emit(o, N::animation_changed, &[cur.into(), q.into()]);
        } else {
            emit(o, N::animation_finished, &[cur.into()]);
        }
    }
}
fn player_get(o: &Obj, n: Name) -> Option<Variant> {
    let p = o.ext::<Player>();
    Some(match n {
        N::current_animation => {
            if p.on.get() {
                p.cur.get().as_str().into()
            } else {
                "".into()
            }
        }
        N::assigned_animation => p.cur.get().as_str().into(),
        N::current_animation_position => Float(p.pos.get()),
        N::current_animation_length => Float(p.anim.borrow().as_ref().map_or(0.0, length)),
        _ => return None,
    })
}
fn player_set(o: &Obj, n: Name, v: &Variant) -> bool {
    if n == N::current_animation || n == N::assigned_animation {
        if !v.name().is_empty() {
            play(o, v.name(), 1.0, false);
        }
        return true;
    }
    false
}
fn player_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let p = o.ext::<Player>();
    let nm = || a.first().map_or(N::EMPTY, |v| v.name());
    Some(match m {
        N::play => {
            play(o, nm(), a.get(2).map_or(1.0, |v| v.float()), a.get(3).is_some_and(|v| v.truthy()));
            Nil
        }
        N::play_backwards => {
            play(o, nm(), -1.0, true);
            Nil
        }
        N::stop => {
            p.on.set(false);
            p.pos.set(0.0);
            if !a.first().is_some_and(|v| v.truthy()) {
                if let Some(x) = p.anim.borrow().clone() {
                    apply(o, &x, 0.0, 0.0, true);
                }
            }
            p.last.borrow_mut().clear();
            p.cur.set(N::EMPTY);
            *p.anim.borrow_mut() = None;
            Nil
        }
        N::pause => {
            p.on.set(false);
            Nil
        }
        N::seek => {
            let t = a[0].float();
            let x = p.anim.borrow().clone();
            if let Some(x) = x {
                started(o, &x);
                p.pos.set(t);
                p.last.borrow_mut().clear();
                if a.get(1).is_some_and(|v| v.truthy()) {
                    step(o, 0.0);
                }
            }
            Nil
        }
        N::advance => {
            let x = p.anim.borrow().clone();
            if let Some(x) = x {
                started(o, &x);
            }
            step(o, a[0].float());
            Nil
        }
        N::queue => {
            if p.on.get() {
                p.queue.borrow_mut().push(nm());
            } else {
                play(o, nm(), 1.0, false);
            }
            Nil
        }
        N::clear_queue => {
            p.queue.borrow_mut().clear();
            Nil
        }
        N::is_playing => Bool(p.on.get()),
        N::has_animation => Bool(find_anim(o, nm()).is_some()),
        N::get_animation => find_anim(o, nm()).into(),
        N::get_playing_speed => Float(if p.on.get() { p.speed.get() * o.p(N::speed_scale).float() } else { 0.0 }),
        N::get_animation_list => {
            let mut v = vec![];
            for (k, l) in o.props.borrow().iter() {
                if let (Some(p), Some(l)) = (k.as_str().strip_prefix("libraries/"), l.obj()) {
                    if let Dictionary(d) = l.p(N::_data) {
                        v.extend(d.borrow().keys().map(|n| -> Rc<str> {
                            if p.is_empty() {
                                n.str()
                            } else {
                                format!("{p}/{}", n.str()).into()
                            }
                        }));
                    }
                }
            }
            v.into()
        }
        N::has_animation_library => Bool(o.stored(name(&format!("libraries/{}", nm()))).is_some()),
        N::get_animation_library => o.stored(name(&format!("libraries/{}", nm()))).unwrap_or_default(),
        N::add_animation_library => {
            o.put(name(&format!("libraries/{}", nm())), a[1].clone());
            Int(0)
        }
        _ => return None,
    })
}
fn anim_get(o: &Obj, n: Name) -> Option<Variant> {
    (n == N::length).then(|| o.p(N::length))
}
fn anim_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let t = tracks(o);
    let t = t.0.get().unwrap();
    let i = a.first().map_or(0, |v| v.int()) as usize;
    Some(match m {
        N::get_track_count => Int(t.len() as i64),
        N::track_get_path => NodePath(format!("{}:{}", t.get(i)?.path, t.get(i)?.prop).into()),
        N::track_get_key_count => Int(t.get(i)?.times.len() as i64),
        N::track_get_key_time => Float(*t.get(i)?.times.get(a[1].int() as usize)? as f64),
        _ => return None,
    })
}

// State machine

#[derive(Default)]
struct Playback {
    tree: RefCell<Option<Obj>>,
    node: Cell<Name>,
    want: Cell<Name>,
    pos: Cell<f64>,
}
fn tree_get(o: &Obj, n: Name) -> Option<Variant> {
    if n != playback_param() {
        return None;
    }
    if let Some(v) = o.stored(n) {
        return Some(v);
    }
    let b = new_object(N::AnimationNodeStateMachinePlayback);
    *b.ext::<Playback>().tree.borrow_mut() = Some(o.clone());
    o.put(n, (&b).into());
    Some(b.into())
}
fn playback_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let b = o.ext::<Playback>();
    Some(match m {
        N::travel | N::start => {
            b.want.set(a[0].name());
            if m == N::start {
                b.node.set(N::EMPTY);
            }
            Nil
        }
        N::get_current_node => b.node.get().into(),
        N::is_playing => Bool(!b.node.get().is_empty()),
        N::stop => {
            b.node.set(N::EMPTY);
            b.want.set(N::EMPTY);
            Nil
        }
        N::get_current_play_position => Float(b.pos.get()),
        N::get_travel_path => Variant::from(Vec::<Variant>::new()),
        _ => return None,
    })
}
fn tree_step(o: &Obj, d: f64) {
    if !o.pb(N::active) {
        return;
    }
    let (Some(sm), Some(pl)) = (o.po(N::tree_root), find_node(o, &o.ps(N::anim_player))) else { return };
    let Some(b) = tree_get(o, playback_param()).and_then(|v| v.obj().cloned()) else { return };
    let b = b.ext::<Playback>();
    let mut want = b.want.replace(N::EMPTY);
    if want.is_empty() && b.node.get().is_empty() {
        // Entry: follow the transition out of "Start".
        let t: Vec<Variant> = iter(&sm.p(N::transitions)).collect();
        want = t.chunks_exact(3).find(|c| &*c[0].str() == "Start").map_or(N::EMPTY, |c| c[1].name());
    }
    let state = |n: Name| {
        sm.stored(name(&format!("states/{n}/node")))
            .and_then(|v| v.obj().map(|x| x.p(N::animation).name()))
            .and_then(|a| Some((a, find_anim(&pl, a)?)))
    };
    let mut d = d;
    if !want.is_empty() && want != b.node.get() {
        let Some((an, _)) = state(want) else {
            err(&format!("no animation state '{want}'"));
            return;
        };
        b.node.set(want);
        b.pos.set(0.0);
        d = 0.0;
        pl.ext::<Player>().last.borrow_mut().clear();
        emit(o, N::animation_started, &[an.into()]);
    }
    let Some((an, a)) = state(b.node.get()) else { return };
    let prev = b.pos.get();
    let (pos, done, wrapped) = advance_pos(&a, prev, d);
    b.pos.set(pos);
    if wrapped {
        pl.ext::<Player>().last.borrow_mut().clear();
    }
    apply(&pl, &a, if wrapped { 0.0 } else { prev }, pos, false);
    if done && prev < pos {
        emit(o, N::animation_finished, &[an.into()]);
    }
}

// Sprite frames

fn sf_anim(f: &Obj, n: Name) -> Option<Variant> {
    iter(&f.p(N::animations)).find(|a| get(a, N::name).name() == n)
}
fn frames_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let an = a.first().and_then(|n| sf_anim(o, n.name()));
    let frames = || an.as_ref().map_or(vec![], |x| iter(&get(x, N::frames)).collect::<Vec<_>>());
    Some(match m {
        N::has_animation => Bool(an.is_some()),
        N::get_frame_count => Int(frames().len() as i64),
        N::get_frame_texture => frames().get(a[1].int() as usize).map_or(Nil, |f| get(f, N::texture)),
        N::get_frame_duration => frames().get(a[1].int() as usize).map_or(Float(1.0), |f| get(f, N::duration)),
        N::get_animation_names => iter(&o.p(N::animations)).map(|x| get(&x, N::name).str()).collect::<Vec<_>>().into(),
        N::get_animation_speed => an.map_or(Float(5.0), |x| get(&x, N::speed)),
        N::get_animation_loop => Bool(an.is_some_and(|x| get(&x, N::loop_).truthy())),
        _ => return None,
    })
}
#[derive(Default)]
struct Sprite {
    on: Cell<bool>,
    speed: Cell<f64>,
    prog: Cell<f64>,
}
fn sprite_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = o.ext::<Sprite>();
    Some(match m {
        N::play => {
            let n = a.first().map_or(N::EMPTY, |v| v.name());
            if !n.is_empty() && n != o.p(N::animation).name() {
                set_native(o, N::animation, n.into());
            }
            let was = s.on.replace(true);
            s.speed.set(a.get(1).map_or(1.0, |v| v.float()));
            if !was {
                let last = count(o).saturating_sub(1) as i64;
                if o.pi(N::frame) >= last && last > 0 {
                    set_native(o, N::frame, Int(0));
                }
            }
            Nil
        }
        N::play_backwards => sprite_call(o, N::play, &[a.first().cloned().unwrap_or_default(), Float(-1.0)])?,
        N::stop => {
            s.on.set(false);
            s.prog.set(0.0);
            set_native(o, N::frame, Int(0));
            Nil
        }
        N::pause => {
            s.on.set(false);
            Nil
        }
        N::is_playing => Bool(s.on.get()),
        N::set_frame_and_progress => {
            o.put(N::frame, a[0].clone());
            s.prog.set(a[1].float());
            Nil
        }
        _ => return None,
    })
}
fn count(o: &Obj) -> usize {
    o.po(N::sprite_frames)
        .and_then(|f| sf_anim(&f, o.p(N::animation).name()))
        .map_or(0, |a| iter(&get(&a, N::frames)).count())
}
fn sprite_changed(o: &Obj, n: Name) {
    match n {
        N::animation => {
            o.put(N::frame, Int(0));
            if o.has_ext() {
                o.ext::<Sprite>().prog.set(0.0);
            }
            emit(o, N::animation_changed, &[]);
        }
        N::frame => emit(o, N::frame_changed, &[]),
        N::sprite_frames => emit(o, N::sprite_frames_changed, &[]),
        _ => {}
    }
}
fn sprite_step(o: &Obj, d: f64) {
    if !o.has_ext() {
        return;
    }
    let s = o.ext::<Sprite>();
    if !s.on.get() {
        return;
    }
    let Some(a) = o.po(N::sprite_frames).and_then(|f| sf_anim(&f, o.p(N::animation).name())) else { return };
    let frames: Vec<Variant> = iter(&get(&a, N::frames)).collect();
    if frames.is_empty() {
        return;
    }
    let rate = get(&a, N::speed).float() * o.p(N::speed_scale).float() * s.speed.get();
    if rate == 0.0 {
        return;
    }
    let mut f = o.pi(N::frame);
    let dur = frames.get(f as usize).map_or(1.0, |f| get(f, N::duration).float()).max(1e-6);
    let mut p = s.prog.get() + d * rate.abs() / dur;
    while p >= 1.0 {
        p -= 1.0;
        let next = f + if rate > 0.0 { 1 } else { -1 };
        if next < 0 || next >= frames.len() as i64 {
            if get(&a, N::loop_).truthy() {
                f = next.rem_euclid(frames.len() as i64);
                emit(o, N::animation_looped, &[]);
            } else {
                s.on.set(false);
                s.prog.set(0.0);
                emit(o, N::animation_finished, &[]);
                return;
            }
        } else {
            f = next;
        }
        set_native(o, N::frame, Int(f));
        if !s.on.get() {
            return;
        }
    }
    s.prog.set(p);
}
/// Texture currently shown by an animated sprite.
pub fn sprite_texture(o: &Obj) -> Option<Obj> {
    let a = sf_anim(&o.po(N::sprite_frames)?, o.p(N::animation).name())?;
    let f = iter(&get(&a, N::frames)).nth(o.pi(N::frame) as usize)?;
    get(&f, N::texture).obj().cloned()
}
fn playback_param() -> Name {
    thread_local!(static K: Name = name("parameters/playback"));
    K.with(|k| *k)
}

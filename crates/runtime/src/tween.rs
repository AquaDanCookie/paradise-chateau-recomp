//! Tweens and easing curves.
use crate::names::{Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::ops::add;
use crate::scene::{can_process, tree};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
#[allow(unused_imports)]
use std::string::String;

#[derive(Clone)]
enum Kind {
    Prop(Obj, std::rc::Rc<str>, Variant),
    Wait,
    Call(Variant),
    Method(Variant, Variant, Variant),
}
struct Item {
    o: Obj,
    kind: Kind,
    dur: f64,
    time: Cell<f64>,
    from: RefCell<Option<Variant>>,
    begun: Cell<bool>,
    done: Cell<bool>,
}
#[derive(Default)]
struct Tw {
    steps: RefCell<Vec<Vec<std::rc::Rc<Item>>>>,
    bind: RefCell<Option<Obj>>,
    bound: Cell<bool>,
    parallel: Cell<bool>,
    next_par: Cell<Option<bool>>,
    trans: Cell<i64>,
    ease: Cell<Option<i64>>,
    loops: Cell<i64>,
    done: Cell<bool>,
    paused: Cell<bool>,
    physics: Cell<bool>,
    unscaled: Cell<bool>,
    pause_mode: Cell<i64>,
    step: Cell<usize>,
    speed: Cell<f64>,
    started: Cell<bool>,
    total: Cell<f64>,
}
thread_local!(static ALL: RefCell<Vec<Obj>> = const { RefCell::new(vec![]) });

pub fn handler(c: Name) -> Option<&'static Handler> {
    static T: Handler = Handler { call: Some(tween_call), ..H };
    static I: Handler = Handler { call: Some(item_call), ..H };
    match c {
        N::Tween => Some(&T),
        N::Tweener => Some(&I),
        _ => None,
    }
}

pub fn curve(t: i64, e: i64, x: f64) -> f64 {
    fn bounce(x: f64) -> f64 {
        let n = 7.5625;
        if x < 1.0 / 2.75 {
            n * x * x
        } else if x < 2.0 / 2.75 {
            let x = x - 1.5 / 2.75;
            n * x * x + 0.75
        } else if x < 2.5 / 2.75 {
            let x = x - 2.25 / 2.75;
            n * x * x + 0.9375
        } else {
            let x = x - 2.625 / 2.75;
            n * x * x + 0.984375
        }
    }
    fn ein(t: i64, x: f64) -> f64 {
        match t {
            1 => 1.0 - (x * PI / 2.0).cos(),
            2 => x.powi(5),
            3 => x.powi(4),
            4 => x * x,
            5 => {
                if x == 0.0 {
                    0.0
                } else {
                    2f64.powf(10.0 * (x - 1.0)) - 0.001
                }
            }
            6 => {
                if x == 0.0 || x == 1.0 {
                    x
                } else {
                    -(2f64.powf(10.0 * (x - 1.0)) * ((x - 1.0 - 0.075) * (2.0 * PI) / 0.3).sin())
                }
            }
            7 => x * x * x,
            8 => 1.0 - (1.0 - x * x).max(0.0).sqrt(),
            9 => 1.0 - bounce(1.0 - x),
            10 => x * x * (2.70158 * x - 1.70158),
            11 => {
                1.0 - {
                    let t = 1.0 - x;
                    let s = 1.0 - t;
                    ((t * PI * (0.2 + 2.5 * t * t * t)).sin() * s.powf(2.2) + t) * (1.0 + 1.2 * s)
                }
            }
            _ => x,
        }
    }
    let out = |x: f64| 1.0 - ein(t, 1.0 - x);
    if t == 0 {
        return x;
    }
    match e {
        0 => ein(t, x),
        1 => out(x),
        2 if t == 10 => {
            let s = 1.70158 * 1.525;
            let x = x * 2.0;
            if x < 1.0 {
                0.5 * x * x * ((s + 1.0) * x - s)
            } else {
                let x = x - 2.0;
                0.5 * (x * x * ((s + 1.0) * x + s) + 2.0)
            }
        }
        2 => {
            if x < 0.5 {
                ein(t, x * 2.0) / 2.0
            } else {
                0.5 + out(x * 2.0 - 1.0) / 2.0
            }
        }
        _ => {
            if x < 0.5 {
                out(x * 2.0) / 2.0
            } else {
                0.5 + ein(t, x * 2.0 - 1.0) / 2.0
            }
        }
    }
}
/// Blends two values of the same kind. Non-numeric values switch at the end.
pub fn mix(a: &Variant, b: &Variant, t: f64) -> Variant {
    match (a, b) {
        (Int(x), Int(y)) => Int((*x as f64 + (*y - *x) as f64 * t).round() as i64),
        (Int(_) | Float(_), Int(_) | Float(_)) => Float(a.float() + (b.float() - a.float()) * t),
        (Variant::Vector2i(x), Variant::Vector2i(y)) => x.to_f().lerp(y.to_f(), t as f32).round().to_i().into(),
        (Variant::Rect2(x), Variant::Rect2(y)) => {
            Rect2 { position: x.position.lerp(y.position, t as f32), size: x.size.lerp(y.size, t as f32) }.into()
        }
        (Bool(_) | String(_) | StringName(_) | Object(_) | Nil, _) => {
            if t < 1.0 {
                a.clone()
            } else {
                b.clone()
            }
        }
        _ => crate::builtin::gf::lerp(&[a.clone(), b.clone(), Float(t)]),
    }
}

pub fn create(bind: Option<Obj>) -> Variant {
    let o = new_object(N::Tween);
    let t = o.ext::<Tw>();
    t.speed.set(1.0);
    t.loops.set(1);
    t.bound.set(bind.is_some());
    *t.bind.borrow_mut() = bind;
    ALL.with(|a| a.borrow_mut().push(o.clone()));
    o.into()
}
fn push(t: &Tw, kind: Kind, dur: f64, class: Name) -> Variant {
    let o = new_object(class);
    let it = std::rc::Rc::new(Item {
        o: o.clone(),
        kind,
        dur,
        time: Cell::new(0.0),
        from: RefCell::new(None),
        begun: Cell::new(false),
        done: Cell::new(false),
    });
    let par = t.next_par.take().unwrap_or(t.parallel.get());
    let mut s = t.steps.borrow_mut();
    if par && !s.is_empty() {
        s.last_mut().unwrap().push(it);
    } else {
        s.push(vec![it]);
    }
    o.into()
}
fn tween_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let t = o.ext::<Tw>();
    let me = || Some(Variant::from(o));
    match m {
        N::tween_property => {
            let Some(x) = a[0].obj() else {
                crate::err("tween_property on a null object");
                return Some(new_object(N::PropertyTweener).into());
            };
            return Some(push(&t, Kind::Prop(x.clone(), a[1].str(), a[2].clone()), a[3].float(), N::PropertyTweener));
        }
        N::tween_interval => return Some(push(&t, Kind::Wait, a[0].float(), N::IntervalTweener)),
        N::tween_callback => return Some(push(&t, Kind::Call(a[0].clone()), 0.0, N::CallbackTweener)),
        N::tween_method => {
            return Some(push(
                &t,
                Kind::Method(a[0].clone(), a[1].clone(), a[2].clone()),
                a[3].float(),
                N::MethodTweener,
            ))
        }
        N::set_parallel => t.parallel.set(a.first().is_none_or(|b| b.truthy())),
        N::parallel => t.next_par.set(Some(true)),
        N::chain => t.next_par.set(Some(false)),
        N::set_trans => t.trans.set(a[0].int()),
        N::set_ease => t.ease.set(Some(a[0].int())),
        N::set_loops => t.loops.set(a.first().map_or(0, |n| n.int())),
        N::set_speed_scale => t.speed.set(a[0].float()),
        N::set_ignore_time_scale => t.unscaled.set(a.first().is_none_or(|b| b.truthy())),
        N::set_process_mode => t.physics.set(a[0].int() == 0),
        N::set_pause_mode => t.pause_mode.set(a[0].int()),
        N::bind_node => {
            *t.bind.borrow_mut() = a[0].obj().cloned();
            t.bound.set(true);
        }
        N::kill => {
            t.done.set(true);
            ALL.with(|l| l.borrow_mut().retain(|x| x.id != o.id));
            return Some(Nil);
        }
        N::stop => {
            t.paused.set(true);
            t.step.set(0);
            t.started.set(false);
            return Some(Nil);
        }
        N::pause => {
            t.paused.set(true);
            return Some(Nil);
        }
        N::play => {
            t.paused.set(false);
            return Some(Nil);
        }
        N::is_valid => return Some(Bool(!t.done.get())),
        N::is_running => return Some(Bool(!t.done.get() && !t.paused.get())),
        N::get_total_elapsed_time => return Some(Float(t.total.get())),
        N::custom_step => return Some(Bool(step(o, a[0].float()))),
        _ => return None,
    }
    me()
}
fn item_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let on = |d: bool| a.first().map_or(d, |v| v.truthy());
    match m {
        N::set_trans => o.put(N::trans, a[0].clone()),
        N::set_ease => o.put(N::ease, a[0].clone()),
        N::set_delay => o.put(N::delay, a[0].clone()),
        N::from => o.put(N::from, a[0].clone()),
        N::from_current => o.put(N::from_current, Bool(true)),
        N::as_relative => o.put(N::relative, Bool(true)),
        N::set_custom_interpolator => o.put(N::interpolator, Bool(on(true))),
        _ => return None,
    }
    Some(o.into())
}

/// Advances one tween. Returns false once it has finished.
fn step(o: &Obj, delta: f64) -> bool {
    let t = o.ext::<Tw>();
    let mut left = delta * t.speed.get();
    t.total.set(t.total.get() + left);
    if t.steps.borrow().is_empty() {
        crate::err("tween started with no tweeners");
        return false;
    }
    let begin = |i: usize| {
        for x in &t.steps.borrow()[i] {
            x.time.set(0.0);
            x.begun.set(false);
            x.done.set(false);
        }
    };
    if !t.started.replace(true) {
        begin(t.step.get());
    }
    let mut guard = 0;
    loop {
        let items = t.steps.borrow()[t.step.get()].clone();
        let mut rest = left;
        let mut busy = false;
        for i in items.iter().filter(|i| !i.done.get()) {
            let r = advance(&t, i, left);
            if t.done.get() {
                return false;
            }
            match r {
                Some(r) => rest = rest.min(r),
                None => busy = true,
            }
        }
        if busy {
            return true;
        }
        left = rest.max(0.0);
        emit(o, N::step_finished, &[Int(t.step.get() as i64)]);
        if t.done.get() {
            return false;
        }
        t.step.set(t.step.get() + 1);
        if t.step.get() == t.steps.borrow().len() {
            if t.loops.get() == 1 {
                t.done.set(true);
                emit(o, N::finished, &[]);
                return false;
            }
            if t.loops.get() > 1 {
                t.loops.set(t.loops.get() - 1);
            }
            t.step.set(0);
            emit(o, N::loop_finished, &[]);
            guard += 1;
            if guard > 1000 {
                crate::err("infinite tween loop with no duration");
                t.done.set(true);
                return false;
            }
        }
        begin(t.step.get());
        if left <= 0.0 {
            return true;
        }
    }
}
/// Returns the unused time when the tweener completes, or None while it is running.
fn advance(t: &Tw, i: &Item, delta: f64) -> Option<f64> {
    i.time.set(i.time.get() + delta);
    let delay = i.o.p(N::delay).float();
    let el = i.time.get() - delay;
    let end = |r: f64| {
        i.done.set(true);
        emit(&i.o, N::finished, &[]);
        Some(r)
    };
    if el < 0.0 {
        return None;
    }
    let tr = i.o.stored(N::trans).map_or(t.trans.get(), |v| v.int());
    let es = i.o.stored(N::ease).map_or(t.ease.get().unwrap_or(2), |v| v.int());
    let k = if i.dur <= 0.0 || el >= i.dur { 1.0 } else { el / i.dur };
    match &i.kind {
        Kind::Wait => {}
        Kind::Call(c) => {
            i.done.set(true);
            callc(c, &[]);
            return Some(el);
        }
        Kind::Method(c, a, b) => {
            callc(c, &[if k >= 1.0 { b.clone() } else { mix(a, b, curve(tr, es, k)) }]);
        }
        Kind::Prop(o, p, to) => {
            if !o.alive() {
                return end(el);
            }
            if !i.begun.replace(true) {
                let cur = i.o.stored(N::from).unwrap_or_else(|| get_path(o, p));
                *i.from.borrow_mut() = Some(cur);
            }
            let from = i.from.borrow().clone().unwrap_or_default();
            let to = if i.o.pb(N::relative) { add(&from, to) } else { crate::ops::like(&from, to.clone()) };
            let to = if matches!(from, Int(_)) && matches!(to, Float(_)) { Int(to.int()) } else { to };
            set_path(o, p, if k >= 1.0 { to } else { mix(&from, &to, curve(tr, es, k)) });
        }
    }
    if k >= 1.0 {
        end(el - i.dur)
    } else {
        None
    }
}
pub fn step_all(delta: f64, physics: bool) {
    let list = ALL.with(|a| a.borrow().clone());
    let scale = tree().time_scale.get();
    for o in list {
        let t = o.ext::<Tw>();
        if t.done.get() || t.physics.get() != physics || t.paused.get() {
            continue;
        }
        let b = t.bind.borrow().clone();
        if t.bound.get() {
            match &b {
                Some(b) if b.alive() => {
                    if !b.n().inside.get() || (t.pause_mode.get() == 0 && !can_process(b)) {
                        continue;
                    }
                }
                _ => {
                    t.done.set(true);
                    continue;
                }
            }
        }
        if (t.pause_mode.get() == 1 || (b.is_none() && t.pause_mode.get() == 0)) && tree().paused.get() {
            continue;
        }
        let d = if t.unscaled.get() && scale > 0.0 { delta / scale } else { delta };
        if !step(&o, d) {
            t.done.set(true);
        }
    }
    ALL.with(|a| a.borrow_mut().retain(|o| !o.ext::<Tw>().done.get()));
}

//! Native behaviour of engine classes. Each class contributes a [`Handler`]; dispatch walks from
//! the most derived class to the base.
use crate::classdb::class;
use crate::err;
use crate::names::{name, Name, N};
use crate::object::*;
use crate::ops::{dict, iter};
use crate::resource;
use crate::scene::{self, tree};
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

pub struct Handler {
    pub call: Option<fn(&Obj, Name, &[Variant]) -> Option<Variant>>,
    pub get: Option<fn(&Obj, Name) -> Option<Variant>>,
    /// Returns true when the write was fully handled.
    pub set: Option<fn(&Obj, Name, &Variant) -> bool>,
    pub changed: Option<fn(&Obj, Name)>,
    pub enter: Option<fn(&Obj)>,
    pub exit: Option<fn(&Obj)>,
    pub ready: Option<fn(&Obj)>,
    pub process: Option<fn(&Obj, f64)>,
    pub physics: Option<fn(&Obj, f64)>,
}
pub const H: Handler = Handler {
    call: None,
    get: None,
    set: None,
    changed: None,
    enter: None,
    exit: None,
    ready: None,
    process: None,
    physics: None,
};

pub fn handler(c: Name) -> Option<&'static Handler> {
    static NODE: Handler = Handler { call: Some(scene::node_call), get: Some(node_get), set: Some(node_set), ..H };
    static N3: Handler = Handler { call: Some(call3), get: Some(get3), set: Some(set3), changed: Some(changed3), ..H };
    static TIMER: Handler = Handler {
        call: Some(timer_call),
        get: Some(timer_get),
        ready: Some(timer_ready),
        process: Some(|o, d| {
            if o.pi(N::process_callback) == 1 {
                timer_step(o, d)
            }
        }),
        physics: Some(|o, d| {
            if o.pi(N::process_callback) == 0 {
                timer_step(o, d)
            }
        }),
        ..H
    };
    static TREE: Handler = Handler { call: Some(tree_call), get: Some(tree_get), set: Some(tree_set), ..H };
    static OBJ: Handler =
        Handler { call: Some(singleton_call), get: Some(singleton_get), set: Some(singleton_set), ..H };
    static SCENE: Handler = Handler {
        call: Some(|o, m, _| {
            Some(match m {
                N::instantiate => scene::instantiate(o).into(),
                N::can_instantiate => Bool(true),
                N::get_state => Nil,
                _ => return None,
            })
        }),
        ..H
    };
    static RES: Handler = Handler { call: Some(resource_call), ..H };
    static TR: Handler = Handler {
        call: Some(|o, m, a| {
            (m == N::get_message).then(|| match o.p(N::messages) {
                Dictionary(d) => d.borrow().get(&Variant::from(&*a[0].str())).cloned().unwrap_or_else(|| "".into()),
                _ => "".into(),
            })
        }),
        ..H
    };
    static EXPR: Handler = Handler { call: Some(expression_call), ..H };
    static FILE: Handler = Handler { call: Some(crate::files::file_call), ..H };
    static DIR: Handler = Handler { call: Some(crate::files::dir_call), ..H };
    static CFG: Handler = Handler { call: Some(crate::files::config_call), ..H };
    static REGEX: Handler = Handler { call: Some(crate::files::regex_call), ..H };
    static REMATCH: Handler = Handler {
        call: Some(crate::files::match_call),
        get: Some(|o, n| match n {
            N::names => crate::files::match_call(o, N::get_names, &[]),
            N::strings => crate::files::match_call(o, N::get_strings, &[]),
            _ => None,
        }),
        ..H
    };
    static W3D: Handler = Handler {
        get: Some(|_, n| {
            Some(match n {
                N::navigation_map => RID(1),
                N::direct_space_state => native_state(),
                N::space => RID(2),
                _ => return None,
            })
        }),
        ..H
    };
    Some(match c {
        N::Node => &NODE,
        N::Node3D => &N3,
        N::Timer => &TIMER,
        N::SceneTree => &TREE,
        N::Object => &OBJ,
        N::PackedScene => &SCENE,
        N::Resource => &RES,
        N::FileAccess => &FILE,
        N::Translation => &TR,
        N::Expression => &EXPR,
        N::RandomNumberGenerator => &crate::rand::GENERATOR,
        N::DirAccess => &DIR,
        N::ConfigFile => &CFG,
        N::RegEx => &REGEX,
        N::RegExMatch => &REMATCH,
        N::World3D => &W3D,
        c => {
            return crate::tween::handler(c)
                .or_else(|| crate::anim::handler(c))
                .or_else(|| crate::physics3::handler(c))
                .or_else(|| crate::nav::handler(c))
                .or_else(|| crate::mesh::handler(c))
                .or_else(|| crate::texture::handler(c))
                .or_else(|| crate::physics2::handler(c))
                .or_else(|| crate::canvas::handler(c))
                .or_else(|| crate::control::handler(c))
                .or_else(|| crate::text::handler(c))
                .or_else(|| crate::theme::handler(c))
                .or_else(|| crate::input::handler(c))
                .or_else(|| crate::audio::handler(c))
                .or_else(|| crate::video::handler(c))
                .or_else(|| crate::camera::handler(c))
        }
    })
}
/// The two forms the scripts evaluate: a member name on the base object, and `thing.method(arguments)`.
fn expression_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::parse => {
            let t = a[0].str();
            o.put(N::text, a[0].clone());
            Int(!t.chars().all(|c| c.is_alphanumeric() || "_.,()".contains(c)) as i64)
        }
        N::execute => {
            let t = o.p(N::text).str();
            let r = match t.strip_prefix("thing.").and_then(|r| r.split_once('(')) {
                Some((f, _)) => {
                    let v: Vec<Variant> = crate::ops::iter(&a[0]).collect();
                    let f = name(f);
                    match &v[0] {
                        Variant::Object(t) => try_call(t, f, &v[1..]),
                        t => crate::builtin::call_builtin(t, f, &v[1..]),
                    }
                }
                None => a.get(1).and_then(|b| b.obj()).and_then(|b| try_get(b, name(&t))),
            };
            o.put(N::failed, Bool(r.is_none()));
            r.unwrap_or_default()
        }
        N::has_execute_failed => Bool(o.stored(N::failed).is_some_and(|f| f.truthy())),
        N::get_error_text => "invalid expression".into(),
        _ => return None,
    })
}
fn native_state() -> Variant {
    singleton(N::PhysicsDirectSpaceState3D)
}

pub fn created(_: &Obj) {}
pub fn call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    for h in &o.class.handlers {
        if let Some(f) = h.call {
            if let Some(r) = f(o, m, a) {
                return Some(r);
            }
        }
    }
    // Plain accessors for properties the class declares.
    let s = m.as_str();
    if let Some(p) = s.strip_prefix("set_").filter(|_| a.len() == 1) {
        let p = name(p);
        if o.class.props.contains_key(&p) {
            set_native(o, p, a[0].clone());
            return Some(Nil);
        }
    }
    if a.is_empty() {
        for pre in ["get_", "is_", "has_"] {
            if let Some(p) = s.strip_prefix(pre) {
                let p = name(p);
                if o.class.props.contains_key(&p) {
                    return Some(get(o, p).unwrap_or_else(|| o.p(p)));
                }
            }
        }
    }
    None
}
pub fn get(o: &Obj, n: Name) -> Option<Variant> {
    o.class.handlers.iter().find_map(|h| h.get.and_then(|f| f(o, n)))
}
pub fn set(o: &Obj, n: Name, v: &Variant) -> bool {
    o.class.handlers.iter().any(|h| h.set.is_some_and(|f| f(o, n, v)))
}
pub fn changed(o: &Obj, n: Name) {
    for h in &o.class.handlers {
        if let Some(f) = h.changed {
            f(o, n);
        }
    }
}
pub fn enter_tree(o: &Obj) {
    for h in o.class.handlers.iter().rev() {
        if let Some(f) = h.enter {
            f(o);
        }
    }
}
pub fn exit_tree(o: &Obj) {
    for h in &o.class.handlers {
        if let Some(f) = h.exit {
            f(o);
        }
    }
}
pub fn ready(o: &Obj) {
    for h in o.class.handlers.iter().rev() {
        if let Some(f) = h.ready {
            f(o);
        }
    }
}
pub fn parent_changed(o: &Obj) {
    invalidate3(o);
    crate::control::parent_changed(o);
}
pub fn children_changed(o: &Obj) {
    crate::control::children_changed(o);
}
pub fn freed(_: &Obj) {}
pub fn copied(from: &Obj, to: &Obj) {
    crate::texture::copied(from, to);
}
pub fn viewport_of(o: &Obj) -> Obj {
    let mut c = o.clone();
    loop {
        if c.is(N::Viewport) {
            return c;
        }
        match c.n().parent() {
            Some(p) => c = p,
            None => return scene::root(),
        }
    }
}

fn node_get(o: &Obj, n: Name) -> Option<Variant> {
    Some(match n {
        N::name => StringName(name(&o.n().name.borrow())),
        N::owner => o.n().owner.borrow().clone().into(),
        N::scene_file_path => o.n().scene_path.borrow().clone().into(),
        N::unique_name_in_owner => Bool(o.n().unique.get()),
        N::multiplayer => Nil,
        _ => return None,
    })
}
fn node_set(o: &Obj, n: Name, v: &Variant) -> bool {
    match n {
        N::name => scene::set_name(o, &v.str()),
        N::owner => *o.n().owner.borrow_mut() = v.obj().cloned(),
        N::unique_name_in_owner => {
            o.n().unique.set(v.truthy());
            if let Some(w) = &*o.n().owner.borrow() {
                scene::set_unique(o, w);
            }
        }
        _ => return false,
    }
    true
}

// 3D transforms

pub fn invalidate3(o: &Obj) {
    if !o.class.n3d {
        return;
    }
    if o.n().gxf.replace(None).is_none() && o.n().children.borrow().is_empty() && !o.is(N::CollisionShape3D) {
        return;
    }
    if o.is(N::CollisionObject3D) || o.is(N::CollisionShape3D) {
        crate::physics3::mark(o);
    }
    for c in o.n().children.borrow().iter() {
        if c.class.n3d {
            invalidate3(c);
        }
    }
}
pub fn global3(o: &Obj, n3d: bool) -> Transform3D {
    if !n3d {
        return Transform3D::IDENTITY;
    }
    if let Some(t) = o.n().gxf.get() {
        return t;
    }
    let t = match &*o.n().parent.borrow() {
        Some(p) if p.class.n3d && !o.pb(N::top_level) => global3(p, true).mul(&o.n().xf.get()),
        _ => o.n().xf.get(),
    };
    o.n().gxf.set(Some(t));
    t
}
pub fn gx(o: &Obj) -> Transform3D {
    global3(o, true)
}
fn parent3(o: &Obj) -> Transform3D {
    match &*o.n().parent.borrow() {
        Some(p) if p.class.n3d && !o.pb(N::top_level) => gx(p),
        _ => Transform3D::IDENTITY,
    }
}
pub fn set_local3(o: &Obj, t: Transform3D) {
    o.n().rs.set(None);
    put3(o, t);
}
fn put3(o: &Obj, t: Transform3D) {
    o.n().xf.set(t);
    invalidate3(o);
}
pub fn set_global3(o: &Obj, t: Transform3D) {
    set_local3(o, parent3(o).affine_inverse().mul(&t));
}
fn rs(o: &Obj) -> (Vector3, Vector3) {
    o.n().rs.get().unwrap_or_else(|| {
        let b = o.n().xf.get().basis;
        (b.euler(), b.scale())
    })
}
fn set_rs(o: &Obj, e: Vector3, s: Vector3) {
    let mut t = o.n().xf.get();
    t.basis = Basis::from_euler(e).scaled_local(s);
    put3(o, t);
    o.n().rs.set(Some((e, s)));
}
pub fn visible3(o: &Obj) -> bool {
    let mut c = Some(o.clone());
    while let Some(x) = c {
        if x.class.n3d && !x.pb(N::visible) {
            return false;
        }
        c = if x.class.n3d { x.n().parent() } else { None };
    }
    true
}

fn get3(o: &Obj, n: Name) -> Option<Variant> {
    let t = o.n().xf.get();
    let deg = |v: Vector3| v * (180.0 / std::f32::consts::PI);
    Some(match n {
        N::transform => t.into(),
        N::position => t.origin.into(),
        N::basis => t.basis.into(),
        N::quaternion => t.basis.to_quat().into(),
        N::rotation => rs(o).0.into(),
        N::rotation_degrees => deg(rs(o).0).into(),
        N::scale => rs(o).1.into(),
        N::global_transform => gx(o).into(),
        N::global_position => gx(o).origin.into(),
        N::global_basis => gx(o).basis.into(),
        N::global_rotation => gx(o).basis.euler().into(),
        N::global_rotation_degrees => deg(gx(o).basis.euler()).into(),
        _ => return None,
    })
}
fn set3(o: &Obj, n: Name, v: &Variant) -> bool {
    let mut t = o.n().xf.get();
    let rad = std::f32::consts::PI / 180.0;
    match n {
        N::position => {
            t.origin = v.vec3();
            put3(o, t);
        }
        N::transform => set_local3(o, v.xf3()),
        N::basis => {
            t.basis = v.basis();
            set_local3(o, t);
        }
        N::quaternion => {
            let s = rs(o).1;
            t.basis = Basis::from_quat(v.quat()).scaled_local(s);
            set_local3(o, t);
        }
        N::rotation => set_rs(o, v.vec3(), rs(o).1),
        N::rotation_degrees => set_rs(o, v.vec3() * rad, rs(o).1),
        N::scale => set_rs(o, rs(o).0, v.vec3()),
        N::global_transform => set_global3(o, v.xf3()),
        N::global_position => {
            t.origin = parent3(o).affine_inverse().xform(v.vec3());
            put3(o, t);
        }
        N::global_basis => {
            let g = gx(o);
            set_global3(o, Transform3D::new(v.basis(), g.origin));
        }
        N::global_rotation => {
            let g = gx(o);
            set_global3(o, Transform3D::new(Basis::from_euler(v.vec3()).scaled_local(g.basis.scale()), g.origin));
        }
        N::global_rotation_degrees => return set3(o, N::global_rotation, &(v.vec3() * rad).into()),
        N::visible if o.pb(N::visible) == v.truthy() => {}
        _ => return false,
    }
    true
}
fn changed3(o: &Obj, n: Name) {
    match n {
        N::visible => {
            fn go(o: &Obj) {
                emit(o, N::visibility_changed, &[]);
                for c in o.n().kids() {
                    if c.class.n3d && c.pb(N::visible) {
                        go(&c);
                    }
                }
            }
            if o.n().inside.get() {
                go(o);
            }
        }
        N::top_level => invalidate3(o),
        _ => {}
    }
}
fn call3(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let local = |r: Basis| {
        let t = o.n().xf.get();
        set_local3(o, Transform3D::new(r.mul(&t.basis), t.origin));
    };
    let ax = |x, y, z| Vector3::new(x, y, z);
    Some(match m {
        N::to_global => gx(o).xform(a[0].vec3()).into(),
        N::to_local => gx(o).affine_inverse().xform(a[0].vec3()).into(),
        N::show => {
            set_native(o, N::visible, Bool(true));
            Nil
        }
        N::hide => {
            set_native(o, N::visible, Bool(false));
            Nil
        }
        N::is_visible_in_tree => Bool(o.n().inside.get() && visible3(o)),
        N::force_update_transform => Nil,
        N::get_world_3d => {
            let w = singleton(N::World3D);
            if let Object(w) = &w {
                if w.class.name != N::World3D {
                    let n = new_object(N::World3D);
                    register_singleton(N::World3D, &n);
                    return Some(n.into());
                }
            }
            w
        }
        N::rotate => {
            local(Basis::from_axis_angle(a[0].vec3(), a[1].f32()));
            Nil
        }
        N::rotate_x => {
            local(Basis::from_axis_angle(ax(1.0, 0.0, 0.0), a[0].f32()));
            Nil
        }
        N::rotate_y => {
            local(Basis::from_axis_angle(ax(0.0, 1.0, 0.0), a[0].f32()));
            Nil
        }
        N::rotate_z => {
            local(Basis::from_axis_angle(ax(0.0, 0.0, 1.0), a[0].f32()));
            Nil
        }
        N::rotate_object_local => {
            let t = o.n().xf.get();
            set_local3(o, Transform3D::new(t.basis.mul(&Basis::from_axis_angle(a[0].vec3(), a[1].f32())), t.origin));
            Nil
        }
        N::translate => {
            let t = o.n().xf.get();
            put3(o, Transform3D::new(t.basis, t.origin + t.basis.xform(a[0].vec3())));
            Nil
        }
        N::global_translate => {
            let t = gx(o);
            set_global3(o, Transform3D::new(t.basis, t.origin + a[0].vec3()));
            Nil
        }
        N::look_at => {
            let g = gx(o);
            let s = rs(o).1;
            let l = g.looking_at(
                a[0].vec3(),
                a.get(1).map_or(Vector3::UP, |u| u.vec3()),
                a.get(2).is_some_and(|b| b.truthy()),
            );
            set_global3(o, Transform3D::new(l.basis, g.origin));
            // Putting the exact old scale back keeps rounding from adding up when this runs every frame.
            set_rs(o, rs(o).0, s);
            Nil
        }
        N::look_at_from_position => {
            let g = Transform3D::new(Basis::IDENTITY, a[0].vec3());
            let s = rs(o).1;
            let l = g.looking_at(
                a[1].vec3(),
                a.get(2).map_or(Vector3::UP, |u| u.vec3()),
                a.get(3).is_some_and(|b| b.truthy()),
            );
            set_global3(o, Transform3D::new(l.basis, g.origin));
            set_rs(o, rs(o).0, s);
            Nil
        }
        N::orthonormalize => {
            let t = o.n().xf.get();
            set_local3(o, Transform3D::new(t.basis.orthonormalized(), t.origin));
            Nil
        }
        N::set_identity => {
            set_local3(o, Transform3D::IDENTITY);
            Nil
        }
        N::set_notify_transform | N::set_notify_local_transform | N::update_gizmos | N::set_disable_scale => Nil,
        N::get_transform
        | N::get_global_transform
        | N::get_position
        | N::get_global_position
        | N::get_rotation
        | N::get_scale
        | N::get_basis
        | N::get_global_basis => get3(o, name(&m.as_str()[4..]))?,
        N::set_transform
        | N::set_global_transform
        | N::set_position
        | N::set_global_position
        | N::set_rotation
        | N::set_scale
        | N::set_basis => {
            set3(o, name(&m.as_str()[4..]), &a[0]);
            Nil
        }
        _ => return None,
    })
}

// Timers

#[derive(Default)]
struct TimerState {
    left: Cell<f64>,
    on: Cell<bool>,
}
fn timer_ready(o: &Obj) {
    if o.pb(N::autostart) {
        timer_call(o, N::start, &[]);
    }
}
fn timer_get(o: &Obj, n: Name) -> Option<Variant> {
    (n == N::time_left).then(|| Float(o.ext::<TimerState>().left.get().max(0.0)))
}
fn timer_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = o.ext::<TimerState>();
    match m {
        N::start => {
            if let Some(t) = a.first().filter(|t| t.float() > 0.0) {
                o.put(N::wait_time, Float(t.float()));
            }
            s.left.set(o.p(N::wait_time).float());
            s.on.set(true);
        }
        N::stop => {
            s.on.set(false);
            s.left.set(-1.0);
        }
        N::is_stopped => return Some(Bool(!s.on.get())),
        _ => return None,
    }
    Some(Nil)
}
fn timer_step(o: &Obj, d: f64) {
    if !o.has_ext() {
        return;
    }
    let s = o.ext::<TimerState>();
    if !s.on.get() || o.pb(N::paused) {
        return;
    }
    let l = s.left.get() - d;
    s.left.set(l);
    if l < 0.0 {
        if o.pb(N::one_shot) {
            s.on.set(false);
            s.left.set(-1.0);
        } else {
            s.left.set(l + o.p(N::wait_time).float());
        }
        emit(o, N::timeout, &[]);
    }
}

struct TreeTimer {
    o: Obj,
    always: bool,
    physics: bool,
    unscaled: bool,
}
thread_local!(static TIMERS: RefCell<Vec<TreeTimer>> = const { RefCell::new(vec![]) });
pub fn step_timers(delta: f64, physics: bool) {
    let list: Vec<usize> = TIMERS.with(|t| (0..t.borrow().len()).collect());
    let mut fire = vec![];
    let scale = tree().time_scale.get();
    TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        for i in list {
            let x = &t[i];
            if x.physics != physics || (tree().paused.get() && !x.always) {
                continue;
            }
            let l = x.o.p(N::time_left).float() - if x.unscaled && scale > 0.0 { delta / scale } else { delta };
            x.o.put(N::time_left, Float(l));
            if l <= 0.0 {
                fire.push(x.o.clone());
            }
        }
        t.retain(|x| x.o.p(N::time_left).float() > 0.0);
    });
    for o in fire {
        emit(&o, N::timeout, &[]);
    }
}

// Scene tree

fn tree_get(_: &Obj, n: Name) -> Option<Variant> {
    let t = tree();
    Some(match n {
        N::root => scene::root().into(),
        N::paused => Bool(t.paused.get()),
        N::current_scene => t.current.borrow().clone().into(),
        N::edited_scene_root => Nil,
        _ => return None,
    })
}
fn tree_set(_: &Obj, n: Name, v: &Variant) -> bool {
    match n {
        N::paused => tree().paused.set(v.truthy()),
        N::current_scene => *tree().current.borrow_mut() = v.obj().cloned(),
        _ => return false,
    }
    true
}
fn tree_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let flag = |i: usize, d: bool| a.get(i).map_or(d, |v| v.truthy());
    let group = |g: Name| -> Vec<Obj> {
        tree().nodes().iter().filter(|n| n.alive() && n.n().groups.borrow().contains(&g)).cloned().collect()
    };
    Some(match m {
        N::create_timer => {
            let t = new_object(N::SceneTreeTimer);
            t.put(N::time_left, Float(a[0].float()));
            TIMERS.with(|l| {
                l.borrow_mut().push(TreeTimer {
                    o: t.clone(),
                    always: flag(1, true),
                    physics: flag(2, false),
                    unscaled: flag(3, false),
                })
            });
            t.into()
        }
        N::get_nodes_in_group => group(a[0].name()).into_iter().map(Object).collect::<Vec<_>>().into(),
        N::get_first_node_in_group => group(a[0].name()).into_iter().next().into(),
        N::has_group => Bool(!group(a[0].name()).is_empty()),
        N::get_node_count_in_group => Int(group(a[0].name()).len() as i64),
        N::call_group => {
            for n in group(a[0].name()) {
                if has_method(&n, a[1].name()) {
                    callv(&n, a[1].name(), &a[2..]);
                }
            }
            Nil
        }
        N::get_frame => Int(tree().frames.get() as i64),
        N::quit => {
            tree().quit.set(Some(a.first().map_or(0, |c| c.int() as i32)));
            Nil
        }
        N::create_tween => crate::tween::create(None),
        N::get_root => scene::root().into(),
        N::is_paused => Bool(tree().paused.get()),
        N::reload_current_scene | N::set_auto_accept_quit => Nil,
        N::queue_delete => {
            if let Some(n) = a[0].obj() {
                scene::queue_free(n);
            }
            Nil
        }
        N::get_node_count => Int(tree().nodes().len() as i64),
        _ => {
            let _ = o;
            return None;
        }
    })
}

// Singletons

pub fn translate(v: &Variant) -> Variant {
    v.str().into()
}
thread_local!(static SETTINGS: RefCell<std::collections::HashMap<String, Variant>> = RefCell::default());
fn setting(k: &str) -> Option<Variant> {
    if let Some(v) = SETTINGS.with(|s| s.borrow().get(k).cloned()) {
        return Some(v);
    }
    Some(match k {
        "physics/3d/default_gravity" => Float(9.8),
        "physics/2d/default_gravity" => Float(980.0),
        "physics/3d/default_gravity_vector" => Vector3::new(0.0, -1.0, 0.0).into(),
        "display/window/size/viewport_width" => Int(640),
        "display/window/size/viewport_height" => Int(480),
        "application/config/name" => "Paradise Chateau".into(),
        "application/config/version" => crate::game_version().into(),
        "physics/common/physics_ticks_per_second" => Int(60),
        _ => return resource::project_setting(k),
    })
}
fn singleton_get(o: &Obj, n: Name) -> Option<Variant> {
    let s = o.stored(N::singleton_name)?.name();
    Some(match (s, n) {
        (N::Engine, N::time_scale) => Float(tree().time_scale.get()),
        (N::Engine, N::max_physics_steps_per_frame) => Int(tree().max_steps.get()),
        (N::Engine, N::physics_ticks_per_second) => Int(60),
        (N::ThemeDB, N::fallback_font) => crate::text::fallback_font().into(),
        (N::ThemeDB, N::fallback_font_size) => Int(16),
        (N::Input, N::mouse_mode) => crate::input::mouse_mode(),
        _ => return None,
    })
}
fn singleton_set(o: &Obj, n: Name, v: &Variant) -> bool {
    let Some(s) = o.stored(N::singleton_name) else { return false };
    match (s.name(), n) {
        (N::Engine, N::time_scale) => tree().time_scale.set(v.float()),
        (N::Engine, N::max_physics_steps_per_frame) => tree().max_steps.set(v.int()),
        (N::Input, N::mouse_mode) => crate::input::set_mouse_mode(v.int()),
        (N::ProjectSettings, n) => {
            SETTINGS.with(|s| s.borrow_mut().insert(n.as_str().into(), v.clone()));
        }
        _ => return false,
    }
    true
}
fn singleton_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = o.stored(N::singleton_name)?.name();
    let t = tree();
    Some(match s {
        N::Engine => match m {
            N::is_editor_hint | N::is_embedded_in_editor => Bool(false),
            N::get_physics_frames => Int(t.physics_frames.get() as i64),
            N::get_process_frames | N::get_frames_drawn => Int(t.frames.get() as i64),
            N::get_frames_per_second => Float(t.fps.get()),
            N::get_main_loop => t.obj.get()?.into(),
            N::has_singleton => Bool(has_singleton(a[0].name())),
            N::get_singleton => singleton(a[0].name()),
            N::register_singleton => {
                register_singleton(a[0].name(), a[1].obj()?);
                Nil
            }
            N::unregister_singleton => Nil,
            N::is_in_physics_frame => Bool(t.in_physics.get()),
            N::get_physics_interpolation_fraction => Float(0.0),
            N::get_version_info => dict(vec![
                ("major".into(), Int(4)),
                ("minor".into(), Int(7)),
                ("hex".into(), Int(0x040701)),
                ("string".into(), "4.7".into()),
            ]),
            _ => return None,
        },
        N::OS => match m {
            N::has_feature => {
                let f = a[0].str();
                Bool(matches!(&*f, "pc" | "release" | "template") || &*f == std::env::consts::OS)
            }
            N::is_debug_build => Bool(crate::debug_menu()),
            N::get_name => if cfg!(windows) { "Windows" } else { "Linux" }.into(),
            N::get_cmdline_args | N::get_cmdline_user_args => Vec::<Rc<str>>::new().into(),
            N::get_environment => "".into(),
            N::get_user_data_dir => crate::files::user_dir().to_string_lossy().into_owned().into(),
            N::get_locale => "en_US".into(),
            N::get_locale_language => "en".into(),
            N::shell_open => Int(0),
            N::find_keycode_from_string => Int(crate::input::keycode(&a[0].str())),
            N::get_keycode_string => crate::input::key_name(a[0].int()).into(),
            N::is_stdout_verbose => Bool(false),
            N::delay_msec => Nil,
            _ => return None,
        },
        N::Time => match m {
            N::get_ticks_msec => Int(crate::ticks_us() / 1000),
            N::get_ticks_usec => Int(crate::ticks_us()),
            N::get_unix_time_from_system => {
                Float(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64())
            }
            N::get_datetime_dict_from_system | N::get_date_dict_from_system | N::get_time_dict_from_system => {
                crate::files::datetime()
            }
            N::get_datetime_string_from_system => {
                let Dictionary(d) = crate::files::datetime() else { return None };
                let d = d.borrow();
                let g = |k: &str| d[&Variant::from(k)].int();
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                    g("year"),
                    g("month"),
                    g("day"),
                    g("hour"),
                    g("minute"),
                    g("second")
                )
                .into()
            }
            _ => return None,
        },
        N::ProjectSettings => match m {
            N::get_setting | N::get_setting_with_override | N::get => {
                setting(&a[0].str()).unwrap_or_else(|| a.get(1).cloned().unwrap_or_default())
            }
            N::has_setting => Bool(setting(&a[0].str()).is_some()),
            N::set_setting => {
                SETTINGS.with(|s| s.borrow_mut().insert(a[0].str().to_string(), a[1].clone()));
                Nil
            }
            N::globalize_path => crate::files::real_path(&a[0].str()).to_string_lossy().into_owned().into(),
            N::localize_path => a[0].clone(),
            N::get_global_class_list => Variant::from(Vec::<Variant>::new()),
            N::save => Int(0),
            N::set_initial_value | N::add_property_info | N::set_as_basic | N::set_as_internal => Nil,
            _ => return None,
        },
        N::TranslationServer => match m {
            N::get_locale | N::get_tool_locale => "en".into(),
            N::translate => translate(&a[0]),
            N::get_loaded_locales => vec![Rc::<str>::from("en")].into(),
            N::set_locale | N::add_translation => Nil,
            _ => return None,
        },
        N::ResourceLoader => match m {
            N::load | N::load_threaded_get => load_res(&a[0]),
            N::exists => Bool(resource::exists(&a[0].str())),
            N::get_resource_uid => {
                let u = resource::store(|s| s.paths.get(&*a[0].str()).cloned());
                u.map_or(Int(-1), |u| u.into())
            }
            N::list_directory => {
                crate::files::list(&a[0].str()).into_iter().map(Rc::<str>::from).collect::<Vec<_>>().into()
            }
            N::load_threaded_request => Int(0),
            N::load_threaded_get_status => Int(3),
            N::has_cached => Bool(true),
            _ => return None,
        },
        N::ResourceUID => match m {
            N::id_to_text => a[0].str().into(),
            N::text_to_id => a[0].clone(),
            N::has_id => Bool(resource::store(|s| s.uids.contains_key(&*a[0].str()))),
            N::get_id_path => resource::canonical(&a[0].str()).into(),
            _ => return None,
        },
        N::Input => crate::input::singleton(m, a)?,
        N::InputMap => crate::input::map_call(m, a)?,
        N::DisplayServer => crate::input::display(m, a)?,
        N::AudioServer => crate::audio::server(m, a)?,
        N::NavigationServer3D => crate::nav::server(m, a)?,
        N::PhysicsServer3D | N::PhysicsDirectSpaceState3D => crate::physics3::server(m, a)?,
        N::RenderingServer => match m {
            N::instance_set_ignore_culling
            | N::global_shader_parameter_set
            | N::set_default_clear_color
            | N::force_draw => Nil,
            _ => return None,
        },
        _ => return None,
    })
}
/// Signals exposed by singletons without a script class.
pub fn frame_post_draw() {
    if let Object(o) = singleton(N::RenderingServer) {
        emit(&o, N::frame_post_draw, &[]);
    }
}

pub fn call_static(c: Name, m: Name, a: &[Variant]) -> Variant {
    crate::files::statics(c, m, a)
        .or_else(|| crate::texture::statics(c, m, a))
        .or_else(|| (c == N::ClassDB && m == N::class_exists).then(|| Bool(class(a[0].name()).is_some())))
        .unwrap_or_else(|| {
            err(&format!("static {c}.{m} is not implemented"));
            Nil
        })
}
pub fn load_res(p: &Variant) -> Variant {
    resource::load(&p.str()).into()
}

fn resource_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::duplicate | N::duplicate_deep => {
            let _ = a;
            scene::duplicate_resource(o).into()
        }
        N::get_rid => RID(o.id),
        N::take_over_path | N::setup_local_to_scene | N::emit_changed | N::set_path => Nil,
        N::get_path => o.p(N::resource_path),
        _ => return None,
    })
}
pub fn keys(v: &Variant) -> Vec<Variant> {
    iter(v).collect()
}

//! Objects, script instances, signals, and dynamic property and method access.
use crate::builtin;
use crate::classdb::{class, ClassInfo};
use crate::coroutine::Wait;
use crate::names::{name, Name, N};
use crate::ops::{conv, like};
use crate::scene::NodeData;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use crate::{err, native};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

pub type Obj = Rc<Object>;
pub type Func = fn(&Obj, &[Variant]) -> Variant;

pub struct VarDef {
    pub name: &'static str,
    pub slot: usize,
    pub vt: VT,
    pub like: bool,
    pub export: bool,
    pub conv: Option<fn(Variant) -> Variant>,
    pub get: Option<fn(&Obj) -> Variant>,
    pub set: Option<fn(&Obj, Variant)>,
}
pub struct FuncDef {
    pub name: &'static str,
    pub f: Func,
    pub is_static: bool,
    pub params: &'static [(&'static str, VT)],
    pub defaults: usize,
}
pub struct ScriptDef {
    pub path: &'static str,
    pub name: &'static str,
    pub base: Option<usize>,
    pub native: &'static str,
    pub nslots: usize,
    pub vars: &'static [VarDef],
    pub funcs: &'static [FuncDef],
    pub signals: &'static [&'static str],
    pub consts: &'static [(&'static str, fn() -> Variant)],
    pub init: fn(&Obj),
    pub onready: fn(&Obj),
}
/// A script class with inherited members flattened in.
pub struct Script {
    pub idx: usize,
    pub def: ScriptDef,
    pub chain: Vec<usize>,
    pub native: &'static ClassInfo,
    pub vars: FxHashMap<Name, &'static VarDef>,
    pub funcs: FxHashMap<Name, &'static FuncDef>,
    pub consts: FxHashMap<Name, fn() -> Variant>,
    pub signals: Vec<Name>,
}

pub struct Object {
    pub id: u64,
    pub class: &'static ClassInfo,
    script: Cell<Option<&'static Script>>,
    pub slots: RefCell<Vec<Variant>>,
    pub props: RefCell<Vec<(Name, Variant)>>,
    /// Bumped whenever a native property changes, so caches can tell when they are stale.
    pub version: Cell<u32>,
    signals: RefCell<FxHashMap<Name, Vec<Conn>>>,
    live: Cell<bool>,
    blocked: Cell<bool>,
    pub node: Option<Box<NodeData>>,
    ext: RefCell<Option<Rc<dyn Any>>>,
}

#[derive(Clone)]
enum Conn {
    Call(Variant, i64),
    Wait(Rc<Wait>),
}

pub enum Callable {
    Null,
    Method(Obj, Name),
    Lambda(Obj, Rc<dyn Fn(&[Variant]) -> Variant>),
    Bind(Rc<Callable>, Vec<Variant>),
    Unbind(Rc<Callable>, usize),
    Static(usize, Name),
    Global(Name),
}

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static SCRIPTS: RefCell<Vec<&'static Script>> = const { RefCell::new(vec![]) };
    static SCRIPT_RES: RefCell<FxHashMap<usize, Obj>> = RefCell::default();
    static SINGLETONS: RefCell<FxHashMap<Name, Obj>> = RefCell::default();
    static DEFERRED: RefCell<std::collections::VecDeque<(Variant, Vec<Variant>)>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static NULL: Obj = new_object(N::RefCounted);
}

pub fn new_object(cn: Name) -> Obj {
    let c = class(cn).unwrap_or_else(|| {
        err(&format!("class {cn} is not implemented"));
        class(N::RefCounted).unwrap()
    });
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let o = Rc::new(Object {
        id,
        class: c,
        script: Cell::new(None),
        slots: Default::default(),
        props: Default::default(),
        version: Cell::new(1),
        signals: Default::default(),
        live: Cell::new(true),
        blocked: Cell::new(false),
        node: c.node.then(|| Box::new(NodeData::new(c))),
        ext: Default::default(),
    });
    native::created(&o);
    o
}
pub fn null_obj() -> Obj {
    NULL.with(|n| n.clone())
}

impl Object {
    #[inline]
    pub fn alive(&self) -> bool {
        self.live.get()
    }
    pub fn script(&self) -> Option<&'static Script> {
        self.script.get()
    }
    pub fn class_name(&self) -> Name {
        self.class.name
    }
    pub fn is(&self, n: Name) -> bool {
        self.class.is(n)
    }
    /// Reads a script member slot.
    #[inline]
    pub fn g(&self, i: usize) -> Variant {
        self.slots.borrow().get(i).cloned().unwrap_or_default()
    }
    #[inline]
    pub fn s(&self, i: usize, v: Variant) {
        let old = self.slots.borrow_mut().get_mut(i).map(|s| std::mem::replace(s, v));
        drop(old);
    }
    /// Stored native property, or its class default.
    pub fn p(&self, n: Name) -> Variant {
        if let Some(v) = self.props.borrow().iter().find(|p| p.0 == n) {
            return v.1.clone();
        }
        // Containers are shared by reference, so each read of a default gets its own.
        self.class
            .props
            .get(&n)
            .map(|p| if p.0 as u8 >= VT::Dictionary as u8 { crate::ops::dv(p.0) } else { p.1.clone() })
            .unwrap_or_default()
    }
    pub fn stored(&self, n: Name) -> Option<Variant> {
        self.props.borrow().iter().find(|p| p.0 == n).map(|p| p.1.clone())
    }
    pub fn pf(&self, n: Name) -> f32 {
        self.p(n).f32()
    }
    pub fn pi(&self, n: Name) -> i64 {
        self.p(n).int()
    }
    pub fn pb(&self, n: Name) -> bool {
        self.p(n).truthy()
    }
    pub fn po(&self, n: Name) -> Option<Obj> {
        self.p(n).obj().cloned()
    }
    pub fn ps(&self, n: Name) -> Rc<str> {
        self.p(n).str()
    }
    /// Stores a native property without side effects beyond the version bump.
    pub fn put(&self, n: Name, v: Variant) {
        self.version.set(self.version.get().wrapping_add(1));
        let mut p = self.props.borrow_mut();
        let old = match p.iter_mut().find(|p| p.0 == n) {
            Some(p) => Some(std::mem::replace(&mut p.1, v)),
            None => {
                p.push((n, v));
                None
            }
        };
        drop(p);
        drop(old);
    }
    pub fn touch(&self) {
        self.version.set(self.version.get().wrapping_add(1));
    }
    /// Class-specific native state, created on first use. Each object holds one such type.
    pub fn ext<T: Default + 'static>(&self) -> Rc<T> {
        if let Some(e) = &*self.ext.borrow() {
            return e.clone().downcast::<T>().unwrap_or_else(|_| panic!("mixed native state on {}", self.class.name));
        }
        let e = Rc::new(T::default());
        *self.ext.borrow_mut() = Some(e.clone());
        e
    }
    pub fn has_ext(&self) -> bool {
        self.ext.borrow().is_some()
    }
    pub fn n(&self) -> &NodeData {
        self.node.as_ref().expect("object is not a node")
    }
    /// Marks the object freed and releases everything it holds, which also breaks reference cycles.
    pub fn kill(&self) {
        if !self.live.replace(false) {
            return;
        }
        let s = (self.slots.take(), self.props.take(), self.signals.take(), self.ext.take());
        drop(s);
    }
    pub fn block_signals(&self, b: bool) {
        self.blocked.set(b);
    }
}

// Scripts

pub fn register(defs: Vec<ScriptDef>) {
    let mut defs: Vec<Option<ScriptDef>> = defs.into_iter().map(Some).collect();
    let mut out: Vec<Option<&'static Script>> = vec![None; defs.len()];
    fn add(i: usize, defs: &mut Vec<Option<ScriptDef>>, out: &mut Vec<Option<&'static Script>>) -> &'static Script {
        if let Some(s) = out[i] {
            return s;
        }
        let d = defs[i].take().expect("cyclic script inheritance");
        let b = d.base.map(|b| add(b, defs, out));
        let mut s = Script {
            idx: i,
            chain: vec![i],
            native: class(name(d.native)).unwrap_or_else(|| class(N::RefCounted).unwrap()),
            vars: b.map(|b| b.vars.clone()).unwrap_or_default(),
            funcs: b.map(|b| b.funcs.clone()).unwrap_or_default(),
            consts: b.map(|b| b.consts.clone()).unwrap_or_default(),
            signals: b.map(|b| b.signals.clone()).unwrap_or_default(),
            def: d,
        };
        if let Some(b) = b {
            s.chain.extend(&b.chain);
        }
        s.vars.extend(s.def.vars.iter().map(|v| (name(v.name), v)));
        s.funcs.extend(s.def.funcs.iter().map(|v| (name(v.name), v)));
        s.consts.extend(s.def.consts.iter().map(|v| (name(v.0), v.1)));
        s.signals.extend(s.def.signals.iter().map(|v| name(v)));
        let s: &'static Script = Box::leak(Box::new(s));
        out[i] = Some(s);
        s
    }
    for i in 0..defs.len() {
        add(i, &mut defs, &mut out);
    }
    SCRIPTS.with(|s| *s.borrow_mut() = out.into_iter().flatten().collect());
}
pub fn script_at(i: usize) -> &'static Script {
    SCRIPTS.with(|s| s.borrow()[i])
}
pub fn script_by_path(p: &str) -> Option<&'static Script> {
    SCRIPTS.with(|s| s.borrow().iter().find(|s| s.def.path == p).copied())
}
/// The script itself as a resource object.
pub fn script(i: usize) -> Variant {
    if let Some(o) = SCRIPT_RES.with(|s| s.borrow().get(&i).cloned()) {
        return Object(o);
    }
    let o = new_object(N::GDScript);
    o.put(N::resource_path, script_at(i).def.path.into());
    o.put(N::script_index, Int(i as i64));
    SCRIPT_RES.with(|s| s.borrow_mut().insert(i, o.clone()));
    Object(o)
}
pub fn script_of_res(o: &Obj) -> Option<&'static Script> {
    Some(script_at(o.stored(N::script_index)?.int() as usize))
}
/// Attaches a script and runs its field initializers, base class first.
pub fn attach(o: &Obj, s: &'static Script) {
    o.script.set(Some(s));
    *o.slots.borrow_mut() = vec![Nil; s.def.nslots];
    for c in s.chain.iter().rev() {
        (script_at(*c).def.init)(o);
    }
    if let Some(n) = &o.node {
        n.script_attached(s);
    }
}
pub fn new_script(i: usize, a: &[Variant]) -> Variant {
    let s = script_at(i);
    let o = new_object(s.native.name);
    attach(&o, s);
    if let Some(f) = s.funcs.get(&N::_init) {
        (f.f)(&o, a);
    }
    Object(o)
}
pub fn new_native(n: Name) -> Variant {
    Object(new_object(n))
}
pub fn native_ref(n: Name) -> Variant {
    let k = name(&format!("@{n}"));
    if let Some(o) = SINGLETONS.with(|s| s.borrow().get(&k).cloned()) {
        return Object(o);
    }
    let o = new_object(N::Script);
    o.put(N::native_class, n.into());
    SINGLETONS.with(|s| s.borrow_mut().insert(k, o.clone()));
    Object(o)
}
pub fn singleton(n: Name) -> Variant {
    if let Some(o) = SINGLETONS.with(|s| s.borrow().get(&n).cloned()) {
        return Object(o);
    }
    let o = new_object(N::Object);
    o.put(N::singleton_name, n.into());
    SINGLETONS.with(|s| s.borrow_mut().insert(n, o.clone()));
    Object(o)
}
pub fn register_singleton(n: Name, o: &Obj) {
    SINGLETONS.with(|s| s.borrow_mut().insert(n, o.clone()));
}
pub fn has_singleton(n: Name) -> bool {
    SINGLETONS.with(|s| s.borrow().contains_key(&n))
}

pub enum T {
    Any,
    B(VT),
    S(usize),
    N(Name),
}
pub fn is_t(v: &Variant, t: T) -> bool {
    match t {
        T::Any => true,
        T::B(b) => v.ty() == b,
        T::S(i) => v.obj().and_then(|o| o.script()).is_some_and(|s| s.chain.contains(&i)),
        T::N(n) => v.obj().is_some_and(|o| o.is(n)),
    }
}
pub fn as_t(v: Variant, t: T) -> Variant {
    match t {
        T::Any => v,
        T::B(b) => conv(v, b),
        t => {
            if is_t(&v, t) {
                v
            } else {
                Nil
            }
        }
    }
}
pub fn is_instance_of(v: &Variant, t: &Variant) -> bool {
    match t {
        Int(i) => v.ty() as i64 == *i,
        Object(o) => {
            if let Some(s) = script_of_res(o) {
                is_t(v, T::S(s.idx))
            } else {
                is_t(v, T::N(o.p(N::native_class).name()))
            }
        }
        _ => false,
    }
}
pub fn valid(v: &Variant) -> bool {
    v.obj().is_some()
}

// Properties

pub fn get(v: &Variant, n: Name) -> Variant {
    match v {
        Object(o) if o.alive() => gp(o, n),
        Object(_) => {
            err(&format!("read of '{n}' on a freed object"));
            Nil
        }
        Nil => {
            err(&format!("read of '{n}' on null"));
            Nil
        }
        v => builtin::get_member(v, n).unwrap_or_else(|| match v {
            Dictionary(_) => {
                err(&format!("no key '{n}' in dictionary"));
                Nil
            }
            v => Callable(Rc::new(self::Callable::Bind(Rc::new(self::Callable::Global(n)), vec![v.clone()]))),
        }),
    }
}
/// Property read on a live object, scripted or native.
pub fn gp(o: &Obj, n: Name) -> Variant {
    if let Some(v) = try_get(o, n) {
        return v;
    }
    err(&format!("no property '{n}' on {}", describe(o)));
    Nil
}
pub fn describe(o: &Obj) -> String {
    match o.script() {
        Some(s) => format!("{} ({})", s.def.path, o.class.name),
        None => o.class.name.to_string(),
    }
}
pub fn try_get(o: &Obj, n: Name) -> Option<Variant> {
    if let Some(s) = o.script() {
        if let Some(v) = s.vars.get(&n) {
            return Some(match v.get {
                Some(g) => g(o),
                None => o.g(v.slot),
            });
        }
        if let Some(c) = s.consts.get(&n) {
            return Some(c());
        }
        if s.funcs.contains_key(&n) {
            return Some(mref(o, n));
        }
        if s.signals.contains(&n) {
            return Some(Signal(o.clone(), n));
        }
    }
    if let Some(s) = (o.class.name == N::GDScript).then(|| script_of_res(o)).flatten() {
        if let Some(c) = s.consts.get(&n) {
            return Some(c());
        }
    }
    if let Some(v) = native::get(o, n) {
        return Some(v);
    }
    if let Some(v) = o.stored(n) {
        return Some(v);
    }
    if o.class.props.contains_key(&n) {
        return Some(o.p(n));
    }
    if o.class.signals.contains(&n) {
        return Some(Signal(o.clone(), n));
    }
    if o.class.methods.contains(&n) {
        return Some(mref(o, n));
    }
    if n.as_str().contains('/') {
        return Some(Nil);
    }
    // Engine singletons share one class, so any other name on them is taken to be a signal.
    if o.stored(N::singleton_name).is_some() {
        return Some(Signal(o.clone(), n));
    }
    None
}
pub fn has_property(o: &Obj, n: Name) -> bool {
    o.script().is_some_and(|s| s.vars.contains_key(&n)) || o.class.props.contains_key(&n) || o.stored(n).is_some()
}
/// Writes a property. Returns true when `t` is a value type that must be written back to its owner.
pub fn set(t: &mut Variant, n: Name, v: Variant) -> bool {
    match t {
        Object(o) if o.alive() => {
            let o = o.clone();
            sp(&o, n, v);
            false
        }
        Object(_) => {
            err(&format!("write to '{n}' on a freed object"));
            false
        }
        Nil => {
            err(&format!("write to '{n}' on null"));
            false
        }
        Dictionary(d) => {
            d.borrow_mut().insert(n.as_str().into(), v);
            false
        }
        t => {
            if builtin::set_member(t, n, &v).is_none() {
                err(&format!("no member '{n}' on {:?}", t.ty()));
            }
            true
        }
    }
}
pub fn sp(o: &Obj, n: Name, v: Variant) {
    if let Some(d) = o.script().and_then(|s| s.vars.get(&n)) {
        let v = match d.conv {
            Some(c) if !d.like => c(v),
            _ => v,
        };
        match d.set {
            Some(s) => s(o, v),
            None => {
                let v = if d.like { like(&o.g(d.slot), v) } else { v };
                o.s(d.slot, v)
            }
        }
        return;
    }
    set_native(o, n, v);
}
pub fn set_native(o: &Obj, n: Name, v: Variant) {
    if native::set(o, n, &v) {
        return;
    }
    let v = match o.class.props.get(&n) {
        Some((t, _)) if *t != VT::Nil && *t != VT::Object => conv(v, *t),
        Some(_) => v,
        None => {
            if !n.as_str().contains('/') && !o.is(N::Resource) {
                err(&format!("no property '{n}' on {}", describe(o)));
            }
            v
        }
    };
    o.put(n, v);
    native::changed(o, n);
}

// Calls

pub fn call(t: &Variant, m: Name, a: &[Variant]) -> Variant {
    match t {
        Object(o) if o.alive() => callv(o, m, a),
        Object(_) => {
            err(&format!("call to '{m}' on a freed object"));
            Nil
        }
        Nil => {
            err(&format!("call to '{m}' on null"));
            Nil
        }
        v => {
            if a.is_empty() || !matches!(v, Dictionary(_)) || !matches!(m, N::call) {
                if let Some(r) = builtin::call_builtin(v, m, a) {
                    return r;
                }
            }
            err(&format!("no method '{m}' on {:?}", v.ty()));
            Nil
        }
    }
}
pub fn callv(o: &Obj, m: Name, a: &[Variant]) -> Variant {
    try_call(o, m, a).unwrap_or_else(|| {
        err(&format!("no method '{m}' on {}", describe(o)));
        Nil
    })
}
pub fn try_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    if let Some(f) = o.script().and_then(|s| s.funcs.get(&m)) {
        return Some((f.f)(o, a));
    }
    native_call(o, m, a)
}
pub fn native_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    native::call(o, m, a).or_else(|| object_call(o, m, a))
}
pub fn native_super(o: &Obj, m: Name, a: &[Variant]) -> Variant {
    native_call(o, m, a).unwrap_or_else(|| {
        if m == N::_get_property_list {
            return Variant::from(Vec::<Variant>::new());
        }
        if !m.as_str().starts_with('_') {
            err(&format!("no native method '{m}' on {}", o.class.name));
        }
        Nil
    })
}
/// Calls a script callback if the object defines it.
pub fn hook(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let f = o.script()?.funcs.get(&m)?;
    Some((f.f)(o, a))
}
pub fn callc(f: &Variant, a: &[Variant]) -> Variant {
    match f {
        Callable(c) => c.call(a),
        v => {
            err(&format!("{:?} is not callable", v.ty()));
            Nil
        }
    }
}
pub fn has_method(o: &Obj, m: Name) -> bool {
    o.script().is_some_and(|s| s.funcs.contains_key(&m)) || o.class.methods.contains(&m)
}

fn prop_info(n: &str, t: VT, usage: i64) -> Variant {
    crate::ops::dict(vec![
        ("name".into(), n.into()),
        ("type".into(), Int(t as i64)),
        ("usage".into(), Int(usage)),
        ("class_name".into(), StringName(N::EMPTY)),
        ("hint".into(), Int(0)),
        ("hint_string".into(), "".into()),
    ])
}
fn method_info(f: &FuncDef) -> Variant {
    let args: Vec<Variant> = f.params.iter().map(|p| prop_info(p.0, p.1, 0)).collect();
    crate::ops::dict(vec![
        ("name".into(), f.name.into()),
        ("args".into(), args.into()),
        ("default_args".into(), vec![Nil; f.defaults].into()),
        ("flags".into(), Int(if f.is_static { 33 } else { 1 })),
        ("return".into(), prop_info("", VT::Nil, 0)),
    ])
}
fn object_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let nm = |i: usize| a.get(i).map_or(N::EMPTY, |v| v.name());
    Some(match m {
        N::get => {
            let p = nm(0);
            match p.as_str().split_once(':') {
                Some((h, t)) => t.split(':').fold(try_get(o, name(h)).unwrap_or_default(), |v, k| get(&v, name(k))),
                None => try_get(o, p).unwrap_or_default(),
            }
        }
        N::set => {
            sp(o, nm(0), a[1].clone());
            Nil
        }
        N::set_indexed => {
            set_path(o, &a[0].str(), a[1].clone());
            Nil
        }
        N::get_indexed => get_path(o, &a[0].str()),
        N::set_deferred => {
            defer(mref(o, N::set), a.to_vec());
            Nil
        }
        N::call => callv(o, nm(0), &a[1..]),
        N::callv => {
            let v: Vec<_> = crate::ops::iter(&a[1]).collect();
            callv(o, nm(0), &v)
        }
        N::call_deferred => {
            defer(mref(o, nm(0)), a[1..].to_vec());
            Nil
        }
        N::connect => connect(o, nm(0), a[1].clone(), a.get(2).map_or(0, |f| f.int())),
        N::disconnect => {
            disconnect(o, nm(0), &a[1]);
            Nil
        }
        N::is_connected => Bool(is_connected(o, nm(0), &a[1])),
        N::emit_signal => {
            emit(o, nm(0), &a[1..]);
            Int(0)
        }
        N::has_signal => Bool(has_signal(o, nm(0))),
        N::add_user_signal => Nil,
        N::get_signal_connection_list => connections(o, nm(0)),
        N::has_method => Bool(has_method(o, nm(0))),
        N::is_class => Bool(o.is(nm(0))),
        N::get_class => o.class.name.as_str().into(),
        N::get_script => o.script().map_or(Nil, |s| script(s.idx)),
        N::set_script => {
            if let Some(s) = a[0].obj().and_then(script_of_res) {
                attach(o, s);
            }
            Nil
        }
        N::get_instance_id => Int(o.id as i64),
        N::set_block_signals => {
            let old = o.blocked.replace(a[0].truthy());
            Bool(old)
        }
        N::is_blocking_signals => Bool(o.blocked.get()),
        N::has_meta => Bool(o.stored(name(&format!("metadata/{}", nm(0)))).is_some()),
        N::get_meta => {
            o.stored(name(&format!("metadata/{}", nm(0)))).unwrap_or_else(|| a.get(1).cloned().unwrap_or_default())
        }
        N::set_meta => {
            o.put(name(&format!("metadata/{}", nm(0))), a[1].clone());
            Nil
        }
        N::remove_meta => {
            let k = name(&format!("metadata/{}", nm(0)));
            o.props.borrow_mut().retain(|p| p.0 != k);
            Nil
        }
        N::notify_property_list_changed | N::notification | N::reference | N::unreference => Nil,
        N::free => {
            o.kill();
            Nil
        }
        N::is_queued_for_deletion => Bool(false),
        N::tr => native::translate(&a[0]),
        N::to_string => Object(o.clone()).text().into(),
        N::get_property_list => {
            let mut v: Vec<Variant> =
                o.class.order.iter().map(|n| prop_info(n.as_str(), o.class.props[n].0, 6)).collect();
            if let Some(s) = o.script() {
                for c in s.chain.iter().rev() {
                    v.extend(
                        script_at(*c)
                            .def
                            .vars
                            .iter()
                            .map(|d| prop_info(d.name, d.vt, if d.export { 4102 } else { 4096 })),
                    );
                }
            }
            v.into()
        }
        N::get_method_list => {
            let mut v: Vec<Variant> = o
                .class
                .methods
                .iter()
                .map(|m| {
                    crate::ops::dict(vec![
                        ("name".into(), m.as_str().into()),
                        ("args".into(), Variant::from(Vec::<Variant>::new())),
                        ("default_args".into(), Variant::from(Vec::<Variant>::new())),
                    ])
                })
                .collect();
            if let Some(s) = o.script() {
                v.extend(s.funcs.values().map(|f| method_info(f)));
            }
            v.into()
        }
        N::get_signal_list => {
            let mut v: Vec<Variant> = o.class.signals.iter().map(|m| prop_info(m.as_str(), VT::Nil, 0)).collect();
            if let Some(s) = o.script() {
                v.extend(s.signals.iter().map(|m| prop_info(m.as_str(), VT::Nil, 0)));
            }
            v.into()
        }
        N::get_script_method_list => {
            script_of_res(o)?.funcs.values().map(|f| method_info(f)).collect::<Vec<_>>().into()
        }
        N::get_script_property_list => {
            script_of_res(o)?.vars.values().map(|f| prop_info(f.name, f.vt, 4096)).collect::<Vec<_>>().into()
        }
        N::get_script_constant_map => {
            crate::ops::dict(script_of_res(o)?.consts.iter().map(|(k, c)| (k.as_str().into(), c())).collect())
        }
        N::get_global_name => name(script_of_res(o)?.def.name).into(),
        N::get_base_script => script_of_res(o)?.def.base.map_or(Nil, script),
        N::new => match script_of_res(o) {
            Some(s) => new_script(s.idx, a),
            None => new_native(o.p(N::native_class).name()),
        },
        _ => {
            if let Some(s) = (o.class.name == N::GDScript).then(|| script_of_res(o)).flatten() {
                if let Some(f) = s.funcs.get(&m).filter(|f| f.is_static) {
                    return Some((f.f)(&null_obj(), a));
                }
            }
            return None;
        }
    })
}
/// `a:b:c` property paths.
pub fn get_path(o: &Obj, p: &str) -> Variant {
    let mut it = p.split(':').filter(|s| !s.is_empty());
    let mut v = it.next().map_or(Nil, |h| gp(o, name(h)));
    for k in it {
        v = get(&v, name(k));
    }
    v
}
pub fn set_path(o: &Obj, p: &str, v: Variant) {
    let k: Vec<Name> = p.split(':').filter(|s| !s.is_empty()).map(name).collect();
    fn rec(t: &mut Variant, k: &[Name], v: Variant) -> bool {
        if k.len() == 1 {
            return set(t, k[0], v);
        }
        let mut c = get(t, k[0]);
        if rec(&mut c, &k[1..], v) {
            set(t, k[0], c)
        } else {
            false
        }
    }
    if !k.is_empty() {
        rec(&mut Object(o.clone()), &k, v);
    }
}

// Callables and signals

pub fn mref(o: &Obj, n: Name) -> Variant {
    Callable(Rc::new(self::Callable::Method(o.clone(), n)))
}
pub fn method_ref(v: &Variant, n: Name) -> Variant {
    match v {
        Object(o) => mref(o, n),
        v => Callable(Rc::new(self::Callable::Bind(Rc::new(self::Callable::Global(n)), vec![v.clone()]))),
    }
}
impl self::Callable {
    pub fn call(&self, a: &[Variant]) -> Variant {
        match self {
            Self::Null => {
                err("call to an empty callable");
                Nil
            }
            Self::Method(o, m) => {
                if o.alive() {
                    callv(o, *m, a)
                } else {
                    Nil
                }
            }
            Self::Lambda(o, f) => {
                if o.alive() {
                    f(a)
                } else {
                    Nil
                }
            }
            Self::Bind(c, b) => {
                let mut v = a.to_vec();
                if let Self::Global(n) = &**c {
                    return builtin::call_builtin(&b[0], *n, a).unwrap_or_default();
                }
                v.extend(b.iter().cloned());
                c.call(&v)
            }
            Self::Unbind(c, n) => c.call(&a[..a.len().saturating_sub(*n)]),
            Self::Static(c, m) => match script_at(*c).funcs.get(m) {
                Some(f) => (f.f)(&null_obj(), a),
                None => Nil,
            },
            Self::Global(n) => builtin::call_global(*n, a).unwrap_or_else(|| {
                err(&format!("function '{n}' is not callable"));
                Nil
            }),
        }
    }
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Method(o, _) | Self::Lambda(o, _) => o.alive(),
            Self::Bind(c, _) | Self::Unbind(c, _) => c.is_valid(),
            _ => true,
        }
    }
    fn base(&self) -> &Self {
        match self {
            Self::Bind(c, _) | Self::Unbind(c, _) => c.base(),
            c => c,
        }
    }
    pub fn same(&self, o: &Self) -> bool {
        match (self.base(), o.base()) {
            (Self::Null, Self::Null) => true,
            (Self::Method(a, m), Self::Method(b, n)) => Rc::ptr_eq(a, b) && m == n,
            (Self::Lambda(_, a), Self::Lambda(_, b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (Self::Static(a, m), Self::Static(b, n)) => a == b && m == n,
            (Self::Global(a), Self::Global(b)) => a == b,
            _ => false,
        }
    }
    pub fn target(&self) -> Option<Obj> {
        match self.base() {
            Self::Method(o, _) | Self::Lambda(o, _) => Some(o.clone()),
            _ => None,
        }
    }
    pub fn method(&self) -> Name {
        match self.base() {
            Self::Method(_, m) | Self::Static(_, m) | Self::Global(m) => *m,
            _ => N::EMPTY,
        }
    }
    pub fn describe(&self) -> String {
        match self.base() {
            Self::Method(o, m) => format!("{}::{m}", o.class.name),
            Self::Null => "null::null".into(),
            _ => "<lambda>".into(),
        }
    }
}
pub fn has_signal(o: &Obj, n: Name) -> bool {
    o.stored(N::singleton_name).is_some()
        || o.class.signals.contains(&n)
        || o.script().is_some_and(|s| s.signals.contains(&n))
}
pub const DEFERRED_FLAG: i64 = 1;
pub const ONE_SHOT: i64 = 4;
pub fn connect(o: &Obj, n: Name, c: Variant, flags: i64) -> Variant {
    if !has_signal(o, n) {
        err(&format!("no signal '{n}' on {}", describe(o)));
    }
    if flags & 8 == 0 && is_connected(o, n, &c) {
        err(&format!("signal '{n}' is already connected to {}", c.text()));
        return Int(31);
    }
    o.signals.borrow_mut().entry(n).or_default().push(Conn::Call(c, flags));
    Int(0)
}
pub fn wait_signal(o: &Obj, n: Name, w: Rc<Wait>) {
    o.signals.borrow_mut().entry(n).or_default().push(Conn::Wait(w));
}
pub fn is_connected(o: &Obj, n: Name, c: &Variant) -> bool {
    o.signals.borrow().get(&n).is_some_and(|v| v.iter().any(|x| matches!(x, Conn::Call(d, _) if d == c)))
}
pub fn disconnect(o: &Obj, n: Name, c: &Variant) {
    let r = {
        let mut s = o.signals.borrow_mut();
        s.get_mut(&n).and_then(|v| {
            let i = v.iter().position(|x| matches!(x, Conn::Call(d, _) if d == c))?;
            Some(v.remove(i))
        })
    };
    if r.is_none() && crate::verbose() {
        err(&format!("disconnect of '{n}' that is not connected"));
    }
}
pub fn connections(o: &Obj, n: Name) -> Variant {
    o.signals
        .borrow()
        .get(&n)
        .map_or(vec![], |v| {
            v.iter()
                .filter_map(|c| match c {
                    Conn::Call(c, f) => Some(crate::ops::dict(vec![
                        ("signal".into(), Signal(o.clone(), n)),
                        ("callable".into(), c.clone()),
                        ("flags".into(), Int(*f)),
                    ])),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .into()
}
pub fn emit(o: &Obj, n: Name, a: &[Variant]) {
    if o.blocked.get() || !o.alive() {
        return;
    }
    let conns = {
        let mut s = o.signals.borrow_mut();
        let Some(v) = s.get_mut(&n).filter(|v| !v.is_empty()) else { return };
        let c = v.clone();
        v.retain(|c| matches!(c, Conn::Call(_, f) if f & ONE_SHOT == 0));
        c
    };
    for c in conns {
        match c {
            Conn::Wait(w) => w.wake(match a.len() {
                0 => Nil,
                1 => a[0].clone(),
                _ => a.to_vec().into(),
            }),
            Conn::Call(c, f) if f & DEFERRED_FLAG != 0 => defer(c, a.to_vec()),
            Conn::Call(c, _) => {
                callc(&c, a);
            }
        }
    }
}
pub fn defer(c: Variant, a: Vec<Variant>) {
    DEFERRED.with(|d| d.borrow_mut().push_back((c, a)));
}
pub fn defer_fn(f: impl Fn() + 'static) {
    let c = self::Callable::Lambda(
        null_obj(),
        Rc::new(move |_: &[Variant]| {
            f();
            Nil
        }),
    );
    defer(Callable(Rc::new(c)), vec![]);
}
pub fn flush_deferred() {
    for _ in 0..100_000 {
        let Some((c, a)) = DEFERRED.with(|d| d.borrow_mut().pop_front()) else { return };
        callc(&c, &a);
    }
    err("deferred call queue did not settle");
}

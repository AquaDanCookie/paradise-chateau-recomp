//! Everything the recompiled scripts link against.
pub use crate::builtin::{bconst, bstatic, ctor, gf};
pub use crate::coroutine::{awaitv, spawn};
use crate::names::name;
pub use crate::names::Name;
pub use crate::native::{call_static, load_res};
pub use crate::object::{
    as_t, call, callc, callv, get, gp, is_t, mref, native_ref, native_super, new_native, new_script, null_obj, script,
    set, singleton, sp, valid, FuncDef, Obj, ScriptDef, VarDef, T,
};
pub use crate::ops::*;
pub use crate::scene::{autoload, node_at};
pub use crate::trace;
pub use crate::variant::{Variant, VT};
use std::cell::RefCell;
use std::rc::Rc;
pub use Variant::{Bool as B, Float as F, Int as I, Nil, StringName as SN};

pub struct Program {
    pub scripts: Vec<ScriptDef>,
    pub names: &'static [&'static str],
    pub strings: &'static [&'static str],
    pub autoloads: &'static [(&'static str, &'static str)],
    /// Compiled shaders by the key of their source.
    pub shaders: crate::render::shader::Compiled,
    pub statics: usize,
    pub init_statics: fn(),
}

thread_local! {
    static NAMES: std::cell::OnceCell<Vec<Name>> = const { std::cell::OnceCell::new() };
    static STRINGS: std::cell::OnceCell<Vec<Rc<str>>> = const { std::cell::OnceCell::new() };
    static STATICS: RefCell<Vec<Variant>> = const { RefCell::new(vec![]) };
}
pub fn install(p: &Program) {
    NAMES.with(|t| {
        let _ = t.set(p.names.iter().map(|s| name(s)).collect());
    });
    STRINGS.with(|t| {
        let _ = t.set(p.strings.iter().map(|s| Rc::from(*s)).collect());
    });
    STATICS.with(|t| *t.borrow_mut() = vec![Nil; p.statics]);
}
#[inline]
pub fn n(i: usize) -> Name {
    NAMES.with(|t| t.get().unwrap()[i])
}
#[inline]
pub fn st(i: usize) -> Variant {
    STRINGS.with(|t| Variant::String(t.get().unwrap()[i].clone()))
}
pub fn sg(i: usize) -> Variant {
    STATICS.with(|t| t.borrow()[i].clone())
}
pub fn ss(i: usize, v: Variant) {
    let old = STATICS.with(|t| std::mem::replace(&mut t.borrow_mut()[i], v));
    drop(old);
}
#[allow(non_snake_case)]
#[inline]
pub fn O(o: &Obj) -> Variant {
    Variant::Object(o.clone())
}
#[inline]
pub fn arg(a: &[Variant], i: usize) -> Variant {
    a.get(i).cloned().unwrap_or_default()
}
#[inline]
pub fn truthy(v: &Variant) -> bool {
    v.truthy()
}
pub fn np(v: Variant) -> Variant {
    Variant::NodePath(v.str())
}
pub fn arr(v: Vec<Variant>) -> Variant {
    v.into()
}
pub fn v2(x: &Variant, y: &Variant) -> Variant {
    crate::variant::Vector2::new(x.f32(), y.f32()).into()
}
pub fn v3(x: &Variant, y: &Variant, z: &Variant) -> Variant {
    crate::variant::Vector3::new(x.f32(), y.f32(), z.f32()).into()
}
pub fn sig(o: &Obj, n: Name) -> Variant {
    Variant::Signal(o.clone(), n)
}
pub fn smref(c: usize, n: Name) -> Variant {
    Variant::Callable(Rc::new(crate::object::Callable::Static(c, n)))
}
pub fn ufn(n: Name) -> Variant {
    Variant::Callable(Rc::new(crate::object::Callable::Global(n)))
}
pub fn lambda(o: &Obj, f: impl Fn(&[Variant]) -> Variant + 'static) -> Variant {
    Variant::Callable(Rc::new(crate::object::Callable::Lambda(o.clone(), Rc::new(f))))
}
/// A script constant, evaluated once on first use.
#[macro_export]
macro_rules! konst {
    ($n:ident, $e:expr) => {
        pub fn $n() -> Variant {
            thread_local!(static C: std::cell::RefCell<Option<Variant>> = const { std::cell::RefCell::new(None) });
            if let Some(v) = C.with(|c| c.borrow().clone()) { return v; }
            let this = &null_obj();
            let v = $e;
            C.with(|c| *c.borrow_mut() = Some(v.clone()));
            v
        }
    };
}
pub use crate::konst;

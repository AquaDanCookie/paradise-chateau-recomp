//! Node hierarchy, the scene tree, and packed scene instancing.
use crate::classdb::ClassInfo;
use crate::err;
use crate::names::{name, Name, N};
use crate::native;
use crate::object::*;
use crate::ops::iter;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::FxHashMap;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

#[derive(Default)]
pub struct NodeData {
    pub parent: RefCell<Option<Obj>>,
    pub children: RefCell<Vec<Obj>>,
    pub name: RefCell<Rc<str>>,
    pub owner: RefCell<Option<Obj>>,
    pub unique: Cell<bool>,
    uniques: RefCell<FxHashMap<Rc<str>, Obj>>,
    pub groups: RefCell<Vec<Name>>,
    pub scene_path: RefCell<Rc<str>>,
    pub inside: Cell<bool>,
    pub ready: Cell<bool>,
    pub queued: Cell<bool>,
    pub process: Cell<bool>,
    pub physics: Cell<bool>,
    pub input: Cell<bool>,
    pub unhandled: Cell<bool>,
    pub unhandled_key: Cell<bool>,
    pub place: crate::canvas::Place,
    /// 3D placement. The global transform is recomputed lazily.
    /// Euler angles and scale as last assigned, which the basis alone cannot always recover.
    pub rs: Cell<Option<(Vector3, Vector3)>>,
    pub xf: Cell<Transform3D>,
    pub gxf: Cell<Option<Transform3D>>,
}
impl NodeData {
    pub fn new(_: &ClassInfo) -> Self {
        Self::default()
    }
    pub fn script_attached(&self, s: &Script) {
        let h = |n| s.funcs.contains_key(&n);
        self.process.set(h(N::_process));
        self.physics.set(h(N::_physics_process));
        self.input.set(h(N::_input));
        self.unhandled.set(h(N::_unhandled_input));
        self.unhandled_key.set(h(N::_unhandled_key_input));
        tree().dirty.set(true);
    }
    pub fn parent(&self) -> Option<Obj> {
        self.parent.borrow().clone()
    }
    pub fn kids(&self) -> Vec<Obj> {
        self.children.borrow().clone()
    }
}

pub struct Tree {
    pub root: OnceCell<Obj>,
    pub obj: OnceCell<Obj>,
    pub paused: Cell<bool>,
    pub dirty: Cell<bool>,
    order: RefCell<Rc<Vec<Obj>>>,
    delete: RefCell<Vec<Obj>>,
    pub quit: Cell<Option<i32>>,
    /// Scaled seconds since start, as seen by shaders and animations.
    pub time: Cell<f64>,
    pub delta: Cell<f64>,
    pub physics_delta: Cell<f64>,
    pub frames: Cell<u64>,
    pub physics_frames: Cell<u64>,
    pub time_scale: Cell<f64>,
    pub in_physics: Cell<bool>,
    pub max_steps: Cell<i64>,
    pub fps: Cell<f64>,
    pub current: RefCell<Option<Obj>>,
}
thread_local!(static TREE: Tree = Tree { root: OnceCell::new(), obj: OnceCell::new(), paused: Cell::new(false), dirty: Cell::new(true), order: Default::default(), delete: Default::default(), quit: Cell::new(None), time: Cell::new(0.0), delta: Cell::new(0.0), physics_delta: Cell::new(1.0 / 60.0), frames: Cell::new(0), physics_frames: Cell::new(0), time_scale: Cell::new(1.0), in_physics: Cell::new(false), max_steps: Cell::new(8), fps: Cell::new(60.0), current: RefCell::new(None) });
/// The scene tree. It lives for the whole program on the main thread.
pub fn tree() -> &'static Tree {
    // SAFETY: the thread-local is only touched from the main thread, which never exits before the process does.
    TREE.with(|t| unsafe { &*(t as *const Tree) })
}
pub fn root() -> Obj {
    tree().root.get().expect("scene tree is not set up").clone()
}
impl Tree {
    pub fn init(&self) {
        let (r, t) = (new_object(N::Window), new_object(N::SceneTree));
        *r.n().name.borrow_mut() = "root".into();
        r.n().inside.set(true);
        r.n().ready.set(true);
        let _ = (self.root.set(r), self.obj.set(t));
    }
    /// Every node in the tree, parents before children.
    pub fn nodes(&self) -> Rc<Vec<Obj>> {
        if self.dirty.replace(false) {
            fn walk(o: &Obj, v: &mut Vec<Obj>) {
                v.push(o.clone());
                for c in o.n().children.borrow().iter() {
                    walk(c, v);
                }
            }
            let mut v = vec![];
            walk(&root(), &mut v);
            *self.order.borrow_mut() = Rc::new(v);
        }
        self.order.borrow().clone()
    }
    pub fn flush_deletes(&self) {
        loop {
            let q = self.delete.take();
            if q.is_empty() {
                return;
            }
            for o in q {
                free_node(&o);
            }
        }
    }
}

pub fn autoload(n: Name) -> Variant {
    child_named(&root(), n.as_str()).map_or(Nil, Object)
}

// Hierarchy

pub fn child_named(o: &Obj, n: &str) -> Option<Obj> {
    o.n().children.borrow().iter().find(|c| &**c.n().name.borrow() == n).cloned()
}
pub fn set_name(o: &Obj, n: &str) {
    let n: String = n.chars().filter(|c| !matches!(c, '.' | ':' | '@' | '/' | '"' | '%')).collect();
    let clash = o
        .n()
        .parent()
        .is_some_and(|p| p.n().children.borrow().iter().any(|c| !Rc::ptr_eq(c, o) && **c.n().name.borrow() == *n));
    *o.n().name.borrow_mut() = if clash { format!("{n}{}", o.id) } else { n }.into();
}
pub fn node_path(o: &Obj) -> String {
    match o.n().parent() {
        Some(p) => format!("{}/{}", node_path(&p), o.n().name.borrow()),
        None => format!("/{}", o.n().name.borrow()),
    }
}
pub fn is_ancestor(a: &Obj, o: &Obj) -> bool {
    let mut p = o.n().parent();
    while let Some(x) = p {
        if Rc::ptr_eq(&x, a) {
            return true;
        }
        p = x.n().parent();
    }
    false
}

pub fn add_child(p: &Obj, c: &Obj) {
    if c.n().parent.borrow().is_some() {
        err(&format!("add_child: '{}' already has a parent", c.n().name.borrow()));
        return;
    }
    {
        let cur = c.n().name.borrow().clone();
        let clash = p.n().children.borrow().iter().any(|x| *x.n().name.borrow() == cur);
        if cur.is_empty() || clash {
            *c.n().name.borrow_mut() = format!(
                "@{}@{}",
                if cur.is_empty() { c.class.name.as_str() } else { cur.trim_start_matches('@') },
                c.id
            )
            .into();
        }
    }
    link(p, c, None);
}
fn link(p: &Obj, c: &Obj, at: Option<usize>) {
    *c.n().parent.borrow_mut() = Some(p.clone());
    {
        let mut k = p.n().children.borrow_mut();
        let n = k.len();
        k.insert(at.unwrap_or(n).min(n), c.clone());
    }
    native::parent_changed(c);
    if p.n().inside.get() {
        tree().dirty.set(true);
        enter(c);
        if p.n().ready.get() {
            make_ready(c);
        }
    }
    native::children_changed(p);
}
fn enter(o: &Obj) {
    if o.n().inside.replace(true) {
        return;
    }
    native::enter_tree(o);
    hook(o, N::_enter_tree, &[]);
    emit(o, N::tree_entered, &[]);
    for c in o.n().kids() {
        if c.alive() {
            enter(&c);
        }
    }
}
fn make_ready(o: &Obj) {
    for c in o.n().kids() {
        if c.alive() && c.n().parent().is_some_and(|p| Rc::ptr_eq(&p, o)) {
            make_ready(&c);
        }
    }
    if o.n().ready.replace(true) || !o.alive() {
        return;
    }
    if let Some(s) = o.script() {
        for c in s.chain.iter().rev() {
            (script_at(*c).def.onready)(o);
        }
    }
    native::ready(o);
    hook(o, N::_ready, &[]);
    if o.class.control {
        crate::control::space_menu(o);
    }
    // The display settings menu replaces the game's own window and fullscreen choice.
    if o.class.control && &*o.n().name.borrow() as &str == "DisplayModeRow" {
        o.put(N::visible, false.into());
    }
    emit(o, N::ready, &[]);
}
fn exit(o: &Obj) {
    if !o.n().inside.get() {
        return;
    }
    for c in o.n().kids().iter().rev() {
        exit(c);
    }
    hook(o, N::_exit_tree, &[]);
    emit(o, N::tree_exiting, &[]);
    native::exit_tree(o);
    o.n().inside.set(false);
}
pub fn remove_child(p: &Obj, c: &Obj) {
    if !p.n().children.borrow().iter().any(|x| Rc::ptr_eq(x, c)) {
        return;
    }
    let inside = c.n().inside.get();
    exit(c);
    p.n().children.borrow_mut().retain(|x| !Rc::ptr_eq(x, c));
    *c.n().parent.borrow_mut() = None;
    tree().dirty.set(true);
    native::parent_changed(c);
    if inside {
        emit(c, N::tree_exited, &[]);
    }
    if p.alive() {
        native::children_changed(p);
    }
}
pub fn free_node(o: &Obj) {
    if !o.alive() {
        return;
    }
    if let Some(p) = o.n().parent() {
        remove_child(&p, o);
    }
    fn kill(o: &Obj) {
        for c in o.n().children.take() {
            kill(&c);
        }
        if let Some(w) = o.n().owner.take() {
            if o.n().unique.get() {
                let k = o.n().name.borrow().clone();
                w.n().uniques.borrow_mut().remove(&k);
            }
        }
        o.n().uniques.take();
        *o.n().parent.borrow_mut() = None;
        native::freed(o);
        o.kill();
    }
    kill(o);
}
pub fn queue_free(o: &Obj) {
    if !o.n().queued.replace(true) {
        tree().delete.borrow_mut().push(o.clone());
    }
}
pub fn move_child(p: &Obj, c: &Obj, to: i64) {
    {
        let mut k = p.n().children.borrow_mut();
        let Some(i) = k.iter().position(|x| Rc::ptr_eq(x, c)) else { return };
        let c = k.remove(i);
        let n = k.len() as i64;
        let t = if to < 0 { n + 1 + to } else { to }.clamp(0, n);
        k.insert(t as usize, c);
    }
    tree().dirty.set(true);
    native::children_changed(p);
}
pub fn set_unique(o: &Obj, w: &Obj) {
    let k = o.n().name.borrow().clone();
    w.n().uniques.borrow_mut().insert(k, o.clone());
}
fn unique(o: &Obj, n: &str) -> Option<Obj> {
    if let Some(x) = o.n().uniques.borrow().get(n) {
        return Some(x.clone());
    }
    let w = o.n().owner.borrow().clone()?;
    let r = w.n().uniques.borrow().get(n).cloned();
    r
}
pub fn find_node(o: &Obj, path: &str) -> Option<Obj> {
    let path = path.split(':').next().unwrap_or("");
    let (mut cur, rest) = match path.strip_prefix('/') {
        Some(r) => (root(), r.strip_prefix("root").map_or(r, |r| r.trim_start_matches('/'))),
        None => (o.clone(), path),
    };
    if path.is_empty() {
        return None;
    }
    for s in rest.split('/').filter(|s| !s.is_empty()) {
        cur = match s {
            "." => cur,
            ".." => cur.n().parent()?,
            s if s.starts_with('%') => unique(&cur, &s[1..])?,
            s => child_named(&cur, s)?,
        };
    }
    Some(cur)
}
/// `$Path` and `get_node`.
pub fn node_at(o: &Obj, p: &Variant) -> Variant {
    if o.node.is_none() {
        return crate::object::callv(o, N::get_node, &[p.clone()]);
    }
    find_node(o, &p.str()).map_or_else(
        || {
            err(&format!("node '{}' not found from {}", p.text(), node_path(o)));
            Nil
        },
        Object,
    )
}
pub fn can_process(o: &Obj) -> bool {
    let mut c = Some(o.clone());
    while let Some(x) = c {
        match x.pi(N::process_mode) {
            0 => c = x.n().parent(),
            1 => return !tree().paused.get(),
            2 => return tree().paused.get(),
            3 => return true,
            _ => return false,
        }
    }
    !tree().paused.get()
}
fn wild(p: &str, s: &str) -> bool {
    crate::builtin::call_builtin(&s.into(), N::match_, &[p.into()]).is_some_and(|v| v.truthy())
}
fn type_matches(o: &Obj, t: &str) -> bool {
    t.is_empty()
        || o.class.lineage.iter().any(|c| c.as_str() == t)
        || o.script().is_some_and(|s| s.chain.iter().any(|c| script_at(*c).def.name == t))
}
fn find(o: &Obj, pat: &str, ty: &str, rec: bool, owned: bool, first: bool, out: &mut Vec<Variant>) {
    for c in o.n().children.borrow().iter() {
        if first && !out.is_empty() {
            return;
        }
        if !(owned && c.n().owner.borrow().is_none()) && wild(pat, &c.n().name.borrow()) && type_matches(c, ty) {
            out.push(c.into());
        }
        if rec {
            find(c, pat, ty, rec, owned, first, out);
        }
    }
}
fn relative(a: &Obj, b: &Obj) -> String {
    let chain = |o: &Obj| {
        let mut v = vec![o.clone()];
        while let Some(p) = v.last().unwrap().n().parent() {
            v.push(p);
        }
        v.reverse();
        v
    };
    let (x, y) = (chain(a), chain(b));
    let k = x.iter().zip(&y).take_while(|(p, q)| Rc::ptr_eq(p, q)).count();
    let mut p: Vec<String> = vec!["..".into(); x.len() - k];
    p.extend(y[k..].iter().map(|o| o.n().name.borrow().to_string()));
    if p.is_empty() {
        ".".into()
    } else {
        p.join("/")
    }
}

pub fn node_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let d = o.n();
    let node = |i: usize| a.get(i).and_then(|v| v.obj()).cloned();
    let flag = |i: usize, def: bool| a.get(i).map_or(def, |v| v.truthy());
    Some(match m {
        N::add_child => {
            match node(0) {
                Some(c) => add_child(o, &c),
                None => err("add_child: null node"),
            }
            Nil
        }
        N::add_sibling => {
            let p = d.parent()?;
            let i = p.n().children.borrow().iter().position(|c| Rc::ptr_eq(c, o))?;
            let c = node(0)?;
            add_child(&p, &c);
            move_child(&p, &c, i as i64 + 1);
            Nil
        }
        N::remove_child => {
            if let Some(c) = node(0) {
                remove_child(o, &c);
            }
            Nil
        }
        N::reparent => {
            let (p, keep) = (node(0)?, flag(1, true));
            let g = keep && o.class.n3d;
            let t = native::global3(o, g);
            if let Some(q) = d.parent() {
                remove_child(&q, o);
            }
            add_child(&p, o);
            if g {
                native::set_global3(o, t);
            }
            Nil
        }
        N::move_child => {
            if let Some(c) = node(0) {
                move_child(o, &c, a[1].int());
            }
            Nil
        }
        N::get_child => {
            let k = d.children.borrow();
            let i = a[0].int();
            let i = if i < 0 { i + k.len() as i64 } else { i };
            match k.get(i as usize) {
                Some(c) => c.into(),
                None => {
                    err("get_child: index out of range");
                    Nil
                }
            }
        }
        N::get_child_count => Int(d.children.borrow().len() as i64),
        N::get_children => d.children.borrow().iter().map(|c| c.into()).collect::<Vec<Variant>>().into(),
        N::get_parent => d.parent().into(),
        N::get_parent_node_3d => d.parent().filter(|p| p.class.n3d).into(),
        N::get_parent_control => d.parent().filter(|p| p.class.control).into(),
        N::get_index => Int(d
            .parent()
            .and_then(|p| p.n().children.borrow().iter().position(|c| Rc::ptr_eq(c, o)))
            .map_or(-1, |i| i as i64)),
        N::get_node => node_at(o, &a[0]),
        N::get_node_or_null => find_node(o, &a[0].str()).into(),
        N::has_node => Bool(find_node(o, &a[0].str()).is_some()),
        N::find_child => {
            let mut v = vec![];
            find(o, &a[0].str(), "", flag(1, true), flag(2, true), true, &mut v);
            v.into_iter().next().unwrap_or_default()
        }
        N::find_children => {
            let mut v = vec![];
            find(o, &a[0].str(), &a.get(1).map_or("".into(), |t| t.str()), flag(2, true), flag(3, true), false, &mut v);
            v.into()
        }
        N::find_parent => {
            let mut p = d.parent();
            while let Some(x) = &p {
                if wild(&a[0].str(), &x.n().name.borrow()) {
                    break;
                }
                p = x.n().parent();
            }
            p.into()
        }
        N::get_path => NodePath(node_path(o).into()),
        N::get_path_to => NodePath(relative(o, &node(0)?).into()),
        N::is_ancestor_of => Bool(node(0).is_some_and(|c| is_ancestor(o, &c))),
        N::is_inside_tree => Bool(d.inside.get()),
        N::is_node_ready => Bool(d.ready.get()),
        N::request_ready => {
            d.ready.set(false);
            Nil
        }
        N::get_tree => {
            if d.inside.get() {
                tree().obj.get().into_iter().next().map_or(Nil, |t| t.into())
            } else {
                Nil
            }
        }
        N::queue_free => {
            queue_free(o);
            Nil
        }
        N::free => {
            free_node(o);
            Nil
        }
        N::is_queued_for_deletion => Bool(d.queued.get()),
        N::add_to_group => {
            let g = a[0].name();
            if !d.groups.borrow().contains(&g) {
                d.groups.borrow_mut().push(g);
            }
            Nil
        }
        N::remove_from_group => {
            let g = a[0].name();
            d.groups.borrow_mut().retain(|x| *x != g);
            Nil
        }
        N::is_in_group => Bool(d.groups.borrow().contains(&a[0].name())),
        N::get_groups => d.groups.borrow().iter().map(|g| (*g).into()).collect::<Vec<Variant>>().into(),
        N::set_process => {
            d.process.set(a[0].truthy());
            Nil
        }
        N::set_physics_process => {
            d.physics.set(a[0].truthy());
            Nil
        }
        N::set_process_input => {
            d.input.set(a[0].truthy());
            Nil
        }
        N::set_process_unhandled_input => {
            d.unhandled.set(a[0].truthy());
            Nil
        }
        N::set_process_unhandled_key_input => {
            d.unhandled_key.set(a[0].truthy());
            Nil
        }
        N::is_processing => Bool(d.process.get()),
        N::is_physics_processing => Bool(d.physics.get()),
        N::is_processing_input => Bool(d.input.get()),
        N::is_processing_unhandled_input => Bool(d.unhandled.get()),
        N::can_process => Bool(can_process(o)),
        N::set_process_internal | N::set_editable_instance | N::update_configuration_warnings => Nil,
        N::get_process_delta_time => Float(tree().delta.get()),
        N::get_physics_process_delta_time => Float(tree().physics_delta.get()),
        N::create_tween => crate::tween::create(Some(o.clone())),
        N::get_viewport => native::viewport_of(o).into(),
        N::get_window => root().into(),
        N::get_last_exclusive_window => root().into(),
        N::duplicate => duplicate(o).into(),
        N::get_scene_file_path => d.scene_path.borrow().clone().into(),
        N::print_tree => Nil,
        N::replace_by => Nil,
        N::set_name => {
            set_name(o, &a[0].str());
            Nil
        }
        N::get_name => name(&d.name.borrow()).into(),
        N::set_owner => {
            *d.owner.borrow_mut() = node(0);
            Nil
        }
        N::get_owner => d.owner.borrow().clone().into(),
        N::propagate_call => {
            let (mt, args): (Name, Vec<Variant>) = (a[0].name(), a.get(1).map_or(vec![], |v| iter(v).collect()));
            fn go(o: &Obj, m: Name, a: &[Variant]) {
                if has_method(o, m) {
                    callv(o, m, a);
                }
                for c in o.n().kids() {
                    go(&c, m, a);
                }
            }
            go(o, mt, &args);
            Nil
        }
        N::set_scene_file_path => Nil,
        N::is_unique_name_in_owner => Bool(d.unique.get()),
        _ => return None,
    })
}

/// Deep copy of a node subtree, keeping references to resources shared.
pub fn duplicate(o: &Obj) -> Obj {
    let c = new_object(o.class.name);
    if let Some(s) = o.script() {
        attach(&c, s);
    }
    for (k, v) in o.props.borrow().iter() {
        c.put(*k, v.clone());
    }
    c.n().xf.set(o.n().xf.get());
    c.n().rs.set(o.n().rs.get());
    {
        let (a, b) = (&o.n().place, &c.n().place);
        b.pos.set(a.pos.get());
        b.rot.set(a.rot.get());
        b.scale.set(a.scale.get());
        b.size.set(a.size.get());
    }
    native::copied(o, &c);
    if let Some(s) = o.script() {
        for v in s.vars.values().filter(|v| v.export) {
            c.s(v.slot, o.g(v.slot));
        }
    }
    *c.n().name.borrow_mut() = o.n().name.borrow().clone();
    *c.n().groups.borrow_mut() = o.n().groups.borrow().clone();
    for k in o.n().children.borrow().iter() {
        let n = duplicate(k);
        link(&c, &n, None);
        fn own(n: &Obj, w: &Obj) {
            *n.n().owner.borrow_mut() = Some(w.clone());
            for c in n.n().children.borrow().iter() {
                own(c, w);
            }
        }
        own(&n, &c);
        if k.n().unique.get() {
            n.n().unique.set(true);
            set_unique(&n, &c);
        }
    }
    c
}

// Packed scenes

struct SNode {
    parent: i32,
    owner: i32,
    ty: i32,
    name: Name,
    index: i32,
    instance: i32,
    props: Vec<(u32, usize)>,
    groups: Vec<Name>,
}
struct SConn {
    from: i32,
    to: i32,
    signal: Name,
    method: Name,
    flags: i64,
    binds: Vec<usize>,
    unbinds: usize,
}
#[derive(Default)]
pub struct SceneData {
    cell: OnceCell<Scene>,
}
struct Scene {
    names: Vec<Name>,
    vars: Vec<Variant>,
    nodes: Vec<SNode>,
    conns: Vec<SConn>,
    paths: Vec<Rc<str>>,
    base: Option<usize>,
}

fn parse(b: &Variant) -> Scene {
    let Dictionary(d) = b else { panic!("scene has no data") };
    let d = d.borrow();
    let g = |k: &str| d.get(&Variant::from(k)).cloned().unwrap_or_default();
    let ints = |v: Variant| -> Vec<i32> {
        match v {
            PackedInt32Array(a) => a.borrow().clone(),
            v => iter(&v).map(|x| x.int() as i32).collect(),
        }
    };
    let names: Vec<Name> = iter(&g("names")).map(|n| n.name()).collect();
    let version = g("version").int();
    let r = ints(g("nodes"));
    let mut p = 0;
    let mut nx = |r: &[i32]| {
        p += 1;
        r[p - 1]
    };
    let nodes = (0..g("node_count").int())
        .map(|_| {
            let (parent, owner, ty, ni, instance, np) = (nx(&r), nx(&r), nx(&r), nx(&r) as u32, nx(&r), nx(&r));
            let props = (0..np).map(|_| (nx(&r) as u32, nx(&r) as usize)).collect();
            let ng = nx(&r);
            SNode {
                parent,
                owner,
                ty,
                name: names.get((ni & 0x3FFFF) as usize).copied().unwrap_or_default(),
                index: (ni >> 18) as i32 - 1,
                instance,
                props,
                groups: (0..ng).map(|_| names[nx(&r) as usize]).collect(),
            }
        })
        .collect();
    let r = ints(g("conns"));
    let mut p = 0;
    let mut nx = |r: &[i32]| {
        p += 1;
        r[p - 1]
    };
    let conns = (0..g("conn_count").int())
        .map(|_| {
            let (from, to, signal, method, flags, nb) =
                (nx(&r), nx(&r), names[nx(&r) as usize], names[nx(&r) as usize], nx(&r) as i64, nx(&r));
            SConn {
                from,
                to,
                signal,
                method,
                flags,
                binds: (0..nb).map(|_| nx(&r) as usize).collect(),
                unbinds: if version >= 3 { nx(&r) as usize } else { 0 },
            }
        })
        .collect();
    Scene {
        vars: iter(&g("variants")).collect(),
        nodes,
        conns,
        paths: iter(&g("node_paths")).map(|p| p.str()).collect(),
        base: d.get(&Variant::from("base_scene")).map(|v| v.int() as usize),
        names,
    }
}

/// Copies a resource marked local-to-scene, once per scene instance.
fn localize(v: Variant, seen: &mut FxHashMap<u64, Variant>) -> Variant {
    match &v {
        Object(r) if r.node.is_none() && r.pb(N::resource_local_to_scene) => {
            if let Some(c) = seen.get(&r.id) {
                return c.clone();
            }
            let c = duplicate_resource(r);
            seen.insert(r.id, Object(c.clone()));
            let sub: Vec<(Name, Variant)> = c.props.borrow().clone();
            for (k, x) in sub {
                if matches!(x, Object(_)) {
                    let y = localize(x, seen);
                    c.put(k, y);
                }
            }
            Object(c)
        }
        Array(a) => {
            if a.borrow().iter().any(|e| matches!(e, Object(_))) {
                let n: Vec<_> = a.borrow().iter().map(|e| localize(e.clone(), seen)).collect();
                n.into()
            } else {
                crate::builtin::duplicate(&v, false)
            }
        }
        Dictionary(_) => crate::builtin::duplicate(&v, false),
        _ => v,
    }
}
pub fn duplicate_resource(r: &Obj) -> Obj {
    let c = new_object(r.class.name);
    if let Some(s) = r.script() {
        attach(&c, s);
        let v = r.slots.borrow().clone();
        *c.slots.borrow_mut() = v;
    }
    for (k, v) in r.props.borrow().iter() {
        if *k != N::resource_path {
            c.put(*k, crate::builtin::duplicate(v, false));
        }
    }
    native::copied(r, &c);
    c
}

/// An inherited scene may replace a node's script. Exported values the base scene set carry over by name.
fn swap_script(o: &Obj, s: &'static Script) {
    let old: Vec<(Name, Variant)> = o.script().map_or(vec![], |b| {
        b.vars.iter().filter(|(n, d)| d.export && s.vars.contains_key(n)).map(|(n, d)| (*n, o.g(d.slot))).collect()
    });
    attach(o, s);
    for (n, v) in old {
        sp(o, n, v);
    }
}
pub fn instantiate(ps: &Obj) -> Option<Obj> {
    let data = ps.ext::<SceneData>();
    let s = data.cell.get_or_init(|| parse(&ps.p(N::_bundled)));
    let mut made: Vec<Option<Obj>> = Vec::with_capacity(s.nodes.len());
    let mut late: Vec<(Obj, Name, Variant)> = vec![];
    let mut seen = FxHashMap::default();
    for (i, n) in s.nodes.iter().enumerate() {
        let by_id = |id: i32, made: &[Option<Obj>]| -> Option<Obj> {
            if id & (1 << 30) != 0 {
                find_node(made[0].as_ref()?, &s.paths[(id & 0xFF_FFFF) as usize])
            } else {
                made.get((id & 0xFF_FFFF) as usize)?.clone()
            }
        };
        let parent = if i > 0 { by_id(n.parent, &made) } else { None };
        if i > 0 && parent.is_none() {
            err(&format!("{}: parent of '{}' is missing", ps.ps(N::resource_path), n.name));
            made.push(None);
            continue;
        }
        let mut fresh = true;
        let node = if let (0, Some(b)) = (i, s.base) {
            instantiate(s.vars[b].obj()?)?
        } else if n.instance >= 0 {
            match s.vars[(n.instance & 0xFF_FFFF) as usize].obj() {
                Some(p) => instantiate(p)?,
                None => {
                    err(&format!("{}: missing instance for '{}'", ps.ps(N::resource_path), n.name));
                    made.push(None);
                    continue;
                }
            }
        } else if n.ty == 0x7FFF_FFFF {
            fresh = false;
            match child_named(parent.as_ref().unwrap(), n.name.as_str()) {
                Some(c) => c,
                None => {
                    err(&format!("{}: instanced node '{}' not found", ps.ps(N::resource_path), n.name));
                    made.push(None);
                    continue;
                }
            }
        } else {
            new_object(s.names[n.ty as usize])
        };
        for (k, v) in &n.props {
            let key = s.names[(k & 0x3FFF_FFFF) as usize];
            let v = &s.vars[*v];
            if k & (1 << 30) != 0 {
                late.push((node.clone(), key, v.clone()));
                continue;
            }
            if key == N::script {
                if let Some(sc) = v.obj().and_then(script_of_res) {
                    swap_script(&node, sc);
                }
                continue;
            }
            if key == N::unique_name_in_owner {
                node.n().unique.set(v.truthy());
                continue;
            }
            sp(&node, key, localize(v.clone(), &mut seen));
        }
        node.n().groups.borrow_mut().extend(&n.groups);
        if fresh {
            *node.n().name.borrow_mut() = n.name.as_str().into();
            if let Some(p) = &parent {
                link(p, &node, (n.index >= 0).then_some(n.index as usize));
            }
        }
        if n.owner >= 0 {
            if let Some(w) = by_id(n.owner, &made) {
                if node.n().unique.get() {
                    set_unique(&node, &w);
                }
                *node.n().owner.borrow_mut() = Some(w);
            }
        }
        made.push(Some(node));
    }
    for (o, k, v) in late {
        let f = |p: &Variant| -> Variant {
            match p {
                NodePath(p) => find_node(&o, p).into(),
                String(p) => find_node(&o, p).into(),
                v => v.clone(),
            }
        };
        let v = match &v {
            Array(a) => a.borrow().iter().map(f).collect::<Vec<_>>().into(),
            Dictionary(d) => Dictionary(shared(d.borrow().iter().map(|(k, v)| (f(k), f(v))).collect())),
            v => f(v),
        };
        sp(&o, k, v);
    }
    for c in &s.conns {
        let at = |id: i32| {
            if id & (1 << 30) != 0 {
                find_node(made[0].as_ref()?, &s.paths[(id & 0xFF_FFFF) as usize])
            } else {
                made.get(id as usize)?.clone()
            }
        };
        let (Some(from), Some(to)) = (at(c.from), at(c.to)) else { continue };
        let mut cb = mref(&to, c.method);
        if c.unbinds > 0 {
            cb = crate::builtin::call_builtin(&cb, N::unbind, &[Int(c.unbinds as i64)])?;
        }
        if !c.binds.is_empty() {
            cb = crate::builtin::call_builtin(
                &cb,
                N::bind,
                &c.binds.iter().map(|b| s.vars[*b].clone()).collect::<Vec<_>>(),
            )?;
        }
        connect(&from, c.signal, cb, c.flags);
    }
    let r = made.into_iter().next()??;
    *r.n().scene_path.borrow_mut() = ps.ps(N::resource_path);
    Some(r)
}

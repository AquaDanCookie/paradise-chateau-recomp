//! Native class table: inheritance, property types and defaults, signals and method names.
use crate::names::{name, Name, N};
use crate::ops::conv;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::{FxHashMap, FxHashSet};
#[allow(unused_imports)]
use std::string::String;

pub struct ClassInfo {
    pub name: Name,
    pub lineage: Vec<Name>,
    pub props: FxHashMap<Name, (VT, Variant)>,
    pub order: Vec<Name>,
    pub signals: FxHashSet<Name>,
    pub methods: FxHashSet<Name>,
    pub node: bool,
    pub n3d: bool,
    pub canvas: bool,
    pub control: bool,
    pub n2d: bool,
    pub handlers: Vec<&'static crate::native::Handler>,
}
impl ClassInfo {
    pub fn is(&self, n: Name) -> bool {
        self.lineage.contains(&n)
    }
}

fn literal(s: &str, t: VT) -> Variant {
    let inner = |s: &str| -> Vec<Variant> {
        s[s.find('(').unwrap() + 1..s.rfind(')').unwrap()]
            .split(',')
            .filter(|x| !x.trim().is_empty())
            .map(|x| Float(parse_float(x)))
            .collect()
    };
    match s {
        "null" => Nil,
        "true" => Bool(true),
        "false" => Bool(false),
        _ if s.starts_with('"') || s.starts_with("&\"") || s.starts_with("^\"") => {
            conv(s[s.find('"').unwrap() + 1..s.len() - 1].into(), t)
        }
        _ if s.starts_with('[')
            || s.starts_with("Array")
            || s.starts_with('{')
            || s.starts_with("Packed")
            || s.starts_with("Dictionary")
            || s.starts_with("RID")
            || s.starts_with("Callable") =>
        {
            crate::ops::dv(t)
        }
        _ if s.starts_with("Transform3D") => Transform3D::IDENTITY.into(),
        _ if s.starts_with("Transform2D") => Transform2D::IDENTITY.into(),
        _ if s.starts_with("Basis") => Basis::IDENTITY.into(),
        _ if s.contains('(') => crate::builtin::ctor(t, &inner(s)),
        _ if t == VT::Float || s.contains(['.', 'e']) => Float(parse_float(s)),
        _ => Int(parse_int(s)),
    }
}

fn load() -> FxHashMap<Name, &'static ClassInfo> {
    let mut m: FxHashMap<Name, &'static ClassInfo> = Default::default();
    let mut raw: Vec<(Name, Name, Vec<&str>)> = vec![];
    for l in include_str!("classdb.txt").lines() {
        if let Some(r) = l.strip_prefix("class ") {
            let (c, p) = r.split_once(' ').unwrap_or((r, ""));
            raw.push((name(c), name(p), vec![]));
        } else {
            raw.last_mut().unwrap().2.push(l);
        }
    }
    while !raw.is_empty() {
        let before = raw.len();
        raw.retain(|(c, p, lines)| {
            let base = m.get(p).copied();
            if base.is_none() && !p.is_empty() {
                return true;
            }
            let mut k = ClassInfo {
                name: *c,
                lineage: vec![*c],
                props: Default::default(),
                order: vec![],
                signals: Default::default(),
                methods: Default::default(),
                node: false,
                n3d: false,
                canvas: false,
                control: false,
                n2d: false,
                handlers: vec![],
            };
            if let Some(b) = base {
                k.lineage.extend(&b.lineage);
                k.props = b.props.clone();
                k.order = b.order.clone();
                k.signals = b.signals.clone();
                k.methods = b.methods.clone();
            }
            for l in lines {
                let r = &l[2..];
                match l.as_bytes()[0] {
                    b's' => k.signals.extend(r.split(' ').map(name)),
                    b'm' => k.methods.extend(r.split(' ').map(name)),
                    _ => {
                        let mut w = r.splitn(3, ' ');
                        let (n, t, d) = (
                            name(w.next().unwrap()),
                            VT::from_u8(w.next().unwrap().parse().unwrap()),
                            w.next().unwrap_or("null"),
                        );
                        if k.props.insert(n, (t, literal(d, t))).is_none() {
                            k.order.push(n);
                        }
                    }
                }
            }
            (k.node, k.n3d, k.canvas, k.control, k.n2d) =
                (k.is(N::Node), k.is(N::Node3D), k.is(N::CanvasItem), k.is(N::Control), k.is(N::Node2D));
            k.handlers = k.lineage.iter().filter_map(|c| crate::native::handler(*c)).collect();
            m.insert(*c, Box::leak(Box::new(k)));
            false
        });
        assert!(raw.len() < before, "class table has an unknown parent: {:?}", raw[0].1);
    }
    m
}
thread_local!(static DB: FxHashMap<Name, &'static ClassInfo> = load());
pub fn class(n: Name) -> Option<&'static ClassInfo> {
    DB.with(|d| d.get(&n).copied())
}

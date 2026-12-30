//! Theme lookup for controls, and style boxes.
use crate::names::{name, Name, N};
use crate::native::{Handler, H};
use crate::object::*;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::FxHashMap;
use std::cell::{OnceCell, RefCell};
#[allow(unused_imports)]
use std::string::String;
#[allow(unused_imports)]
use std::string::String as Str;

thread_local! { static DEFAULT: OnceCell<FxHashMap<Str, Variant>> = const { OnceCell::new() }; static PROJECT: OnceCell<Option<Obj>> = const { OnceCell::new() }; static KEYS: RefCell<FxHashMap<(&'static str, Name), Name>> = RefCell::default(); }

fn literal(s: &str) -> Variant {
    if let Some(r) = s.strip_prefix('@') {
        let mut p = r.split('|');
        let o = new_object(name(p.next().unwrap()));
        for kv in p {
            let (k, v) = kv.split_once('=').unwrap();
            o.put(name(k), literal(v));
        }
        return o.into();
    }
    if let Some((t, a)) = s.split_once('(') {
        let v: Vec<Variant> = a.trim_end_matches(')').split(',').map(|x| Float(parse_float(x))).collect();
        return crate::builtin::ctor(if t == "Color" { VT::Color } else { VT::Vector2 }, &v);
    }
    match s {
        "true" => Bool(true),
        "false" => Bool(false),
        s if s.contains('.') => Float(parse_float(s)),
        s => Int(parse_int(s)),
    }
}
fn default(k: &str) -> Option<Variant> {
    DEFAULT.with(|d| {
        d.get_or_init(|| {
            include_str!("theme.txt")
                .lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(k, v)| (k.to_string(), literal(v)))
                .collect()
        })
        .get(k)
        .cloned()
    })
}
fn project() -> Option<Obj> {
    PROJECT.with(|p| p.get_or_init(|| setting("gui/theme/custom").and_then(|p| crate::resource::load(&p))).clone())
}
/// String-valued project setting from the pack.
pub fn setting(k: &str) -> Option<Str> {
    crate::resource::store(|s| pc_format::project::settings(&s.pack))
        .into_iter()
        .find(|x| x.0 == k)
        .map(|x| x.1.as_str().to_string())
        .filter(|s| !s.is_empty())
}

/// Type names searched for a control, most specific first.
fn types(o: &Obj) -> Vec<Name> {
    let mut v = vec![];
    let t = o.p(N::theme_type_variation).name();
    if !t.is_empty() {
        v.push(t);
    }
    v.extend(o.class.lineage.iter().take_while(|c| **c != N::CanvasItem));
    v
}
pub fn lookup(o: &Obj, kind: &'static str, item: Name, ty: Option<Name>) -> Option<Variant> {
    if ty.is_none_or(|t| o.class.name == t) {
        let k = KEYS.with(|m| {
            *m.borrow_mut().entry((kind, item)).or_insert_with(|| name(&format!("theme_override_{kind}/{item}")))
        });
        if let Some(v) = o.stored(k).filter(|v| !v.is_nil()) {
            return Some(v);
        }
    }
    let ty = ty.map_or_else(|| types(o), |t| vec![t]);
    let keys: Vec<Name> = ty.iter().map(|t| name(&format!("{t}/{kind}/{item}"))).collect();
    let mut chain = vec![];
    let mut c = Some(o.clone());
    while let Some(x) = c {
        if x.class.control {
            if let Some(t) = x.po(N::theme) {
                chain.push(t);
            }
        }
        c = x.n().parent();
    }
    chain.extend(project());
    // A theme with a default font answers for every font, so it hides the ones set further up.
    let all = |t: &Obj| match kind {
        "fonts" => t.stored(N::default_font).filter(|f| !f.is_nil()),
        "font_sizes" => t.stored(N::default_font_size).filter(|v| v.int() > 0),
        _ => None,
    };
    for t in &chain {
        if let Some(d) = all(t) {
            return Some(t.stored(keys[0]).unwrap_or(d));
        }
        for k in &keys {
            if let Some(v) = t.stored(*k) {
                return Some(v);
            }
        }
    }
    if kind == "fonts" {
        return crate::text::fallback_font().map(|f| f.into());
    }
    if kind == "font_sizes" {
        return Some(Int(16));
    }
    keys.iter().find_map(|k| default(k.as_str()))
}
pub fn color(o: &Obj, n: Name) -> Color {
    lookup(o, "colors", n, None).map_or(Color::WHITE, |v| v.color())
}
pub fn constant(o: &Obj, n: Name) -> f32 {
    lookup(o, "constants", n, None).map_or(0.0, |v| v.int() as f32)
}
pub fn font(o: &Obj, n: Name) -> Option<Obj> {
    lookup(o, "fonts", n, None).and_then(|v| v.obj().cloned())
}
pub fn font_size(o: &Obj, n: Name) -> u32 {
    lookup(o, "font_sizes", n, None).map_or(16, |v| v.int().max(1) as u32)
}
pub fn style(o: &Obj, n: Name) -> Option<Obj> {
    lookup(o, "styles", n, None).and_then(|v| v.obj().cloned())
}

pub fn call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let s = m.as_str();
    let kind = |s: &str| {
        Some(match s {
            "color" => "colors",
            "constant" => "constants",
            "font" => "fonts",
            "font_size" => "font_sizes",
            "stylebox" => "styles",
            "icon" => "icons",
            _ => return None,
        })
    };
    let key = |k: &str, i: &Variant| name(&format!("theme_override_{k}/{}", i.str()));
    if let Some(k) = s.strip_prefix("add_theme_").and_then(|r| r.strip_suffix("_override")).and_then(kind) {
        o.put(key(k, &a[0]), a[1].clone());
        crate::control::theme_changed(o);
        return Some(Nil);
    }
    if let Some(k) = s.strip_prefix("remove_theme_").and_then(|r| r.strip_suffix("_override")).and_then(kind) {
        let k = key(k, &a[0]);
        o.props.borrow_mut().retain(|p| p.0 != k);
        crate::control::theme_changed(o);
        return Some(Nil);
    }
    if let Some(k) = s.strip_prefix("has_theme_").and_then(|r| r.strip_suffix("_override")).and_then(kind) {
        return Some(Bool(o.stored(key(k, &a[0])).is_some()));
    }
    let ty = || a.get(1).map(|t| t.name()).filter(|n| !n.is_empty());
    if let Some(k) = s.strip_prefix("get_theme_").and_then(kind) {
        return Some(lookup(o, k, a[0].name(), ty()).unwrap_or_default());
    }
    if let Some(k) = s.strip_prefix("has_theme_").and_then(kind) {
        return Some(Bool(lookup(o, k, a[0].name(), ty()).is_some()));
    }
    None
}
pub fn handler(c: Name) -> Option<&'static Handler> {
    static T: Handler = Handler { call: Some(theme_call), ..H };
    static S: Handler = Handler { call: Some(style_call), ..H };
    match c {
        N::Theme => Some(&T),
        N::StyleBox => Some(&S),
        _ => None,
    }
}
fn theme_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let k = |k: &str| name(&format!("{}/{k}/{}", a[1].str(), a[0].str()));
    let (set, r) = match m.as_str().split_once('_')? {
        ("set", r) => (true, r),
        ("get", r) => (false, r),
        _ => return None,
    };
    let key = k(match r {
        "color" => "colors",
        "constant" => "constants",
        "font" => "fonts",
        "font_size" => "font_sizes",
        "stylebox" => "styles",
        "icon" => "icons",
        _ => return None,
    });
    Some(if set {
        o.put(key, a[2].clone());
        Nil
    } else {
        o.stored(key).unwrap_or_default()
    })
}
/// Content margins (left, top, right, bottom). Unset margins fall back to the style's own border.
pub fn margins(s: &Obj) -> [f32; 4] {
    let c = [N::content_margin_left, N::content_margin_top, N::content_margin_right, N::content_margin_bottom]
        .map(|n| s.pf(n));
    let d = match s.class.name {
        N::StyleBoxFlat => {
            [N::border_width_left, N::border_width_top, N::border_width_right, N::border_width_bottom].map(|n| s.pf(n))
        }
        N::StyleBoxTexture => {
            [N::texture_margin_left, N::texture_margin_top, N::texture_margin_right, N::texture_margin_bottom]
                .map(|n| s.pf(n))
        }
        _ => [0.0; 4],
    };
    std::array::from_fn(|i| if c[i] < 0.0 { d[i] } else { c[i] })
}
pub fn min_size(s: &Obj) -> Vector2 {
    let m = margins(s);
    Vector2::new(m[0] + m[2], m[1] + m[3])
}
fn style_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let side = |p: &str| -> [Name; 4] { ["left", "top", "right", "bottom"].map(|s| name(&format!("{p}_{s}"))) };
    let all = |n: [Name; 4]| {
        for k in n {
            o.put(k, a[0].clone());
        }
    };
    match m {
        N::set_border_width_all => all(side("border_width")),
        N::set_content_margin_all => all(side("content_margin")),
        N::set_texture_margin_all => all(side("texture_margin")),
        N::set_expand_margin_all => all(side("expand_margin")),
        N::set_corner_radius_all => all([
            N::corner_radius_top_left,
            N::corner_radius_top_right,
            N::corner_radius_bottom_right,
            N::corner_radius_bottom_left,
        ]),
        N::set_border_width => o.put(side("border_width")[a[0].int() as usize & 3], a[1].clone()),
        N::set_content_margin => o.put(side("content_margin")[a[0].int() as usize & 3], a[1].clone()),
        N::set_corner_radius => o.put(
            [
                N::corner_radius_top_left,
                N::corner_radius_top_right,
                N::corner_radius_bottom_right,
                N::corner_radius_bottom_left,
            ][a[0].int() as usize & 3],
            a[1].clone(),
        ),
        N::get_minimum_size => return Some(min_size(o).into()),
        N::get_margin => return Some(margins(o)[a[0].int() as usize & 3].into()),
        _ => return None,
    }
    Some(Nil)
}

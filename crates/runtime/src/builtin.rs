//! Members, methods, constructors and constants of the built-in value types.
use crate::err;
use crate::names::{Name, N};
use crate::object::{callc, Callable};
use crate::ops::*;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;
#[allow(unused_imports)]
use std::string::String as Str;

fn a(v: &[Variant], i: usize) -> Variant {
    v.get(i).cloned().unwrap_or_default()
}
fn ai(v: &[Variant], i: usize, d: i64) -> i64 {
    v.get(i).map_or(d, |x| x.int())
}
fn af(v: &[Variant], i: usize) -> f32 {
    v.get(i).map_or(0.0, |x| x.f32())
}

pub fn get_member(v: &Variant, n: Name) -> Option<Variant> {
    Some(match v {
        Variant::Vector2(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            _ => return None,
        },
        Variant::Vector2i(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            _ => return None,
        },
        Variant::Vector3(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            N::z => v.z.into(),
            _ => return None,
        },
        Variant::Vector3i(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            N::z => v.z.into(),
            _ => return None,
        },
        Variant::Vector4(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            N::z => v.z.into(),
            N::w => v.w.into(),
            _ => return None,
        },
        Variant::Quaternion(v) => match n {
            N::x => v.x.into(),
            N::y => v.y.into(),
            N::z => v.z.into(),
            N::w => v.w.into(),
            _ => return None,
        },
        Variant::Rect2(r) => match n {
            N::position => r.position.into(),
            N::size => r.size.into(),
            N::end => r.end().into(),
            _ => return None,
        },
        Variant::Rect2i(r) => match n {
            N::position => r.position.into(),
            N::size => r.size.into(),
            N::end => (r.position + r.size).into(),
            _ => return None,
        },
        Variant::Color(c) => match n {
            N::r => c.r.into(),
            N::g => c.g.into(),
            N::b => c.b.into(),
            N::a => c.a.into(),
            N::v => c.r.max(c.g).max(c.b).into(),
            N::h => hsv(*c).0.into(),
            N::s => hsv(*c).1.into(),
            N::r8 => Int((c.r * 255.0).round() as i64),
            N::g8 => Int((c.g * 255.0).round() as i64),
            N::b8 => Int((c.b * 255.0).round() as i64),
            N::a8 => Int((c.a * 255.0).round() as i64),
            _ => return None,
        },
        Variant::Plane(p) => match n {
            N::normal => p.normal.into(),
            N::d => p.d.into(),
            N::x => p.normal.x.into(),
            N::y => p.normal.y.into(),
            N::z => p.normal.z.into(),
            _ => return None,
        },
        AABB(b) => match n {
            N::position => b.position.into(),
            N::size => b.size.into(),
            N::end => b.end().into(),
            _ => return None,
        },
        Variant::Basis(b) => match n {
            N::x => b.col(0).into(),
            N::y => b.col(1).into(),
            N::z => b.col(2).into(),
            _ => return None,
        },
        Variant::Transform3D(t) => match n {
            N::basis => t.basis.into(),
            N::origin => t.origin.into(),
            _ => return None,
        },
        Variant::Transform2D(t) => match n {
            N::x => t.x.into(),
            N::y => t.y.into(),
            N::origin => t.origin.into(),
            _ => return None,
        },
        Dictionary(d) => return d.borrow().get(&StringName(n)).cloned(),
        _ => return None,
    })
}
/// Returns None when the member does not exist.
pub fn set_member(t: &mut Variant, n: Name, v: &Variant) -> Option<()> {
    let f = v.f32();
    let i = v.int() as i32;
    match t {
        Variant::Vector2(t) => match n {
            N::x => t.x = f,
            N::y => t.y = f,
            _ => return None,
        },
        Variant::Vector2i(t) => match n {
            N::x => t.x = i,
            N::y => t.y = i,
            _ => return None,
        },
        Variant::Vector3(t) => match n {
            N::x => t.x = f,
            N::y => t.y = f,
            N::z => t.z = f,
            _ => return None,
        },
        Variant::Vector3i(t) => match n {
            N::x => t.x = i,
            N::y => t.y = i,
            N::z => t.z = i,
            _ => return None,
        },
        Variant::Vector4(t) => match n {
            N::x => t.x = f,
            N::y => t.y = f,
            N::z => t.z = f,
            N::w => t.w = f,
            _ => return None,
        },
        Variant::Rect2(t) => match n {
            N::position => t.position = v.vec2(),
            N::size => t.size = v.vec2(),
            N::end => t.size = v.vec2() - t.position,
            _ => return None,
        },
        Variant::Rect2i(t) => match n {
            N::position => t.position = v.vec2i(),
            N::size => t.size = v.vec2i(),
            N::end => t.size = v.vec2i() - t.position,
            _ => return None,
        },
        Variant::Color(t) => match n {
            N::r => t.r = f,
            N::g => t.g = f,
            N::b => t.b = f,
            N::a => t.a = f,
            _ => return None,
        },
        Variant::Plane(t) => match n {
            N::normal => t.normal = v.vec3(),
            N::d => t.d = f,
            _ => return None,
        },
        AABB(t) => {
            let t = Rc::make_mut(t);
            match n {
                N::position => t.position = v.vec3(),
                N::size => t.size = v.vec3(),
                N::end => t.size = v.vec3() - t.position,
                _ => return None,
            }
        }
        Variant::Basis(t) => {
            let t = Rc::make_mut(t);
            match n {
                N::x => t.set_col(0, v.vec3()),
                N::y => t.set_col(1, v.vec3()),
                N::z => t.set_col(2, v.vec3()),
                _ => return None,
            }
        }
        Variant::Transform3D(t) => {
            let t = Rc::make_mut(t);
            match n {
                N::basis => t.basis = v.basis(),
                N::origin => t.origin = v.vec3(),
                _ => return None,
            }
        }
        Variant::Transform2D(t) => {
            let t = Rc::make_mut(t);
            match n {
                N::x => t.x = v.vec2(),
                N::y => t.y = v.vec2(),
                N::origin => t.origin = v.vec2(),
                _ => return None,
            }
        }
        _ => return None,
    }
    Some(())
}
fn hsv(c: Color) -> (f32, f32, f32) {
    let (mx, mn) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
    let d = mx - mn;
    if d == 0.0 {
        return (0.0, 0.0, mx);
    }
    let h = if c.r == mx {
        (c.g - c.b) / d
    } else if c.g == mx {
        2.0 + (c.b - c.r) / d
    } else {
        4.0 + (c.r - c.g) / d
    } / 6.0;
    (h.rem_euclid(1.0), d / mx, mx)
}
fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Color {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i.rem_euclid(6.0) as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color::new(r, g, b, a)
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}
fn capitalize(s: &str) -> Str {
    snake(s)
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<Str>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}
fn snake(s: &str) -> Str {
    let c = chars(s);
    let mut o = Str::new();
    for (i, ch) in c.iter().enumerate() {
        if *ch == ' ' || *ch == '-' || *ch == '_' {
            if !o.ends_with('_') {
                o.push('_');
            }
            continue;
        }
        if ch.is_uppercase()
            && i > 0
            && (c[i - 1].is_lowercase()
                || c[i - 1].is_ascii_digit()
                || (c[i - 1].is_uppercase() && c.get(i + 1).is_some_and(|n| n.is_lowercase())))
            && !o.ends_with('_')
        {
            o.push('_');
        }
        o.extend(ch.to_lowercase());
    }
    o
}
fn substr(s: &str, from: i64, len: i64) -> Str {
    let from = from.max(0) as usize;
    s.chars().skip(from).take(if len < 0 { usize::MAX } else { len as usize }).collect()
}
fn wild(p: &[char], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => (0..=s.len()).any(|i| wild(&p[1..], &s[i..])),
        Some('?') => !s.is_empty() && wild(&p[1..], &s[1..]),
        Some(c) => s.first() == Some(c) && wild(&p[1..], &s[1..]),
    }
}

fn string(s: &Rc<str>, m: Name, v: &[Variant]) -> Option<Variant> {
    let s0: &str = s;
    let arg = |i: usize| a(v, i).str();
    let pos = |b: Option<usize>| Int(b.map_or(-1, |b| s0[..b].chars().count() as i64));
    Some(match m {
        N::length => Int(s.chars().count() as i64),
        N::is_empty => Bool(s.is_empty()),
        N::to_lower => s.to_lowercase().into(),
        N::to_upper => s.to_uppercase().into(),
        N::capitalize => capitalize(s).into(),
        N::to_snake_case => snake(s).into(),
        N::to_pascal_case => capitalize(s).replace(' ', "").into(),
        N::begins_with => Bool(s.starts_with(&*arg(0))),
        N::ends_with => Bool(s.ends_with(&*arg(0))),
        N::contains => Bool(s.contains(&*arg(0))),
        N::containsn => Bool(s.to_lowercase().contains(&arg(0).to_lowercase())),
        N::find => {
            let from: usize = s.chars().take(ai(v, 1, 0).max(0) as usize).map(char::len_utf8).sum();
            pos(s[from..].find(&*arg(0)).map(|b| b + from))
        }
        N::rfind => pos(s.rfind(&*arg(0))),
        N::replace => s.replace(&*arg(0), &arg(1)).into(),
        N::split => {
            let (d, allow, max) = (arg(0), v.get(1).is_none_or(|b| b.truthy()), ai(v, 2, 0));
            let p: Vec<&str> = if d.is_empty() {
                s.split("").filter(|x| !x.is_empty()).collect()
            } else if max > 0 {
                s.splitn(max as usize + 1, &*d).collect()
            } else {
                s.split(&*d).collect()
            };
            p.into_iter().filter(|x| allow || !x.is_empty()).map(Rc::<str>::from).collect::<Vec<_>>().into()
        }
        N::join => {
            let v = match &v[0] {
                PackedStringArray(p) => p.borrow().clone(),
                x => iter(x).map(|e| e.str()).collect(),
            };
            v.join(s0).into()
        }
        N::strip_edges => {
            let (l, r) = (v.first().is_none_or(|b| b.truthy()), v.get(1).is_none_or(|b| b.truthy()));
            let mut t = s0;
            if l {
                t = t.trim_start_matches(|c: char| c <= ' ');
            }
            if r {
                t = t.trim_end_matches(|c: char| c <= ' ');
            }
            t.into()
        }
        N::substr => substr(s, ai(v, 0, 0), ai(v, 1, -1)).into(),
        N::left => {
            let n = ai(v, 0, 0);
            let l = s.chars().count() as i64;
            substr(s, 0, if n < 0 { (l + n).max(0) } else { n }).into()
        }
        N::right => {
            let n = ai(v, 0, 0);
            let l = s.chars().count() as i64;
            substr(s, if n < 0 { -n } else { l - n }, -1).into()
        }
        N::to_int => Int(parse_int(s)),
        N::to_float => Float(parse_float(s)),
        N::is_valid_int => Bool(!s.is_empty() && s0.parse::<i64>().is_ok()),
        N::is_valid_float => Bool(s0.parse::<f64>().is_ok()),
        N::trim_prefix => s.strip_prefix(&*arg(0)).unwrap_or(s).into(),
        N::trim_suffix => s.strip_suffix(&*arg(0)).unwrap_or(s).into(),
        N::lstrip => {
            let c = arg(0);
            s.trim_start_matches(|x| c.contains(x)).into()
        }
        N::rstrip => {
            let c = arg(0);
            s.trim_end_matches(|x| c.contains(x)).into()
        }
        N::path_join => {
            if s.is_empty() {
                arg(0).into()
            } else {
                format!("{}/{}", s.trim_end_matches('/'), arg(0).trim_start_matches('/')).into()
            }
        }
        N::get_file => s.rsplit('/').next().unwrap_or("").into(),
        N::get_extension => s.rsplit('/').next().and_then(|f| f.rsplit_once('.')).map_or("", |e| e.1).into(),
        N::get_basename => {
            let f = s.rfind('/').map_or(0, |i| i + 1);
            s[f..].rfind('.').map_or(s0, |i| &s[..f + i]).into()
        }
        N::get_base_dir => match s.rfind('/') {
            Some(i) if s[..i].ends_with(":/") => s[..i + 1].into(),
            Some(i) => s[..i].into(),
            None => "".into(),
        },
        N::unicode_at => Int(s.chars().nth(ai(v, 0, 0) as usize).map_or(0, |c| c as i64)),
        N::count => Int(s.matches(&*arg(0)).count() as i64),
        N::repeat => s.repeat(ai(v, 0, 0).max(0) as usize).into(),
        N::reverse => s.chars().rev().collect::<Str>().into(),
        N::lpad => {
            let c = v.get(1).map_or(" ".into(), |c| c.str());
            format!("{}{s}", c.repeat((ai(v, 0, 0) as usize).saturating_sub(s.chars().count()))).into()
        }
        N::rpad => {
            let c = v.get(1).map_or(" ".into(), |c| c.str());
            format!("{s}{}", c.repeat((ai(v, 0, 0) as usize).saturating_sub(s.chars().count()))).into()
        }
        N::pad_decimals => {
            let k = ai(v, 0, 0).max(0) as usize;
            let (a, b) = s0.split_once('.').unwrap_or((s0, ""));
            if k == 0 {
                a.into()
            } else {
                format!("{a}.{:0<k$}", b.chars().take(k).collect::<String>()).into()
            }
        }
        N::pad_zeros => format!("{s0:0>w$}", w = ai(v, 0, 0) as usize).into(),
        N::insert => {
            let (x, i) = (chars(s), ai(v, 0, 0) as usize);
            let i = i.min(x.len());
            (x[..i].iter().collect::<Str>() + &arg(1) + &x[i..].iter().collect::<Str>()).into()
        }
        N::erase => {
            let (x, i, n) = (chars(s), ai(v, 0, 0) as usize, ai(v, 1, 1) as usize);
            (x[..i.min(x.len())].iter().chain(x[(i + n).min(x.len())..].iter())).collect::<Str>().into()
        }
        N::hash => {
            let h = s.bytes().fold(5381u32, |h, c| h.wrapping_mul(33).wrapping_add(c as u32));
            Int(h as i64)
        }
        N::match_ => Bool(wild(&chars(&arg(0)), &chars(s))),
        N::matchn => Bool(wild(&chars(&arg(0).to_lowercase()), &chars(&s.to_lowercase()))),
        N::format => {
            let mut o = s.to_string();
            match &v[0] {
                Dictionary(d) => {
                    for (k, x) in d.borrow().iter() {
                        o = o.replace(&format!("{{{}}}", k.text()), &x.text());
                    }
                }
                x => {
                    for (i, x) in iter(x).enumerate() {
                        o = o.replace(&format!("{{{i}}}"), &x.text());
                    }
                }
            }
            o.into()
        }
        N::is_subsequence_ofn => {
            let t = arg(0).to_lowercase();
            let mut it = t.chars();
            Bool(s.to_lowercase().chars().all(|c| it.any(|x| x == c)))
        }
        N::nocasecmp_to | N::naturalnocasecmp_to => Int(s.to_lowercase().cmp(&arg(0).to_lowercase()) as i64),
        N::casecmp_to => Int(s.as_ref().cmp(&*arg(0)) as i64),
        N::c_escape => s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace('"', "\\\"").into(),
        N::c_unescape => s.replace("\\n", "\n").replace("\\t", "\t").replace("\\\"", "\"").replace("\\\\", "\\").into(),
        N::xml_escape => s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").into(),
        N::uri_encode => s0.into(),
        N::to_utf8_buffer => s.as_bytes().to_vec().into(),
        N::get_slice => s.split(&*arg(0)).nth(ai(v, 1, 0) as usize).unwrap_or("").into(),
        N::get_slice_count => Int(s.split(&*arg(0)).count() as i64),
        N::similarity => Float(if *s == arg(0) { 1.0 } else { 0.0 }),
        N::dedent => s0.into(),
        N::is_absolute_path => Bool(s.contains("://") || s.starts_with('/')),
        N::simplify_path | N::validate_node_name => s0.into(),
        N::sha256_text | N::md5_text => string(s, N::hash, v)?.text().into(),
        N::get_concatenated_names => s.split(':').next().unwrap_or("").into(),
        N::get_name_count => Int(s.split(':').next().unwrap_or("").split('/').filter(|x| !x.is_empty()).count() as i64),
        N::get_name => s
            .split(':')
            .next()
            .unwrap_or("")
            .split('/')
            .filter(|x| !x.is_empty())
            .nth(ai(v, 0, 0) as usize)
            .unwrap_or("")
            .into(),
        _ => return None,
    })
}

fn sort(v: &mut [Variant], f: Option<&Variant>) {
    // The comparator may be inconsistent, which the standard sort is allowed to panic on.
    let less = |a: &Variant, b: &Variant| match f {
        Some(f) => callc(f, &[a.clone(), b.clone()]).truthy(),
        None => {
            if a.ty() == b.ty() || matches!((a, b), (Int(_) | Float(_), Int(_) | Float(_))) {
                lt(a, b)
            } else {
                (a.ty() as u8) < b.ty() as u8
            }
        }
    };
    fn merge(v: &mut [Variant], less: &dyn Fn(&Variant, &Variant) -> bool) {
        if v.len() < 2 {
            return;
        }
        let m = v.len() / 2;
        merge(&mut v[..m], less);
        merge(&mut v[m..], less);
        let (l, r) = (v[..m].to_vec(), v[m..].to_vec());
        let (mut i, mut j) = (0, 0);
        for s in v.iter_mut() {
            *s = if i < l.len() && (j >= r.len() || !less(&r[j], &l[i])) {
                i += 1;
                l[i - 1].clone()
            } else {
                j += 1;
                r[j - 1].clone()
            };
        }
    }
    merge(v, &less);
}
fn wrap(i: i64, n: usize) -> usize {
    (if i < 0 { i + n as i64 } else { i }).clamp(0, n as i64) as usize
}
fn slice<T: Clone>(x: &[T], v: &[Variant]) -> Vec<T> {
    let n = x.len();
    let step = ai(v, 2, 1);
    let e = v.get(1).map_or(n, |e| if e.int() > n as i64 { n } else { wrap(e.int(), n) });
    let b = wrap(ai(v, 0, 0), n);
    if step == 1 {
        if b < e {
            x[b..e].to_vec()
        } else {
            vec![]
        }
    } else if step > 0 {
        x[b.min(e)..e].iter().step_by(step as usize).cloned().collect()
    } else {
        x[e.min(b)..(b + 1).min(n)].iter().rev().step_by(-step as usize).cloned().collect()
    }
}
pub fn duplicate(v: &Variant, deep: bool) -> Variant {
    match v {
        Array(x) => {
            x.borrow().iter().map(|e| if deep { duplicate(e, true) } else { e.clone() }).collect::<Vec<_>>().into()
        }
        Dictionary(x) => Dictionary(shared(
            x.borrow().iter().map(|(k, e)| (k.clone(), if deep { duplicate(e, true) } else { e.clone() })).collect(),
        )),
        v => packed!(v, p => Elem::wrap(shared(p.borrow().clone())), v.clone()),
    }
}

fn array(x: &Arr, m: Name, v: &[Variant]) -> Option<Variant> {
    let out_of = |n: usize| {
        err(&format!("array index {} out of bounds (size {n})", ai(v, 0, 0)));
        Nil
    };
    Some(match m {
        N::size => Int(x.borrow().len() as i64),
        N::is_empty => Bool(x.borrow().is_empty()),
        N::append | N::push_back => {
            x.borrow_mut().push(a(v, 0));
            Nil
        }
        N::push_front => {
            x.borrow_mut().insert(0, a(v, 0));
            Nil
        }
        N::append_array => {
            let e: Vec<_> = iter(&v[0]).collect();
            x.borrow_mut().extend(e);
            Nil
        }
        N::pop_back => x.borrow_mut().pop().unwrap_or_default(),
        N::pop_front => {
            let mut x = x.borrow_mut();
            if x.is_empty() {
                Nil
            } else {
                x.remove(0)
            }
        }
        N::pop_at => {
            let n = x.borrow().len();
            let i = wrap(ai(v, 0, 0), n);
            if i < n {
                x.borrow_mut().remove(i)
            } else {
                Nil
            }
        }
        N::clear => {
            let old = std::mem::take(&mut *x.borrow_mut());
            drop(old);
            Nil
        }
        N::has => Bool(x.borrow().contains(&v[0])),
        N::find => Int(x
            .borrow()
            .iter()
            .skip(ai(v, 1, 0) as usize)
            .position(|e| *e == v[0])
            .map_or(-1, |i| i as i64 + ai(v, 1, 0))),
        N::rfind => Int(x.borrow().iter().rposition(|e| *e == v[0]).map_or(-1, |i| i as i64)),
        N::count => Int(x.borrow().iter().filter(|e| **e == v[0]).count() as i64),
        N::erase => {
            let i = x.borrow().iter().position(|e| *e == v[0]);
            if let Some(i) = i {
                let old = x.borrow_mut().remove(i);
                drop(old);
            }
            Nil
        }
        N::remove_at => {
            let n = x.borrow().len();
            let i = wrap(ai(v, 0, 0), n);
            if i < n {
                let o = x.borrow_mut().remove(i);
                drop(o);
                Nil
            } else {
                out_of(n)
            }
        }
        N::insert => {
            let n = x.borrow().len();
            x.borrow_mut().insert(wrap(ai(v, 0, 0), n), a(v, 1));
            Int(0)
        }
        N::front => x.borrow().first().cloned().unwrap_or_default(),
        N::back => x.borrow().last().cloned().unwrap_or_default(),
        N::get => {
            let n = x.borrow().len();
            let i = wrap(ai(v, 0, 0), n);
            let r = x.borrow().get(i).cloned();
            r.unwrap_or_else(|| out_of(n))
        }
        N::set => {
            set_ix(&mut Array(x.clone()), &v[0], a(v, 1));
            Nil
        }
        N::resize => {
            x.borrow_mut().resize(ai(v, 0, 0).max(0) as usize, Nil);
            Int(0)
        }
        N::fill => {
            x.borrow_mut().iter_mut().for_each(|e| *e = v[0].clone());
            Nil
        }
        N::duplicate => duplicate(&Array(x.clone()), v.first().is_some_and(|b| b.truthy())),
        N::duplicate_deep => duplicate(&Array(x.clone()), true),
        N::slice => slice(&x.borrow(), v).into(),
        N::reverse => {
            x.borrow_mut().reverse();
            Nil
        }
        N::sort => {
            let mut t = x.borrow().clone();
            sort(&mut t, None);
            *x.borrow_mut() = t;
            Nil
        }
        N::sort_custom => {
            let mut t = x.borrow().clone();
            sort(&mut t, v.first());
            *x.borrow_mut() = t;
            Nil
        }
        N::shuffle => {
            let mut x = x.borrow_mut();
            for i in (1..x.len()).rev() {
                let j = crate::rand::next() as usize % (i + 1);
                x.swap(i, j);
            }
            Nil
        }
        N::pick_random => {
            let x = x.borrow();
            if x.is_empty() {
                Nil
            } else {
                x[crate::rand::next() as usize % x.len()].clone()
            }
        }
        N::map => {
            let t = x.borrow().clone();
            t.into_iter().map(|e| callc(&v[0], &[e])).collect::<Vec<_>>().into()
        }
        N::filter => {
            let t = x.borrow().clone();
            t.into_iter().filter(|e| callc(&v[0], &[e.clone()]).truthy()).collect::<Vec<_>>().into()
        }
        N::any => {
            let t = x.borrow().clone();
            Bool(t.into_iter().any(|e| callc(&v[0], &[e]).truthy()))
        }
        N::all => {
            let t = x.borrow().clone();
            Bool(t.into_iter().all(|e| callc(&v[0], &[e]).truthy()))
        }
        N::reduce => {
            let t = x.borrow().clone();
            let mut it = t.into_iter();
            let mut acc = match v.get(1) {
                Some(s) if !s.is_nil() => s.clone(),
                _ => it.next().unwrap_or_default(),
            };
            for e in it {
                acc = callc(&v[0], &[acc, e]);
            }
            acc
        }
        N::max => x.borrow().iter().cloned().reduce(|a, b| if gt(&b, &a) { b } else { a }).unwrap_or_default(),
        N::min => x.borrow().iter().cloned().reduce(|a, b| if lt(&b, &a) { b } else { a }).unwrap_or_default(),
        N::hash => Int(x.borrow().len() as i64),
        N::is_typed | N::is_read_only => Bool(false),
        N::make_read_only => Nil,
        N::assign => {
            let e: Vec<_> = iter(&v[0]).collect();
            *x.borrow_mut() = e;
            Nil
        }
        _ => return None,
    })
}
fn dictionary(x: &Dict, m: Name, v: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::size => Int(x.borrow().len() as i64),
        N::is_empty => Bool(x.borrow().is_empty()),
        N::clear => {
            let o = std::mem::take(&mut *x.borrow_mut());
            drop(o);
            Nil
        }
        N::has => Bool(x.borrow().contains_key(&v[0])),
        N::has_all => Bool(iter(&v[0]).all(|k| x.borrow().contains_key(&k))),
        N::get => x.borrow().get(&v[0]).cloned().unwrap_or_else(|| a(v, 1)),
        N::set => {
            x.borrow_mut().insert(v[0].clone(), a(v, 1));
            Bool(true)
        }
        N::get_or_add => x.borrow_mut().entry(v[0].clone()).or_insert_with(|| a(v, 1)).clone(),
        N::keys => x.borrow().keys().cloned().collect::<Vec<_>>().into(),
        N::values => x.borrow().values().cloned().collect::<Vec<_>>().into(),
        N::erase => {
            let r = x.borrow_mut().shift_remove(&v[0]);
            Bool(r.is_some())
        }
        N::find_key => x.borrow().iter().find(|(_, e)| **e == v[0]).map(|(k, _)| k.clone()).unwrap_or_default(),
        N::duplicate => duplicate(&Dictionary(x.clone()), v.first().is_some_and(|b| b.truthy())),
        N::duplicate_deep => duplicate(&Dictionary(x.clone()), true),
        N::merge => {
            let o: Vec<_> = match &v[0] {
                Dictionary(d) => d.borrow().iter().map(|(k, e)| (k.clone(), e.clone())).collect(),
                _ => vec![],
            };
            let over = v.get(1).is_some_and(|b| b.truthy());
            let mut x = x.borrow_mut();
            for (k, e) in o {
                if over || !x.contains_key(&k) {
                    x.insert(k, e);
                }
            }
            Nil
        }
        N::merged => {
            let d = duplicate(&Dictionary(x.clone()), false);
            if let Dictionary(d) = &d {
                dictionary(d, N::merge, v);
            }
            d
        }
        N::hash => Int(x.borrow().len() as i64),
        N::sort => {
            x.borrow_mut().sort_by(|a, _, b, _| cmp(a, b).unwrap_or(std::cmp::Ordering::Equal));
            Nil
        }
        N::is_read_only => Bool(false),
        N::make_read_only => Nil,
        _ => return None,
    })
}
fn pack_call<T: Elem>(p: &Shared<Vec<T>>, m: Name, v: &[Variant]) -> Option<Variant> {
    let wrap_v = |x: Vec<T>| T::wrap(shared(x));
    Some(match m {
        N::size => Int(p.borrow().len() as i64),
        N::is_empty => Bool(p.borrow().is_empty()),
        N::clear => {
            p.borrow_mut().clear();
            Nil
        }
        N::append | N::push_back => {
            p.borrow_mut().push(T::from_v(&v[0]));
            Bool(false)
        }
        N::append_array => {
            let e: Vec<T> = iter(&v[0]).map(|e| T::from_v(&e)).collect();
            p.borrow_mut().extend(e);
            Nil
        }
        N::resize => {
            p.borrow_mut().resize(ai(v, 0, 0).max(0) as usize, T::from_v(&Nil));
            Int(0)
        }
        N::fill => {
            p.borrow_mut().iter_mut().for_each(|e| *e = T::from_v(&v[0]));
            Nil
        }
        N::get => ix(&T::wrap(p.clone()), &v[0]),
        N::set => {
            set_ix(&mut T::wrap(p.clone()), &v[0], a(v, 1));
            Nil
        }
        N::has => Bool(p.borrow().iter().any(|e| e.to_v() == v[0])),
        N::find => Int(p.borrow().iter().position(|e| e.to_v() == v[0]).map_or(-1, |i| i as i64)),
        N::count => Int(p.borrow().iter().filter(|e| e.to_v() == v[0]).count() as i64),
        N::remove_at => {
            let i = ai(v, 0, 0) as usize;
            if i < p.borrow().len() {
                p.borrow_mut().remove(i);
            } else {
                err("remove_at out of bounds");
            }
            Nil
        }
        N::erase => {
            let i = p.borrow().iter().position(|e| e.to_v() == v[0]);
            if let Some(i) = i {
                p.borrow_mut().remove(i);
            }
            Bool(i.is_some())
        }
        N::insert => {
            let n = p.borrow().len();
            p.borrow_mut().insert(wrap(ai(v, 0, 0), n), T::from_v(&v[1]));
            Int(0)
        }
        N::duplicate => wrap_v(p.borrow().clone()),
        N::slice => wrap_v(slice(&p.borrow(), v)),
        N::reverse => {
            p.borrow_mut().reverse();
            Nil
        }
        N::sort => {
            let mut t: Vec<_> = p.borrow().iter().map(|e| e.to_v()).collect();
            sort(&mut t, None);
            *p.borrow_mut() = t.iter().map(T::from_v).collect();
            Nil
        }
        N::get_string_from_utf8 | N::get_string_from_ascii => {
            let b: Vec<u8> = p.borrow().iter().map(|e| e.to_v().int() as u8).collect();
            Str::from_utf8_lossy(&b).into_owned().into()
        }
        _ => return None,
    })
}

macro_rules! vec_methods {
    ($v:expr, $m:expr, $a:expr, $get:ident) => {
        match $m {
            N::length => Some($v.length().into()),
            N::length_squared => Some($v.length_squared().into()),
            N::normalized => Some($v.normalized().into()),
            N::is_normalized => Some(Bool($v.is_normalized())),
            N::dot => Some($v.dot($a[0].$get()).into()),
            N::distance_to => Some($v.distance_to($a[0].$get()).into()),
            N::distance_squared_to => Some($v.distance_squared_to($a[0].$get()).into()),
            N::direction_to => Some($v.direction_to($a[0].$get()).into()),
            N::lerp => Some($v.lerp($a[0].$get(), af($a, 1)).into()),
            N::is_equal_approx => Some(Bool($v.is_equal_approx($a[0].$get()))),
            N::is_zero_approx => Some(Bool($v.is_zero_approx())),
            N::is_finite => Some(Bool($v.is_finite())),
            N::floor => Some($v.floor().into()),
            N::ceil => Some($v.ceil().into()),
            N::round => Some($v.round().into()),
            N::abs => Some($v.abs().into()),
            N::sign => Some($v.sign().into()),
            N::move_toward => Some($v.move_toward($a[0].$get(), af($a, 1)).into()),
            N::limit_length => Some($v.limit_length($a.first().map_or(1.0, |x| x.f32())).into()),
            N::project => Some($v.project($a[0].$get()).into()),
            N::slide => Some($v.slide($a[0].$get()).into()),
            N::bounce => Some($v.bounce($a[0].$get()).into()),
            N::reflect => Some($v.reflect($a[0].$get()).into()),
            N::snapped => Some($v.snapped($a[0].$get()).into()),
            N::min => Some($v.min($a[0].$get()).into()),
            N::max => Some($v.max($a[0].$get()).into()),
            N::clamp => Some($v.max($a[0].$get()).min($a[1].$get()).into()),
            _ => None,
        }
    };
}

pub fn call_builtin(t: &Variant, m: Name, v: &[Variant]) -> Option<Variant> {
    match t {
        String(s) | NodePath(s) => string(s, m, v),
        StringName(s) => string(&s.as_str().into(), m, v),
        Array(x) => array(x, m, v),
        Dictionary(x) => dictionary(x, m, v),
        Variant::Callable(c) => Some(match m {
            N::call => c.call(v),
            N::callv => {
                let l: Vec<_> = iter(&v[0]).collect();
                c.call(&l)
            }
            N::is_valid => Bool(c.is_valid()),
            N::is_null => Bool(!c.is_valid()),
            N::bind => Variant::Callable(Rc::new(Callable::Bind(c.clone(), v.to_vec()))),
            N::unbind => Variant::Callable(Rc::new(Callable::Unbind(c.clone(), ai(v, 0, 0) as usize))),
            N::bindv => Variant::Callable(Rc::new(Callable::Bind(c.clone(), iter(&v[0]).collect()))),
            N::call_deferred => {
                crate::object::defer(t.clone(), v.to_vec());
                Nil
            }
            N::get_object => c.target().map_or(Nil, |o| o.into()),
            N::get_method => c.method().into(),
            N::get_argument_count => Int(0),
            N::is_custom => Bool(false),
            _ => return None,
        }),
        Signal(o, n) => Some(match m {
            N::connect => crate::object::connect(o, *n, v[0].clone(), ai(v, 1, 0)),
            N::disconnect => {
                crate::object::disconnect(o, *n, &v[0]);
                Nil
            }
            N::is_connected => Bool(crate::object::is_connected(o, *n, &v[0])),
            N::emit => {
                crate::object::emit(o, *n, v);
                Nil
            }
            N::get_name => (*n).into(),
            N::get_object => o.into(),
            N::is_null => Bool(false),
            N::get_connections => crate::object::connections(o, *n),
            N::has_connections => Bool(!crate::object::connections(o, *n).vec_is_empty()),
            _ => return None,
        }),
        Variant::Vector2(x) => vec_methods!(x, m, v, vec2).or_else(|| {
            Some(match m {
                N::angle => x.angle().into(),
                N::angle_to => x.angle_to(v[0].vec2()).into(),
                N::angle_to_point => (v[0].vec2() - *x).angle().into(),
                N::rotated => x.rotated(af(v, 0)).into(),
                N::cross => x.cross(v[0].vec2()).into(),
                N::orthogonal => x.orthogonal().into(),
                N::aspect => (x.x / x.y).into(),
                N::max_axis_index => Int((x.y > x.x) as i64),
                _ => return None,
            })
        }),
        Variant::Vector3(x) => vec_methods!(x, m, v, vec3).or_else(|| {
            Some(match m {
                N::cross => x.cross(v[0].vec3()).into(),
                N::angle_to => x.angle_to(v[0].vec3()).into(),
                N::signed_angle_to => x.signed_angle_to(v[0].vec3(), v[1].vec3()).into(),
                N::rotated => x.rotated(v[0].vec3(), af(v, 1)).into(),
                N::slerp => x.slerp(v[0].vec3(), af(v, 1)).into(),
                N::inverse => Vector3::new(1.0 / x.x, 1.0 / x.y, 1.0 / x.z).into(),
                N::max_axis_index => Int(if x.x < x.y {
                    if x.y < x.z {
                        2
                    } else {
                        1
                    }
                } else if x.x < x.z {
                    2
                } else {
                    0
                }),
                _ => return None,
            })
        }),
        Variant::Vector2i(x) => Some(match m {
            N::length => x.to_f().length().into(),
            N::length_squared => Int((x.x * x.x + x.y * x.y) as i64),
            N::abs => x.abs().into(),
            N::min => x.min(v[0].vec2i()).into(),
            N::max => x.max(v[0].vec2i()).into(),
            N::clamp => x.max(v[0].vec2i()).min(v[1].vec2i()).into(),
            N::distance_to => x.to_f().distance_to(v[0].vec2()).into(),
            N::sign => Vector2i::new(x.x.signum(), x.y.signum()).into(),
            _ => return None,
        }),
        Variant::Vector3i(x) => Some(match m {
            N::abs => x.abs().into(),
            N::min => x.min(v[0].vec3i()).into(),
            N::max => x.max(v[0].vec3i()).into(),
            _ => return None,
        }),
        Variant::Rect2(r) => Some(match m {
            N::has_point => Bool(r.has_point(v[0].vec2())),
            N::get_center => r.center().into(),
            N::grow => r.grow(af(v, 0)).into(),
            N::intersects => Bool(r.intersects(v[0].rect())),
            N::intersection => r.intersection(v[0].rect()).into(),
            N::merge => r.merge(v[0].rect()).into(),
            N::encloses => Bool(r.encloses(v[0].rect())),
            N::expand => r.expand(v[0].vec2()).into(),
            N::has_area => Bool(r.has_area()),
            N::get_area => (r.size.x * r.size.y).into(),
            N::abs => r.abs().into(),
            N::is_equal_approx => {
                Bool(r.position.is_equal_approx(v[0].rect().position) && r.size.is_equal_approx(v[0].rect().size))
            }
            N::grow_individual => Rect2::new(
                r.position.x - af(v, 0),
                r.position.y - af(v, 1),
                r.size.x + af(v, 0) + af(v, 2),
                r.size.y + af(v, 1) + af(v, 3),
            )
            .into(),
            _ => return None,
        }),
        Variant::Rect2i(r) => Some(match m {
            N::has_point => {
                let p = v[0].vec2i();
                Bool(
                    p.x >= r.position.x
                        && p.y >= r.position.y
                        && p.x < r.position.x + r.size.x
                        && p.y < r.position.y + r.size.y,
                )
            }
            N::get_center => Vector2i::new(r.position.x + r.size.x / 2, r.position.y + r.size.y / 2).into(),
            N::has_area => Bool(r.size.x > 0 && r.size.y > 0),
            N::get_area => Int((r.size.x * r.size.y) as i64),
            N::merge => {
                let o = conv(v[0].clone(), VT::Rect2i);
                let Variant::Rect2i(o) = o else { return None };
                let p = r.position.min(o.position);
                Rect2i { position: p, size: (r.position + r.size).max(o.position + o.size) - p }.into()
            }
            N::intersects => Bool(r.to_f().intersects(v[0].rect())),
            _ => return None,
        }),
        Variant::Color(c) => Some(match m {
            N::lerp => c.lerp(v[0].color(), af(v, 1)).into(),
            N::to_html => c.to_html(v.first().is_none_or(|b| b.truthy())).into(),
            N::get_luminance => c.luminance().into(),
            N::srgb_to_linear => c.to_linear().into(),
            N::lightened => {
                let f = af(v, 0);
                Color::new(c.r + (1.0 - c.r) * f, c.g + (1.0 - c.g) * f, c.b + (1.0 - c.b) * f, c.a).into()
            }
            N::darkened => {
                let f = 1.0 - af(v, 0);
                Color::new(c.r * f, c.g * f, c.b * f, c.a).into()
            }
            N::is_equal_approx => {
                let o = v[0].color();
                Bool(eq_approx(c.r, o.r) && eq_approx(c.g, o.g) && eq_approx(c.b, o.b) && eq_approx(c.a, o.a))
            }
            N::blend => {
                let o = v[0].color();
                let s = 1.0 - o.a;
                let al = c.a * s + o.a;
                if al == 0.0 {
                    Color::new(0.0, 0.0, 0.0, 0.0).into()
                } else {
                    Color::new(
                        (c.r * c.a * s + o.r * o.a) / al,
                        (c.g * c.a * s + o.g * o.a) / al,
                        (c.b * c.a * s + o.b * o.a) / al,
                        al,
                    )
                    .into()
                }
            }
            N::inverted => Color::new(1.0 - c.r, 1.0 - c.g, 1.0 - c.b, c.a).into(),
            N::to_rgba32 => Int(i64::from_str_radix(&c.to_html(true), 16).unwrap_or(0)),
            _ => return None,
        }),
        Variant::Plane(p) => Some(match m {
            N::distance_to => p.distance_to(v[0].vec3()).into(),
            N::intersects_ray => p.intersects_ray(v[0].vec3(), v[1].vec3()).map_or(Nil, |v| v.into()),
            N::project => (v[0].vec3() - p.normal * p.distance_to(v[0].vec3())).into(),
            N::is_point_over => Bool(p.distance_to(v[0].vec3()) > 0.0),
            N::normalized => {
                let l = p.normal.length();
                Plane { normal: p.normal / l, d: p.d / l }.into()
            }
            _ => return None,
        }),
        AABB(b) => Some(match m {
            N::intersects_ray | N::intersects_segment => b
                .cast(
                    v[0].vec3(),
                    if m == N::intersects_ray { v[1].vec3() } else { v[1].vec3() - v[0].vec3() },
                    if m == N::intersects_ray { f32::INFINITY } else { 1.0 },
                )
                .map_or(Nil, |p| p.into()),
            N::is_equal_approx => {
                Bool(b.position.is_equal_approx(v[0].aabb().position) && b.size.is_equal_approx(v[0].aabb().size))
            }
            N::abs => Aabb { position: b.position + b.size.min(Vector3::ZERO), size: b.size.abs() }.into(),
            N::get_center => b.center().into(),
            N::has_point => Bool(b.has_point(v[0].vec3())),
            N::intersects => Bool(b.intersects(v[0].aabb())),
            N::merge => b.merge(v[0].aabb()).into(),
            N::expand => b.expand(v[0].vec3()).into(),
            N::grow => b.grow(af(v, 0)).into(),
            N::has_volume => Bool(b.has_volume()),
            N::has_surface => Bool(b.size != Vector3::ZERO),
            N::get_endpoint => {
                let i = ai(v, 0, 0) as usize;
                b.corner(((i >> 2) & 1) | (i & 2) | ((i & 1) << 2)).into()
            }
            N::get_longest_axis_size => b.size.x.max(b.size.y).max(b.size.z).into(),
            N::get_volume => (b.size.x * b.size.y * b.size.z).into(),
            N::intersection => {
                let p = b.position.max(v[0].aabb().position);
                let e = b.end().min(v[0].aabb().end());
                if e.x < p.x || e.y < p.y || e.z < p.z {
                    Aabb::default().into()
                } else {
                    Aabb { position: p, size: e - p }.into()
                }
            }
            N::encloses => {
                let o = v[0].aabb();
                Bool(b.has_point(o.position) && b.has_point(o.end()))
            }
            _ => return None,
        }),
        Variant::Basis(b) => Some(match m {
            N::inverse => b.inverse().into(),
            N::transposed => b.transposed().into(),
            N::orthonormalized => b.orthonormalized().into(),
            N::get_euler => b.euler().into(),
            N::get_scale => b.scale().into(),
            N::get_rotation_quaternion => b.to_quat().into(),
            N::determinant => b.determinant().into(),
            N::rotated => Basis::from_axis_angle(v[0].vec3(), af(v, 1)).mul(b).into(),
            N::scaled => Basis::from_scale(v[0].vec3()).mul(b).into(),
            N::scaled_local => b.scaled_local(v[0].vec3()).into(),
            N::slerp => b.slerp(&v[0].basis(), af(v, 1)).into(),
            N::is_equal_approx => Bool(b.is_equal_approx(&v[0].basis())),
            _ => return None,
        }),
        Variant::Quaternion(q) => Some(match m {
            N::normalized => q.normalized().into(),
            N::inverse => q.inverse().into(),
            N::slerp => q.slerp(v[0].quat(), af(v, 1)).into(),
            N::get_euler => Basis::from_quat(*q).euler().into(),
            N::dot => q.dot(v[0].quat()).into(),
            N::angle_to => {
                let d = q.dot(v[0].quat());
                (d * d * 2.0 - 1.0).clamp(-1.0, 1.0).acos().into()
            }
            _ => return None,
        }),
        Variant::Transform3D(t) => Some(match m {
            N::affine_inverse => t.affine_inverse().into(),
            N::inverse => t.inverse().into(),
            N::orthonormalized => Transform3D::new(t.basis.orthonormalized(), t.origin).into(),
            N::looking_at => t
                .looking_at(
                    v[0].vec3(),
                    v.get(1).map_or(Vector3::UP, |u| u.vec3()),
                    v.get(2).is_some_and(|b| b.truthy()),
                )
                .into(),
            N::translated => Transform3D::new(t.basis, t.origin + v[0].vec3()).into(),
            N::translated_local => Transform3D::new(t.basis, t.xform(v[0].vec3())).into(),
            N::interpolate_with => t.interpolate(&v[0].xf3(), af(v, 1)).into(),
            N::is_equal_approx => Bool(t.is_equal_approx(&v[0].xf3())),
            N::rotated => Transform3D::new(Basis::from_axis_angle(v[0].vec3(), af(v, 1)), Vector3::ZERO).mul(t).into(),
            N::rotated_local => {
                t.mul(&Transform3D::new(Basis::from_axis_angle(v[0].vec3(), af(v, 1)), Vector3::ZERO)).into()
            }
            N::scaled => Transform3D::new(Basis::from_scale(v[0].vec3()), Vector3::ZERO).mul(t).into(),
            N::scaled_local => Transform3D::new(t.basis.scaled_local(v[0].vec3()), t.origin).into(),
            _ => return None,
        }),
        Variant::Transform2D(t) => Some(match m {
            N::affine_inverse | N::inverse => t.affine_inverse().into(),
            N::get_rotation => t.rotation().into(),
            N::get_scale => t.scale().into(),
            N::get_origin => t.origin.into(),
            N::basis_xform => t.basis_xform(v[0].vec2()).into(),
            _ => return None,
        }),
        RID(r) => Some(match m {
            N::is_valid => Bool(*r != 0),
            N::get_id => Int(*r as i64),
            _ => return None,
        }),
        t => packed!(t, p => pack_call(p, m, v), None),
    }
}
impl Variant {
    fn vec_is_empty(&self) -> bool {
        matches!(self, Array(a) if a.borrow().is_empty())
    }
}

pub fn ctor(t: VT, v: &[Variant]) -> Variant {
    match (t, v.len()) {
        (_, 0) => dv(t),
        (VT::Color, 1) => match &v[0] {
            String(s) => Color::from_html(s)
                .unwrap_or(match &**s {
                    "white" => Color::WHITE,
                    "red" => Color::new(1.0, 0.0, 0.0, 1.0),
                    _ => Color::default(),
                })
                .into(),
            x => conv(x.clone(), t),
        },
        (VT::Color, 2) => {
            let c = v[0].color();
            Color::new(c.r, c.g, c.b, af(v, 1)).into()
        }
        (VT::Color, n) => Color::new(af(v, 0), af(v, 1), af(v, 2), if n > 3 { af(v, 3) } else { 1.0 }).into(),
        (VT::Callable, 2) => crate::object::method_ref(&v[0], v[1].name()),
        (VT::Signal, 2) => v[0].obj().map_or(Nil, |o| Signal(o.clone(), v[1].name())),
        (VT::Dictionary | VT::Array, 1) => conv(duplicate(&v[0], false), t),
        (_, 1) => {
            let r = conv(v[0].clone(), t);
            if r.ty() >= VT::PackedByteArray {
                duplicate(&r, false)
            } else {
                r
            }
        }
        (VT::Vector2, 2) => Vector2::new(af(v, 0), af(v, 1)).into(),
        (VT::Vector2i, 2) => Vector2i::new(v[0].int() as i32, v[1].int() as i32).into(),
        (VT::Vector3, 3) => Vector3::new(af(v, 0), af(v, 1), af(v, 2)).into(),
        (VT::Vector3i, 3) => Vector3i::new(v[0].int() as i32, v[1].int() as i32, v[2].int() as i32).into(),
        (VT::Vector4, 4) => Variant::Vector4(Vector4::new(af(v, 0), af(v, 1), af(v, 2), af(v, 3))),
        (VT::Rect2, 2) => Rect2::from(v[0].vec2(), v[1].vec2()).into(),
        (VT::Rect2, 4) => Rect2::new(af(v, 0), af(v, 1), af(v, 2), af(v, 3)).into(),
        (VT::Rect2i, 2) => Rect2i { position: v[0].vec2i(), size: v[1].vec2i() }.into(),
        (VT::Rect2i, 4) => Rect2i {
            position: Vector2i::new(v[0].int() as i32, v[1].int() as i32),
            size: Vector2i::new(v[2].int() as i32, v[3].int() as i32),
        }
        .into(),
        (VT::AABB, 6) => Aabb {
            position: Vector3::new(af(v, 0), af(v, 1), af(v, 2)),
            size: Vector3::new(af(v, 3), af(v, 4), af(v, 5)),
        }
        .into(),
        (VT::AABB, 2) => Aabb { position: v[0].vec3(), size: v[1].vec3() }.into(),
        (VT::Basis, 3) => Basis::from_columns(v[0].vec3(), v[1].vec3(), v[2].vec3()).into(),
        (VT::Basis, 2) => Basis::from_axis_angle(v[0].vec3(), af(v, 1)).into(),
        (VT::Quaternion, 2) => {
            if let Variant::Vector3(x) = &v[0] {
                if let Variant::Vector3(y) = &v[1] {
                    let c = x.cross(*y);
                    Quaternion::new(c.x, c.y, c.z, 1.0 + x.dot(*y)).normalized().into()
                } else {
                    Quaternion::from_axis_angle(*x, af(v, 1)).into()
                }
            } else {
                Nil
            }
        }
        (VT::Quaternion, 4) => Quaternion::new(af(v, 0), af(v, 1), af(v, 2), af(v, 3)).into(),
        (VT::Transform3D, 2) => Transform3D::new(v[0].basis(), v[1].vec3()).into(),
        (VT::Transform3D, 4) => {
            Transform3D::new(Basis::from_columns(v[0].vec3(), v[1].vec3(), v[2].vec3()), v[3].vec3()).into()
        }
        (VT::Transform2D, 2) => Transform2D::from_rot_scale(af(v, 0), Vector2::ONE, v[1].vec2()).into(),
        (VT::Transform2D, 3) => Transform2D { x: v[0].vec2(), y: v[1].vec2(), origin: v[2].vec2() }.into(),
        (VT::Transform2D, 4) => Transform2D::from_rot_scale(af(v, 0), v[1].vec2(), v[3].vec2()).into(),
        (VT::Plane, 2) => {
            let n = v[0].vec3();
            Plane { normal: n, d: if let Variant::Vector3(p) = &v[1] { n.dot(*p) } else { af(v, 1) } }.into()
        }
        (VT::Plane, 4) => Plane { normal: Vector3::new(af(v, 0), af(v, 1), af(v, 2)), d: af(v, 3) }.into(),
        _ => {
            err(&format!("no constructor {t:?} with {} arguments", v.len()));
            Nil
        }
    }
}
pub fn bconst(t: VT, n: &str) -> Variant {
    let v = |x, y, z| -> Variant { Vector3::new(x, y, z).into() };
    match (t, n) {
        (VT::Vector3, "FORWARD") => v(0.0, 0.0, -1.0),
        (VT::Vector3, "BACK") => v(0.0, 0.0, 1.0),
        (VT::Vector3, "UP") => v(0.0, 1.0, 0.0),
        (VT::Vector3, "DOWN") => v(0.0, -1.0, 0.0),
        (VT::Vector3, "LEFT") => v(-1.0, 0.0, 0.0),
        (VT::Vector3, "RIGHT") => v(1.0, 0.0, 0.0),
        (VT::Vector3, "ONE") => v(1.0, 1.0, 1.0),
        (VT::Vector3, "INF") => v(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        (VT::Vector3i, "MAX") => Vector3i::splat(i32::MAX).into(),
        (VT::Vector3i, "MIN") => Vector3i::splat(i32::MIN).into(),
        (VT::Vector3i, "ONE") => Vector3i::splat(1).into(),
        (VT::Vector2, "ONE") => Vector2::ONE.into(),
        (VT::Vector2, "UP") => Vector2::new(0.0, -1.0).into(),
        (VT::Vector2, "DOWN") => Vector2::new(0.0, 1.0).into(),
        (VT::Vector2, "LEFT") => Vector2::new(-1.0, 0.0).into(),
        (VT::Vector2, "RIGHT") => Vector2::new(1.0, 0.0).into(),
        (VT::Vector2, "INF") => Vector2::splat(f32::INFINITY).into(),
        (VT::Vector2i, "ONE") => Vector2i::splat(1).into(),
        (VT::Vector2i, "UP") => Vector2i::new(0, -1).into(),
        (VT::Vector2i, "DOWN") => Vector2i::new(0, 1).into(),
        (VT::Vector2i, "LEFT") => Vector2i::new(-1, 0).into(),
        (VT::Vector2i, "RIGHT") => Vector2i::new(1, 0).into(),
        (VT::Color, "WHITE") => Color::WHITE.into(),
        (VT::Color, "BLACK") => Color::default().into(),
        (VT::Color, "TRANSPARENT") => Color::new(1.0, 1.0, 1.0, 0.0).into(),
        (VT::Color, "RED") => Color::new(1.0, 0.0, 0.0, 1.0).into(),
        (VT::Color, "GREEN") => Color::new(0.0, 1.0, 0.0, 1.0).into(),
        (VT::Color, "YELLOW") => Color::new(1.0, 1.0, 0.0, 1.0).into(),
        (_, "ZERO" | "IDENTITY") => dv(t),
        _ => {
            err(&format!("unknown constant {t:?}.{n}"));
            dv(t)
        }
    }
}
pub fn bstatic(t: VT, m: Name, v: &[Variant]) -> Variant {
    match (t, m) {
        (VT::Basis, N::from_scale) => Basis::from_scale(v[0].vec3()).into(),
        (VT::Basis, N::from_euler) => Basis::from_euler(v[0].vec3()).into(),
        (VT::Basis, N::looking_at) => Basis::looking_at(
            v[0].vec3(),
            v.get(1).map_or(Vector3::UP, |u| u.vec3()),
            v.get(2).is_some_and(|b| b.truthy()),
        )
        .into(),
        (VT::Quaternion, N::from_euler) => Basis::from_euler(v[0].vec3()).to_quat().into(),
        (VT::Vector2, N::from_angle) => Vector2::new(af(v, 0).cos(), af(v, 0).sin()).into(),
        (VT::Color, N::from_hsv) => from_hsv(af(v, 0), af(v, 1), af(v, 2), v.get(3).map_or(1.0, |x| x.f32())).into(),
        (VT::Color, N::html) => v[0].color().into(),
        (VT::Color, N::from_string) => Color::from_html(&v[0].str()).unwrap_or(v[1].color()).into(),
        (VT::String, N::chr) => char::from_u32(v[0].int() as u32).map_or("".into(), |c| c.to_string().into()),
        (VT::String, N::num) => ftext(v[0].float()).into(),
        (VT::String, N::num_int64) => v[0].text().into(),
        _ => {
            err(&format!("unknown static {t:?}.{m}"));
            Nil
        }
    }
}
impl PartialOrd for VT {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        (*self as u8).partial_cmp(&(*o as u8))
    }
}

/// Global functions callable from scripts.
#[allow(non_snake_case)]
pub mod gf {
    use super::*;
    macro_rules! f1 { ($($n:ident = $e:expr),+ $(,)?) => { $(pub fn $n(a: &[Variant]) -> Variant { let f: fn(f64) -> f64 = $e; Float(f(a[0].float())) })+ }; }
    macro_rules! f2 { ($($n:ident = $e:expr),+ $(,)?) => { $(pub fn $n(a: &[Variant]) -> Variant { let f: fn(f64, f64) -> f64 = $e; Float(f(a[0].float(), a[1].float())) })+ }; }
    macro_rules! i2 { ($($n:ident = $e:expr),+ $(,)?) => { $(pub fn $n(a: &[Variant]) -> Variant { let f: fn(i64, i64) -> i64 = $e; Int(f(a[0].int(), a[1].int())) })+ }; }
    f1! { sin = f64::sin, cos = f64::cos, tan = f64::tan, asin = f64::asin, acos = f64::acos, atan = f64::atan, sqrt = f64::sqrt, exp = f64::exp, log = f64::ln, absf = f64::abs, floorf = f64::floor, ceilf = f64::ceil, roundf = f64::round,
    signf = |x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }, deg_to_rad = f64::to_radians, rad_to_deg = f64::to_degrees, linear_to_db = |x| x.ln() * 8.685_889_638_065_037, db_to_linear = |x| (x * 0.115_129_254_649_702_28).exp(), sinh = f64::sinh, cosh = f64::cosh, tanh = f64::tanh }
    f2! { atan2 = f64::atan2, pow = f64::powf, fmod = |a, b| a % b, fposmod = |a, b| { let r = a % b; if (r < 0.0 && b > 0.0) || (r > 0.0 && b < 0.0) { r + b } else { r } }, maxf = f64::max, minf = f64::min, snappedf = |v, s| if s != 0.0 { (v / s + 0.5).floor() * s } else { v }, pingpong = |v, l| if l != 0.0 { let f = ((v - l) / (l * 2.0)).rem_euclid(1.0); (f * l * 2.0 - l).abs() } else { 0.0 } }
    i2! { posmod = |a, b| if b == 0 { 0 } else { let r = a % b; if (r < 0 && b > 0) || (r > 0 && b < 0) { r + b } else { r } }, maxi = i64::max, mini = i64::min }
    pub fn floori(a: &[Variant]) -> Variant {
        Int(a[0].float().floor() as i64)
    }
    pub fn ceili(a: &[Variant]) -> Variant {
        Int(a[0].float().ceil() as i64)
    }
    pub fn roundi(a: &[Variant]) -> Variant {
        Int(a[0].float().round() as i64)
    }
    pub fn absi(a: &[Variant]) -> Variant {
        Int(a[0].int().abs())
    }
    pub fn signi(a: &[Variant]) -> Variant {
        Int(a[0].int().signum())
    }
    fn gen1(a: &Variant, m: Name, f: fn(f64) -> f64, i: fn(i64) -> i64) -> Variant {
        match a {
            Int(x) => Int(i(*x)),
            Float(x) => Float(f(*x)),
            v => call_builtin(v, m, &[]).unwrap_or_default(),
        }
    }
    pub fn abs(a: &[Variant]) -> Variant {
        gen1(&a[0], N::abs, f64::abs, i64::abs)
    }
    pub fn floor(a: &[Variant]) -> Variant {
        gen1(&a[0], N::floor, f64::floor, |x| x)
    }
    pub fn ceil(a: &[Variant]) -> Variant {
        gen1(&a[0], N::ceil, f64::ceil, |x| x)
    }
    pub fn round(a: &[Variant]) -> Variant {
        gen1(&a[0], N::round, f64::round, |x| x)
    }
    pub fn sign(a: &[Variant]) -> Variant {
        gen1(
            &a[0],
            N::sign,
            |x| {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            },
            i64::signum,
        )
    }
    pub fn snapped(a: &[Variant]) -> Variant {
        match (&a[0], &a[1]) {
            (Int(_), Int(_)) => Int(snappedf(a).int()),
            (Int(_) | Float(_), _) => snappedf(a),
            (v, _) => call_builtin(v, N::snapped, &a[1..]).unwrap_or_default(),
        }
    }
    pub fn clampf(a: &[Variant]) -> Variant {
        let v = a[0].float();
        Float(if v < a[1].float() {
            a[1].float()
        } else if v > a[2].float() {
            a[2].float()
        } else {
            v
        })
    }
    pub fn clampi(a: &[Variant]) -> Variant {
        let v = a[0].int();
        Int(if v < a[1].int() {
            a[1].int()
        } else if v > a[2].int() {
            a[2].int()
        } else {
            v
        })
    }
    pub fn clamp(a: &[Variant]) -> Variant {
        if lt(&a[0], &a[1]) {
            a[1].clone()
        } else if gt(&a[0], &a[2]) {
            a[2].clone()
        } else {
            a[0].clone()
        }
    }
    pub fn max(a: &[Variant]) -> Variant {
        a.iter().skip(1).fold(a[0].clone(), |m, x| if gt(x, &m) { x.clone() } else { m })
    }
    pub fn min(a: &[Variant]) -> Variant {
        a.iter().skip(1).fold(a[0].clone(), |m, x| if lt(x, &m) { x.clone() } else { m })
    }
    pub fn lerpf(a: &[Variant]) -> Variant {
        let (x, y, t) = (a[0].float(), a[1].float(), a[2].float());
        Float(x + (y - x) * t)
    }
    pub fn lerp(a: &[Variant]) -> Variant {
        match &a[0] {
            Int(_) | Float(_) => lerpf(a),
            Variant::Basis(_) | Variant::Quaternion(_) => call_builtin(&a[0], N::slerp, &a[1..]).unwrap_or_default(),
            Variant::Transform3D(_) => call_builtin(&a[0], N::interpolate_with, &a[1..]).unwrap_or_default(),
            v => call_builtin(v, N::lerp, &a[1..]).unwrap_or_default(),
        }
    }
    pub fn inverse_lerp(a: &[Variant]) -> Variant {
        let (x, y, v) = (a[0].float(), a[1].float(), a[2].float());
        Float((v - x) / (y - x))
    }
    pub fn remap(a: &[Variant]) -> Variant {
        let t = inverse_lerp(&[a[1].clone(), a[2].clone(), a[0].clone()]);
        lerpf(&[a[3].clone(), a[4].clone(), t])
    }
    pub fn smoothstep(a: &[Variant]) -> Variant {
        let (x, y, v) = (a[0].float(), a[1].float(), a[2].float());
        let s = ((v - x) / (y - x)).clamp(0.0, 1.0);
        Float(s * s * (3.0 - 2.0 * s))
    }
    pub fn move_toward(a: &[Variant]) -> Variant {
        let (x, y, d) = (a[0].float(), a[1].float(), a[2].float());
        Float(if (y - x).abs() <= d { y } else { x + (y - x).signum() * d })
    }
    fn angle_difference(x: f64, y: f64) -> f64 {
        let t = std::f64::consts::TAU;
        let d = (y - x) % t;
        (2.0 * d) % t - d
    }
    pub fn lerp_angle(a: &[Variant]) -> Variant {
        Float(a[0].float() + angle_difference(a[0].float(), a[1].float()) * a[2].float())
    }
    pub fn wrapf(a: &[Variant]) -> Variant {
        let (v, l, h) = (a[0].float(), a[1].float(), a[2].float());
        let r = h - l;
        Float(if r == 0.0 { l } else { v - r * ((v - l) / r).floor() })
    }
    pub fn wrapi(a: &[Variant]) -> Variant {
        let (v, l, h) = (a[0].int(), a[1].int(), a[2].int());
        let r = h - l;
        Int(if r == 0 { l } else { l + (v - l).rem_euclid(r) })
    }
    pub fn is_equal_approx(a: &[Variant]) -> Variant {
        let (x, y) = (a[0].float(), a[1].float());
        Bool(x == y || (x - y).abs() < (1e-5 * x.abs()).max(1e-5))
    }
    pub fn is_zero_approx(a: &[Variant]) -> Variant {
        Bool(a[0].float().abs() < 1e-5)
    }
    pub fn is_nan(a: &[Variant]) -> Variant {
        Bool(a[0].float().is_nan())
    }
    pub fn is_inf(a: &[Variant]) -> Variant {
        Bool(a[0].float().is_infinite())
    }
    pub fn is_finite(a: &[Variant]) -> Variant {
        Bool(a[0].float().is_finite())
    }
    pub fn typeof_(a: &[Variant]) -> Variant {
        Int(a[0].ty() as i64)
    }
    pub fn str(a: &[Variant]) -> Variant {
        a.iter().map(|v| v.text()).collect::<Str>().into()
    }
    pub fn len(a: &[Variant]) -> Variant {
        call_builtin(&a[0], if matches!(a[0], String(_) | StringName(_)) { N::length } else { N::size }, &[])
            .unwrap_or_default()
    }
    pub fn range(a: &[Variant]) -> Variant {
        irange(a).collect::<Vec<_>>().into()
    }
    pub fn char(a: &[Variant]) -> Variant {
        bstatic(VT::String, N::chr, a)
    }
    pub fn ord(a: &[Variant]) -> Variant {
        Int(a[0].str().chars().next().map_or(0, |c| c as i64))
    }
    pub fn convert(a: &[Variant]) -> Variant {
        conv(a[0].clone(), VT::from_u8(a[1].int() as u8))
    }
    pub fn type_convert(a: &[Variant]) -> Variant {
        convert(a)
    }
    pub fn randf(_: &[Variant]) -> Variant {
        Float(crate::rand::unit())
    }
    pub fn randi(_: &[Variant]) -> Variant {
        Int(crate::rand::next() as i64)
    }
    pub fn randf_range(a: &[Variant]) -> Variant {
        let (x, y) = (a[0].float(), a[1].float());
        Float(crate::rand::with(|p| p.double()) * (y - x) + x)
    }
    pub fn randi_range(a: &[Variant]) -> Variant {
        Int(crate::rand::with(|p| p.range(a[0].int(), a[1].int())))
    }
    pub fn randomize(_: &[Variant]) -> Variant {
        Nil
    }
    pub fn seed(a: &[Variant]) -> Variant {
        crate::rand::seed(a[0].int() as u64);
        Nil
    }
    fn join(a: &[Variant], s: &str) -> Str {
        a.iter().map(|v| v.text()).collect::<Vec<_>>().join(s)
    }
    pub fn print(a: &[Variant]) -> Variant {
        println!("{}", join(a, ""));
        Nil
    }
    pub fn prints(a: &[Variant]) -> Variant {
        println!("{}", join(a, " "));
        Nil
    }
    pub fn print_rich(a: &[Variant]) -> Variant {
        print(a)
    }
    pub fn printerr(a: &[Variant]) -> Variant {
        eprintln!("{}", join(a, ""));
        Nil
    }
    pub fn print_verbose(_: &[Variant]) -> Variant {
        Nil
    }
    pub fn print_debug(a: &[Variant]) -> Variant {
        print(a)
    }
    pub fn push_error(a: &[Variant]) -> Variant {
        eprintln!("ERROR: {}", join(a, ""));
        Nil
    }
    pub fn push_warning(a: &[Variant]) -> Variant {
        if crate::verbose() {
            eprintln!("WARNING: {}", join(a, ""));
        }
        Nil
    }
    pub fn error_string(a: &[Variant]) -> Variant {
        format!("error {}", a[0].int()).into()
    }
    pub fn weakref(a: &[Variant]) -> Variant {
        a[0].clone()
    }
    pub fn is_instance_of(a: &[Variant]) -> Variant {
        Bool(crate::object::is_instance_of(&a[0], &a[1]))
    }
    pub fn instance_from_id(_: &[Variant]) -> Variant {
        Nil
    }
    pub fn hash(a: &[Variant]) -> Variant {
        let mut h = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(&a[0], &mut h);
        Int(std::hash::Hasher::finish(&h) as u32 as i64)
    }
    pub fn var_to_str(a: &[Variant]) -> Variant {
        format!("{:?}", a[0]).into()
    }
    pub fn is_same(a: &[Variant]) -> Variant {
        Bool(a[0] == a[1])
    }
}
/// Calls a global function by name, for dynamic call sites.
pub fn call_global(n: Name, a: &[Variant]) -> Option<Variant> {
    Some(match n {
        N::str => gf::str(a),
        N::len => gf::len(a),
        N::range => gf::range(a),
        N::print => gf::print(a),
        N::randf => gf::randf(a),
        N::randi => gf::randi(a),
        N::randi_range => gf::randi_range(a),
        N::randf_range => gf::randf_range(a),
        N::abs => gf::abs(a),
        N::min => gf::min(a),
        N::max => gf::max(a),
        N::floor => gf::floor(a),
        N::ceil => gf::ceil(a),
        N::round => gf::round(a),
        N::clamp => gf::clamp(a),
        N::is_instance_valid => Bool(a[0].obj().is_some()),
        N::typeof_ => gf::typeof_(a),
        N::push_error => gf::push_error(a),
        N::push_warning => gf::push_warning(a),
        _ => return None,
    })
}

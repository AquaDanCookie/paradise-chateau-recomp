//! Operators and conversions with the scripting language's semantics.
use crate::err;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cmp::Ordering;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

fn bad(op: &str, a: &Variant, b: &Variant) -> Variant {
    err(&format!("invalid operands '{:?}' and '{:?}' for '{op}'", a.ty(), b.ty()));
    Nil
}

macro_rules! arith {
    ($f:ident, $op:tt, $s:literal, $int:ident, $v1:ident, $v2:ident => $extra:expr) => {
        pub fn $f($v1: &Variant, $v2: &Variant) -> Variant {
            match ($v1, $v2) {
                (Int(a), Int(b)) => Int(a.$int(*b)),
                (Float(a), Float(b)) => Float(a $op b), (Int(a), Float(b)) => Float(*a as f64 $op b), (Float(a), Int(b)) => Float(a $op *b as f64),
                (Variant::Vector3(a), Variant::Vector3(b)) => Variant::Vector3(*a $op *b), (Variant::Vector2(a), Variant::Vector2(b)) => Variant::Vector2(*a $op *b),
                (Variant::Vector2i(a), Variant::Vector2i(b)) => Variant::Vector2i(*a $op *b), (Variant::Vector3i(a), Variant::Vector3i(b)) => Variant::Vector3i(*a $op *b),
                (Variant::Vector4(a), Variant::Vector4(b)) => Variant::Vector4(*a $op *b),
                _ => $extra,
            }
        }
    };
}
arith!(add, +, "+", wrapping_add, a, b => match (a, b) {
    (String(_) | StringName(_), String(_) | StringName(_) | NodePath(_)) => { let mut s = a.text(); s += &b.str(); s.into() }
    (Array(x), Array(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); v.into() }
    (Variant::Color(x), Variant::Color(y)) => Color::new(x.r + y.r, x.g + y.g, x.b + y.b, x.a + y.a).into(),
    (PackedStringArray(x), PackedStringArray(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); v.into() }
    (PackedInt32Array(x), PackedInt32Array(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); v.into() }
    (PackedVector3Array(x), PackedVector3Array(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); v.into() }
    (PackedVector2Array(x), PackedVector2Array(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); v.into() }
    _ => bad("+", a, b),
});
arith!(sub, -, "-", wrapping_sub, a, b => match (a, b) {
    (Variant::Color(x), Variant::Color(y)) => Color::new(x.r - y.r, x.g - y.g, x.b - y.b, x.a - y.a).into(),
    _ => bad("-", a, b),
});
arith!(mul, *, "*", wrapping_mul, a, b => match (a, b) {
    (Variant::Vector3(v), Int(_) | Float(_)) => (*v * b.f32()).into(), (Int(_) | Float(_), Variant::Vector3(v)) => (*v * a.f32()).into(),
    (Variant::Vector2(v), Int(_) | Float(_)) => (*v * b.f32()).into(), (Int(_) | Float(_), Variant::Vector2(v)) => (*v * a.f32()).into(),
    (Variant::Vector4(v), Int(_) | Float(_)) => Variant::Vector4(*v * b.f32()),
    (Variant::Vector2i(v), Int(i)) | (Int(i), Variant::Vector2i(v)) => (*v * *i as i32).into(), (Variant::Vector2i(v), Float(f)) | (Float(f), Variant::Vector2i(v)) => (v.to_f() * *f as f32).into(),
    (Variant::Vector3i(v), Int(i)) | (Int(i), Variant::Vector3i(v)) => (*v * *i as i32).into(),
    (Variant::Color(x), Variant::Color(y)) => x.mul(*y).into(),
    (Variant::Color(x), Int(_) | Float(_)) => { let f = b.f32(); Color::new(x.r * f, x.g * f, x.b * f, x.a * f).into() }
    (Variant::Transform3D(t), Variant::Vector3(v)) => t.xform(*v).into(), (Variant::Transform3D(t), Variant::Transform3D(u)) => t.mul(u).into(),
    (Variant::Transform3D(t), AABB(x)) => t.xform_aabb(**x).into(), (Variant::Vector3(v), Variant::Transform3D(t)) => t.basis.xform_inv(*v - t.origin).into(),
    (Variant::Transform3D(t), PackedVector3Array(p)) => p.borrow().iter().map(|v| t.xform(*v)).collect::<Vec<_>>().into(),
    (Variant::Basis(t), Variant::Vector3(v)) => t.xform(*v).into(), (Variant::Vector3(v), Variant::Basis(t)) => t.xform_inv(*v).into(), (Variant::Basis(t), Variant::Basis(u)) => t.mul(u).into(),
    (Variant::Basis(t), Float(_) | Int(_)) => { let f = b.f32(); Basis { rows: t.rows.map(|r| r * f) }.into() }
    (Variant::Quaternion(q), Variant::Vector3(v)) => q.xform(*v).into(), (Variant::Quaternion(q), Variant::Quaternion(r)) => q.mul(*r).into(),
    (Variant::Transform2D(t), Variant::Vector2(v)) => t.xform(*v).into(), (Variant::Transform2D(t), Variant::Transform2D(u)) => t.mul(u).into(), (Variant::Transform2D(t), Variant::Rect2(r)) => t.xform_rect(*r).into(),
    (Variant::Transform2D(t), PackedVector2Array(p)) => p.borrow().iter().map(|v| t.xform(*v)).collect::<Vec<_>>().into(),
    (Variant::Vector2(v), Variant::Transform2D(t)) => t.affine_inverse().xform(*v).into(),
    _ => bad("*", a, b),
});
pub fn div(a: &Variant, b: &Variant) -> Variant {
    match (a, b) {
        (Int(_), Int(0)) => {
            err("division by zero");
            Int(0)
        }
        (Int(a), Int(b)) => Int(a.wrapping_div(*b)),
        (Int(_) | Float(_), Int(_) | Float(_)) => Float(a.float() / b.float()),
        (Variant::Vector3(v), Variant::Vector3(w)) => (*v / *w).into(),
        (Variant::Vector3(v), Int(_) | Float(_)) => (*v / b.f32()).into(),
        (Variant::Vector2(v), Variant::Vector2(w)) => (*v / *w).into(),
        (Variant::Vector2(v), Int(_) | Float(_)) => (*v / b.f32()).into(),
        (Variant::Vector2(v), Variant::Vector2i(w)) => (*v / w.to_f()).into(),
        (Variant::Vector2i(v), Int(i)) if *i != 0 => Vector2i::new(v.x / *i as i32, v.y / *i as i32).into(),
        (Variant::Vector2i(v), Float(f)) => (v.to_f() / *f as f32).into(),
        (Variant::Vector2i(v), Variant::Vector2i(w)) if w.x != 0 && w.y != 0 => {
            Vector2i::new(v.x / w.x, v.y / w.y).into()
        }
        (Variant::Color(c), Int(_) | Float(_)) => {
            let f = b.f32();
            Color::new(c.r / f, c.g / f, c.b / f, c.a / f).into()
        }
        _ => bad("/", a, b),
    }
}
pub fn rem(a: &Variant, b: &Variant) -> Variant {
    match (a, b) {
        (Int(_), Int(0)) => {
            err("modulo by zero");
            Int(0)
        }
        (Int(a), Int(b)) => Int(a.wrapping_rem(*b)),
        (Int(_) | Float(_), Int(_) | Float(_)) => Float(a.float() % b.float()),
        (String(s), _) => sprintf(s, b).into(),
        (StringName(s), _) => sprintf(s.as_str(), b).into(),
        (Variant::Vector2i(v), Variant::Vector2i(w)) if w.x != 0 && w.y != 0 => {
            Vector2i::new(v.x % w.x, v.y % w.y).into()
        }
        _ => bad("%", a, b),
    }
}
pub fn powv(a: &Variant, b: &Variant) -> Variant {
    match (a, b) {
        (Int(a), Int(b)) if *b >= 0 => Int(a.wrapping_pow(*b as u32)),
        _ => Float(a.float().powf(b.float())),
    }
}
pub fn band(a: &Variant, b: &Variant) -> Variant {
    Int(a.int() & b.int())
}
pub fn bor(a: &Variant, b: &Variant) -> Variant {
    Int(a.int() | b.int())
}
pub fn bxor(a: &Variant, b: &Variant) -> Variant {
    Int(a.int() ^ b.int())
}
pub fn shl(a: &Variant, b: &Variant) -> Variant {
    Int(a.int().wrapping_shl(b.int() as u32))
}
pub fn shr(a: &Variant, b: &Variant) -> Variant {
    Int(a.int().wrapping_shr(b.int() as u32))
}
pub fn bnot(a: &Variant) -> Variant {
    Int(!a.int())
}
pub fn neg(a: &Variant) -> Variant {
    match a {
        Int(i) => Int(-i),
        Float(f) => Float(-f),
        Variant::Vector2(v) => (-*v).into(),
        Variant::Vector3(v) => (-*v).into(),
        Variant::Vector2i(v) => (-*v).into(),
        Variant::Vector3i(v) => (-*v).into(),
        Variant::Quaternion(q) => Quaternion::new(-q.x, -q.y, -q.z, -q.w).into(),
        Variant::Plane(p) => Plane { normal: -p.normal, d: -p.d }.into(),
        _ => {
            err(&format!("cannot negate {:?}", a.ty()));
            Nil
        }
    }
}
pub fn eq(a: &Variant, b: &Variant) -> bool {
    a == b
}
pub fn ne(a: &Variant, b: &Variant) -> bool {
    a != b
}
pub fn cmp(a: &Variant, b: &Variant) -> Option<Ordering> {
    Some(match (a, b) {
        (Int(a), Int(b)) => a.cmp(b),
        (Int(_) | Float(_), Int(_) | Float(_)) => return a.float().partial_cmp(&b.float()),
        (Bool(a), Bool(b)) => a.cmp(b),
        (String(_) | StringName(_) | NodePath(_), String(_) | StringName(_) | NodePath(_)) => {
            a.str().chars().cmp(b.str().chars())
        }
        (Variant::Vector2(a), Variant::Vector2(b)) => return (a.x, a.y).partial_cmp(&(b.x, b.y)),
        (Variant::Vector2i(a), Variant::Vector2i(b)) => (a.x, a.y).cmp(&(b.x, b.y)),
        (Variant::Vector3(a), Variant::Vector3(b)) => return (a.x, a.y, a.z).partial_cmp(&(b.x, b.y, b.z)),
        (Variant::Vector3i(a), Variant::Vector3i(b)) => (a.x, a.y, a.z).cmp(&(b.x, b.y, b.z)),
        (Array(a), Array(b)) => {
            let (a, b) = (a.borrow(), b.borrow());
            for (x, y) in a.iter().zip(b.iter()) {
                let c = cmp(x, y)?;
                if c != Ordering::Equal {
                    return Some(c);
                }
            }
            a.len().cmp(&b.len())
        }
        _ => {
            bad("<", a, b);
            return None;
        }
    })
}
pub fn lt(a: &Variant, b: &Variant) -> bool {
    cmp(a, b) == Some(Ordering::Less)
}
pub fn le(a: &Variant, b: &Variant) -> bool {
    cmp(a, b).is_some_and(|c| c != Ordering::Greater)
}
pub fn gt(a: &Variant, b: &Variant) -> bool {
    cmp(a, b) == Some(Ordering::Greater)
}
pub fn ge(a: &Variant, b: &Variant) -> bool {
    cmp(a, b).is_some_and(|c| c != Ordering::Less)
}
/// `a in b`
pub fn has(a: &Variant, b: &Variant) -> bool {
    match b {
        Array(v) => v.borrow().iter().any(|x| x == a),
        Dictionary(d) => d.borrow().contains_key(a),
        String(s) | NodePath(s) => s.contains(&*a.str()),
        StringName(s) => s.as_str().contains(&*a.str()),
        Object(o) => crate::object::has_property(o, a.name()),
        Nil => {
            err("'in' used on null");
            false
        }
        v => packed!(v, p => p.borrow().iter().any(|x| x.to_v() == *a), false),
    }
}
/// Pattern equality for `match`: numbers and strings compare across their variants, other types must agree.
pub fn pat(v: &Variant, p: &Variant) -> bool {
    match (v, p) {
        (Nil, Nil) => true,
        (Nil, _) | (_, Nil) => v.is_null() && p.is_null(),
        _ => v == p,
    }
}
pub fn pat_arr(v: &Variant, n: usize, open: bool) -> bool {
    let l = match v {
        Array(a) => a.borrow().len(),
        v => packed!(v, a => a.borrow().len(), return false),
    };
    if open {
        l >= n
    } else {
        l == n
    }
}
pub fn pat_dict(v: &Variant, n: usize, open: bool) -> bool {
    matches!(v, Dictionary(d) if if open { d.borrow().len() >= n } else { d.borrow().len() == n })
}

pub fn cf(v: Variant) -> Variant {
    match v {
        Float(_) => v,
        _ => Float(v.float()),
    }
}
pub fn ci(v: Variant) -> Variant {
    match v {
        Int(_) => v,
        _ => Int(v.int()),
    }
}
/// Keeps an inferred numeric variable at the type it was declared with.
pub fn like(cur: &Variant, v: Variant) -> Variant {
    match (cur, &v) {
        (Float(_), Int(i)) => Float(*i as f64),
        (Int(_), Float(f)) => Int(*f as i64),
        (String(_), StringName(s)) => s.as_str().into(),
        (StringName(_), String(_)) => StringName(v.name()),
        _ => v,
    }
}
fn elems(v: &Variant) -> Option<Vec<Variant>> {
    match v {
        Array(a) => Some(a.borrow().clone()),
        v => packed!(v, a => Some(a.borrow().iter().map(|x| x.to_v()).collect()), None),
    }
}
fn pack<T: Elem>(v: &Variant) -> Variant {
    T::wrap(shared(elems(v).unwrap_or_default().iter().map(T::from_v).collect()))
}
pub fn conv(v: Variant, t: VT) -> Variant {
    if v.ty() == t {
        return v;
    }
    match t {
        VT::Bool => Bool(v.truthy()),
        VT::Int => Int(v.int()),
        VT::Float => Float(v.float()),
        VT::String => match v {
            Nil => "".into(),
            v => String(v.str()),
        },
        VT::StringName => StringName(v.name()),
        VT::NodePath => match v {
            Nil => NodePath("".into()),
            v => NodePath(v.str()),
        },
        VT::Vector2 => v.vec2().into(),
        VT::Vector2i => v.vec2i().into(),
        VT::Vector3 => v.vec3().into(),
        VT::Vector3i => v.vec3i().into(),
        VT::Vector4 => Variant::Vector4(v.vec4()),
        VT::Rect2 => v.rect().into(),
        VT::Rect2i => {
            let r = v.rect();
            Rect2i { position: r.position.to_i(), size: r.size.to_i() }.into()
        }
        VT::Color => v.color().into(),
        VT::Basis => v.basis().into(),
        VT::Quaternion => v.quat().into(),
        VT::Transform3D => v.xf3().into(),
        VT::Transform2D => v.xf2().into(),
        VT::AABB => v.aabb().into(),
        VT::Plane => match v {
            Variant::Plane(_) => v,
            _ => Plane::default().into(),
        },
        VT::Array => elems(&v).unwrap_or_default().into(),
        VT::Dictionary => match v {
            Dictionary(_) => v,
            _ => dict(vec![]),
        },
        VT::PackedByteArray => pack::<u8>(&v),
        VT::PackedInt32Array => pack::<i32>(&v),
        VT::PackedInt64Array => pack::<i64>(&v),
        VT::PackedFloat32Array => pack::<f32>(&v),
        VT::PackedFloat64Array => pack::<f64>(&v),
        VT::PackedStringArray => pack::<Rc<str>>(&v),
        VT::PackedVector2Array => pack::<Vector2>(&v),
        VT::PackedVector3Array => pack::<Vector3>(&v),
        VT::PackedColorArray => pack::<Color>(&v),
        VT::PackedVector4Array => pack::<Vector4>(&v),
        VT::RID => match v {
            RID(_) => v,
            _ => RID(0),
        },
        _ => v,
    }
}
/// Converts to an array whose elements all have type `t`, keeping the same array when it already matches.
pub fn carr(v: Variant, t: VT) -> Variant {
    match &v {
        Array(a) => {
            if a.borrow().iter().any(|e| e.ty() != t && t != VT::Object) {
                let n: Vec<_> = a.borrow().iter().map(|e| conv(e.clone(), t)).collect();
                *a.borrow_mut() = n;
            }
            v
        }
        _ => carr(conv(v, VT::Array), t),
    }
}
pub fn dict(v: Vec<(Variant, Variant)>) -> Variant {
    Dictionary(shared(v.into_iter().collect()))
}
pub fn edict(v: &[(&str, i64)]) -> Variant {
    dict(v.iter().map(|(k, i)| ((*k).into(), Int(*i))).collect())
}
/// Default value for a declared type.
pub fn dv(t: VT) -> Variant {
    match t {
        VT::Nil | VT::Object => Nil,
        VT::Array => Variant::from(Vec::<Variant>::new()),
        VT::Callable => Variant::Callable(Rc::new(crate::object::Callable::Null)),
        VT::Signal => Nil,
        t => conv(Nil, t),
    }
}

pub fn sprintf(f: &str, a: &Variant) -> String {
    let args = match a {
        Array(v) => v.borrow().clone(),
        v => vec![v.clone()],
    };
    let mut args = args.into_iter();
    let mut out = String::new();
    let mut c = f.chars().peekable();
    while let Some(ch) = c.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        let (mut zero, mut left, mut plus) = (false, false, false);
        let (mut width, mut prec): (usize, Option<usize>) = (0, None);
        loop {
            let Some(k) = c.next() else { break };
            match k {
                '%' => {
                    out.push('%');
                    break;
                }
                '+' => plus = true,
                '-' => left = true,
                '0' if width == 0 && prec.is_none() => zero = true,
                '.' => prec = Some(0),
                '*' => {
                    let n = args.next().unwrap_or_default().int() as usize;
                    if prec.is_some() {
                        prec = Some(n)
                    } else {
                        width = n
                    }
                }
                '0'..='9' => {
                    let d = k as usize - 48;
                    match &mut prec {
                        Some(p) => *p = *p * 10 + d,
                        None => width = width * 10 + d,
                    }
                }
                's' | 'd' | 'f' | 'x' | 'X' | 'c' | 'o' | 'v' => {
                    let Some(v) = args.next() else {
                        err("not enough arguments for format string");
                        break;
                    };
                    let mut s = match k {
                        'd' => v.int().abs().to_string(),
                        'f' => format!("{:.*}", prec.unwrap_or(6), v.float().abs()),
                        'x' => format!("{:x}", v.int()),
                        'X' => format!("{:X}", v.int()),
                        'o' => format!("{:o}", v.int()),
                        'c' => match &v {
                            Int(i) => char::from_u32(*i as u32).unwrap_or(' ').to_string(),
                            v => v.text(),
                        },
                        _ => v.text(),
                    };
                    let sign = if matches!(k, 'd' | 'f') {
                        if v.float() < 0.0 {
                            "-"
                        } else if plus {
                            "+"
                        } else {
                            ""
                        }
                    } else {
                        ""
                    };
                    let n = s.chars().count() + sign.len();
                    let pad = width.saturating_sub(n);
                    if left {
                        s = format!("{sign}{s}{}", " ".repeat(pad));
                    } else if zero && k != 's' {
                        s = format!("{sign}{}{s}", "0".repeat(pad));
                    } else {
                        s = format!("{}{sign}{s}", " ".repeat(pad));
                    }
                    out += &s;
                    break;
                }
                _ => {
                    err(&format!("unsupported format character '{k}'"));
                    break;
                }
            }
        }
    }
    out
}

pub enum It {
    Range(i64, i64, i64),
    Arr(Arr, usize),
    List(std::vec::IntoIter<Variant>),
    Floats(f64, f64),
}
impl Iterator for It {
    type Item = Variant;
    fn next(&mut self) -> Option<Variant> {
        match self {
            It::Range(a, b, s) => {
                if (*s > 0 && a < b) || (*s < 0 && a > b) {
                    let v = *a;
                    *a += *s;
                    Some(Int(v))
                } else {
                    None
                }
            }
            It::Arr(a, i) => {
                let v = a.borrow().get(*i).cloned();
                *i += 1;
                v
            }
            It::List(l) => l.next(),
            It::Floats(a, b) => {
                if a < b {
                    let v = *a;
                    *a += 1.0;
                    Some(Float(v))
                } else {
                    None
                }
            }
        }
    }
}
pub fn iter(v: &Variant) -> It {
    match v {
        Array(a) => It::Arr(a.clone(), 0),
        Int(n) => It::Range(0, *n, 1),
        Float(f) => It::Floats(0.0, *f),
        Dictionary(d) => It::List(d.borrow().keys().cloned().collect::<Vec<_>>().into_iter()),
        String(s) => It::List(s.chars().map(|c| Variant::from(c.to_string())).collect::<Vec<_>>().into_iter()),
        Variant::Vector2i(v) => It::Range(v.x as i64, v.y as i64, 1),
        v => match elems(v) {
            Some(l) => It::List(l.into_iter()),
            None => {
                err(&format!("cannot iterate over {:?}", v.ty()));
                It::Range(0, 0, 1)
            }
        },
    }
}
pub fn irange(a: &[Variant]) -> It {
    match a.len() {
        1 => It::Range(0, a[0].int(), 1),
        2 => It::Range(a[0].int(), a[1].int(), 1),
        _ => It::Range(a[0].int(), a[1].int(), a[2].int()),
    }
}

fn at(i: i64, n: usize) -> Option<usize> {
    let k = if i < 0 { i + n as i64 } else { i };
    (k >= 0 && (k as usize) < n).then_some(k as usize)
}
pub fn ix(a: &Variant, i: &Variant) -> Variant {
    match (a, i) {
        (Array(v), _) => {
            let v = v.borrow();
            match at(i.int(), v.len()) {
                Some(k) => v[k].clone(),
                None => {
                    err(&format!("index {} out of bounds (size {})", i.int(), v.len()));
                    Nil
                }
            }
        }
        (Dictionary(d), _) => match d.borrow().get(i) {
            Some(v) => v.clone(),
            None => {
                err(&format!("no key {i:?} in dictionary"));
                Nil
            }
        },
        (String(s), Int(k)) => {
            let n = s.chars().count();
            at(*k, n).and_then(|k| s.chars().nth(k)).map_or(Nil, |c| c.to_string().into())
        }
        (Variant::Vector2(v), Int(k)) => Float(if *k == 0 { v.x } else { v.y } as f64),
        (Variant::Vector3(v), Int(k)) => Float(v.get(*k as usize) as f64),
        (Variant::Vector2i(v), Int(k)) => Int(if *k == 0 { v.x } else { v.y } as i64),
        (Variant::Vector3i(v), Int(k)) => Int([v.x, v.y, v.z][*k as usize % 3] as i64),
        (Variant::Basis(b), Int(k)) => b.col(*k as usize).into(),
        (Variant::Color(c), Int(k)) => Float(c.arr()[*k as usize & 3] as f64),
        (Object(_), String(_) | StringName(_)) => crate::object::get(a, i.name()),
        (_, String(_) | StringName(_)) => crate::object::get(a, i.name()),
        (v, _) => {
            packed!(v, p => { let p = p.borrow(); match at(i.int(), p.len()) { Some(k) => p[k].to_v(), None => { err(&format!("index {} out of bounds (size {})", i.int(), p.len())); Nil } } }, bad("[]", a, i))
        }
    }
}
fn put<T: Elem>(p: &Shared<Vec<T>>, i: &Variant, v: Variant) {
    let n = p.borrow().len();
    match at(i.int(), n) {
        Some(k) => p.borrow_mut()[k] = T::from_v(&v),
        None => err(&format!("index {} out of bounds (size {n})", i.int())),
    }
}
/// Stores into a container. Returns true when `a` is a value type that must be written back to its owner.
pub fn set_ix(a: &mut Variant, i: &Variant, v: Variant) -> bool {
    match a {
        Array(x) => {
            let n = x.borrow().len();
            match at(i.int(), n) {
                Some(k) => x.borrow_mut()[k] = v,
                None => err(&format!("index {} out of bounds (size {n})", i.int())),
            }
            false
        }
        Dictionary(d) => {
            d.borrow_mut().insert(i.clone(), v);
            false
        }
        Variant::Vector2(x) => {
            if i.int() == 0 {
                x.x = v.f32()
            } else {
                x.y = v.f32()
            }
            true
        }
        Variant::Vector2i(x) => {
            if i.int() == 0 {
                x.x = v.int() as i32
            } else {
                x.y = v.int() as i32
            }
            true
        }
        Variant::Vector3(x) => {
            x.set(i.int() as usize, v.f32());
            true
        }
        Variant::Basis(b) => {
            Rc::make_mut(b).set_col(i.int() as usize, v.vec3());
            true
        }
        a if matches!(i, String(_) | StringName(_)) => crate::object::set(a, i.name(), v),
        a => {
            packed!(a, p => put(p, i, v), { bad("[]=", a, i); });
            false
        }
    }
}

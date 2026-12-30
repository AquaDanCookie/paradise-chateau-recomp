//! The dynamic value type shared by scripts, scenes and resources.
use crate::coroutine::Task;
use crate::names::Name;
use crate::object::{Callable, Obj};
pub use pc_format::math::{
    eq_approx, Aabb, Basis, Color, Mat4, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i,
    Vector3, Vector3i, Vector4,
};
use rustc_hash::FxBuildHasher;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::string::String;

pub type Shared<T> = Rc<RefCell<T>>;
pub type Arr = Shared<Vec<Variant>>;
pub type Map = indexmap::IndexMap<Variant, Variant, FxBuildHasher>;
pub type Dict = Shared<Map>;

#[derive(Clone, Default)]
pub enum Variant {
    #[default]
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Rc<str>),
    StringName(Name),
    NodePath(Rc<str>),
    Vector2(Vector2),
    Vector2i(Vector2i),
    Rect2(Rect2),
    Rect2i(Rect2i),
    Vector3(Vector3),
    Vector3i(Vector3i),
    Vector4(Vector4),
    Plane(Plane),
    Quaternion(Quaternion),
    Color(Color),
    AABB(Rc<Aabb>),
    Basis(Rc<Basis>),
    Transform3D(Rc<Transform3D>),
    Transform2D(Rc<Transform2D>),
    RID(u64),
    Object(Obj),
    Callable(Rc<Callable>),
    Signal(Obj, Name),
    Task(Rc<Task>),
    Array(Arr),
    Dictionary(Dict),
    PackedByteArray(Shared<Vec<u8>>),
    PackedInt32Array(Shared<Vec<i32>>),
    PackedInt64Array(Shared<Vec<i64>>),
    PackedFloat32Array(Shared<Vec<f32>>),
    PackedFloat64Array(Shared<Vec<f64>>),
    PackedStringArray(Shared<Vec<Rc<str>>>),
    PackedVector2Array(Shared<Vec<Vector2>>),
    PackedVector3Array(Shared<Vec<Vector3>>),
    PackedColorArray(Shared<Vec<Color>>),
    PackedVector4Array(Shared<Vec<Vector4>>),
}
use Variant::*;

/// Type tags. Discriminants match the engine's `TYPE_*` constants, which scripts can observe.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum VT {
    Nil,
    Bool,
    Int,
    Float,
    String,
    Vector2,
    Vector2i,
    Rect2,
    Rect2i,
    Vector3,
    Vector3i,
    Transform2D,
    Vector4,
    Vector4i,
    Plane,
    Quaternion,
    AABB,
    Basis,
    Transform3D,
    Projection,
    Color,
    StringName,
    NodePath,
    RID,
    Object,
    Callable,
    Signal,
    Dictionary,
    Array,
    PackedByteArray,
    PackedInt32Array,
    PackedInt64Array,
    PackedFloat32Array,
    PackedFloat64Array,
    PackedStringArray,
    PackedVector2Array,
    PackedVector3Array,
    PackedColorArray,
    PackedVector4Array,
}
impl VT {
    pub fn from_u8(n: u8) -> VT {
        assert!(n <= VT::PackedVector4Array as u8);
        // SAFETY: VT is repr(u8) with contiguous discriminants and n is in range.
        unsafe { std::mem::transmute(n) }
    }
}

pub fn shared<T>(v: T) -> Shared<T> {
    Rc::new(RefCell::new(v))
}

/// Runs `$body` with `$a` bound to the inner vector handle of any packed array.
#[macro_export]
macro_rules! packed {
    ($v:expr, $a:ident => $body:expr, $other:expr) => {
        match $v {
            Variant::PackedByteArray($a) => $body,
            Variant::PackedInt32Array($a) => $body,
            Variant::PackedInt64Array($a) => $body,
            Variant::PackedFloat32Array($a) => $body,
            Variant::PackedFloat64Array($a) => $body,
            Variant::PackedStringArray($a) => $body,
            Variant::PackedVector2Array($a) => $body,
            Variant::PackedVector3Array($a) => $body,
            Variant::PackedColorArray($a) => $body,
            Variant::PackedVector4Array($a) => $body,
            _ => $other,
        }
    };
}

/// Conversion between Rust values and variants.
pub trait Elem: Clone + Sized {
    fn to_v(&self) -> Variant;
    fn from_v(v: &Variant) -> Self;
    fn wrap(v: Shared<Vec<Self>>) -> Variant;
}
macro_rules! elem {
    ($t:ty, $p:ident, $to:expr, $from:expr) => {
        impl Elem for $t {
            fn to_v(&self) -> Variant {
                let f: fn(&$t) -> Variant = $to;
                f(self)
            }
            fn from_v(v: &Variant) -> Self {
                let f: fn(&Variant) -> $t = $from;
                f(v)
            }
            fn wrap(v: Shared<Vec<Self>>) -> Variant {
                $p(v)
            }
        }
        impl From<Vec<$t>> for Variant {
            fn from(v: Vec<$t>) -> Variant {
                $p(shared(v))
            }
        }
    };
}
elem!(u8, PackedByteArray, |v| Int(*v as i64), |v| v.int() as u8);
elem!(i32, PackedInt32Array, |v| Int(*v as i64), |v| v.int() as i32);
elem!(i64, PackedInt64Array, |v| Int(*v), |v| v.int());
elem!(f32, PackedFloat32Array, |v| Float(*v as f64), |v| v.f32());
elem!(f64, PackedFloat64Array, |v| Float(*v), |v| v.float());
elem!(Rc<str>, PackedStringArray, |v| String(v.clone()), |v| v.str());
elem!(Vector2, PackedVector2Array, |v| Variant::Vector2(*v), |v| v.vec2());
elem!(Vector3, PackedVector3Array, |v| Variant::Vector3(*v), |v| v.vec3());
elem!(Color, PackedColorArray, |v| Variant::Color(*v), |v| v.color());
elem!(Vector4, PackedVector4Array, |v| Variant::Vector4(*v), |v| v.vec4());

macro_rules! from { ($($t:ty => |$x:ident| $e:expr),+ $(,)?) => { $(impl From<$t> for Variant { fn from($x: $t) -> Variant { $e } })+ }; }
from! {
    bool => |v| Bool(v), i64 => |v| Int(v), i32 => |v| Int(v as i64), u32 => |v| Int(v as i64), usize => |v| Int(v as i64),
    f64 => |v| Float(v), f32 => |v| Float(v as f64), &str => |v| String(v.into()), String => |v| String(v.into()), Rc<str> => |v| String(v),
    Name => |v| StringName(v), Vector2 => |v| Variant::Vector2(v), Vector3 => |v| Variant::Vector3(v), Color => |v| Variant::Color(v),
    Vector2i => |v| Variant::Vector2i(v), Vector3i => |v| Variant::Vector3i(v),
    Rect2 => |v| Variant::Rect2(v), Rect2i => |v| Variant::Rect2i(v), Transform3D => |v| Variant::Transform3D(Rc::new(v)), Transform2D => |v| Variant::Transform2D(Rc::new(v)),
    Basis => |v| Variant::Basis(Rc::new(v)), Aabb => |v| AABB(Rc::new(v)), Quaternion => |v| Variant::Quaternion(v), Plane => |v| Variant::Plane(v),
    Vec<Variant> => |v| Array(shared(v)), Obj => |v| Object(v), &Obj => |v| Object(v.clone()), Option<Obj> => |v| v.map_or(Nil, Object), () => |_v| Nil,
}

pub fn parse_int(s: &str) -> i64 {
    let t = s.trim();
    let (neg, t) = t.strip_prefix('-').map_or((false, t), |r| (true, r));
    let v =
        t.chars().take_while(|c| c.is_ascii_digit()).fold(0i64, |a, c| a.wrapping_mul(10).wrapping_add(c as i64 - 48));
    if neg {
        -v
    } else {
        v
    }
}
pub fn parse_float(s: &str) -> f64 {
    let t = s.trim();
    let mut e = 0;
    let b = t.as_bytes();
    let mut seen = (false, false);
    while e < b.len() {
        match b[e] {
            b'0'..=b'9' => {}
            b'+' | b'-' if e == 0 || matches!(b[e - 1], b'e' | b'E') => {}
            b'.' if !seen.0 && !seen.1 => seen.0 = true,
            b'e' | b'E' if !seen.1 && e > 0 => seen.1 = true,
            _ => break,
        }
        e += 1;
    }
    while e > 0 {
        if let Ok(v) = t[..e].parse() {
            return v;
        }
        e -= 1;
    }
    0.0
}

impl Variant {
    pub fn ty(&self) -> VT {
        match self {
            Nil => VT::Nil,
            Bool(_) => VT::Bool,
            Int(_) => VT::Int,
            Float(_) => VT::Float,
            String(_) => VT::String,
            StringName(_) => VT::StringName,
            NodePath(_) => VT::NodePath,
            Variant::Vector2(_) => VT::Vector2,
            Variant::Vector2i(_) => VT::Vector2i,
            Variant::Rect2(_) => VT::Rect2,
            Variant::Rect2i(_) => VT::Rect2i,
            Variant::Vector3(_) => VT::Vector3,
            Variant::Vector3i(_) => VT::Vector3i,
            Variant::Vector4(_) => VT::Vector4,
            Variant::Plane(_) => VT::Plane,
            Variant::Quaternion(_) => VT::Quaternion,
            Variant::Color(_) => VT::Color,
            AABB(_) => VT::AABB,
            Variant::Basis(_) => VT::Basis,
            Variant::Transform3D(_) => VT::Transform3D,
            Variant::Transform2D(_) => VT::Transform2D,
            RID(_) => VT::RID,
            Object(_) | Task(_) => VT::Object,
            Variant::Callable(_) => VT::Callable,
            Signal(..) => VT::Signal,
            Array(_) => VT::Array,
            Dictionary(_) => VT::Dictionary,
            PackedByteArray(_) => VT::PackedByteArray,
            PackedInt32Array(_) => VT::PackedInt32Array,
            PackedInt64Array(_) => VT::PackedInt64Array,
            PackedFloat32Array(_) => VT::PackedFloat32Array,
            PackedFloat64Array(_) => VT::PackedFloat64Array,
            PackedStringArray(_) => VT::PackedStringArray,
            PackedVector2Array(_) => VT::PackedVector2Array,
            PackedVector3Array(_) => VT::PackedVector3Array,
            PackedColorArray(_) => VT::PackedColorArray,
            PackedVector4Array(_) => VT::PackedVector4Array,
        }
    }
    pub fn is_nil(&self) -> bool {
        matches!(self, Nil)
    }
    /// Nil, or an object that has been freed.
    pub fn is_null(&self) -> bool {
        match self {
            Nil => true,
            Object(o) => !o.alive(),
            _ => false,
        }
    }
    /// True for types with reference semantics, where writes through a copy are already visible.
    pub fn is_shared(&self) -> bool {
        matches!(self, Object(_) | Array(_) | Dictionary(_)) || packed!(self, _a => true, false)
    }
    pub fn int(&self) -> i64 {
        match self {
            Int(i) => *i,
            Float(f) => *f as i64,
            Bool(b) => *b as i64,
            String(s) => parse_int(s),
            StringName(s) => parse_int(s.as_str()),
            RID(r) => *r as i64,
            _ => 0,
        }
    }
    pub fn float(&self) -> f64 {
        match self {
            Float(f) => *f,
            Int(i) => *i as f64,
            Bool(b) => *b as i64 as f64,
            String(s) => parse_float(s),
            StringName(s) => parse_float(s.as_str()),
            _ => 0.0,
        }
    }
    pub fn f32(&self) -> f32 {
        self.float() as f32
    }
    pub fn truthy(&self) -> bool {
        match self {
            Nil => false,
            Bool(b) => *b,
            Int(i) => *i != 0,
            Float(f) => *f != 0.0,
            String(s) | NodePath(s) => !s.is_empty(),
            StringName(n) => !n.is_empty(),
            Variant::Vector2(v) => *v != Default::default(),
            Variant::Vector2i(v) => *v != Default::default(),
            Variant::Vector3(v) => *v != Default::default(),
            Variant::Vector3i(v) => *v != Default::default(),
            Variant::Vector4(v) => *v != Default::default(),
            Variant::Rect2(v) => *v != Default::default(),
            Variant::Rect2i(v) => *v != Default::default(),
            Variant::Color(c) => *c != Color::default(),
            Object(o) => o.alive(),
            RID(r) => *r != 0,
            Array(a) => !a.borrow().is_empty(),
            Dictionary(d) => !d.borrow().is_empty(),
            Variant::Callable(c) => c.is_valid(),
            Signal(o, _) => o.alive(),
            v => packed!(v, a => !a.borrow().is_empty(), true),
        }
    }
    pub fn vec2(&self) -> Vector2 {
        match self {
            Variant::Vector2(v) => *v,
            Variant::Vector2i(v) => v.to_f(),
            _ => Default::default(),
        }
    }
    pub fn vec2i(&self) -> Vector2i {
        match self {
            Variant::Vector2i(v) => *v,
            Variant::Vector2(v) => v.to_i(),
            _ => Default::default(),
        }
    }
    pub fn vec3(&self) -> Vector3 {
        match self {
            Variant::Vector3(v) => *v,
            Variant::Vector3i(v) => Vector3::new(v.x as f32, v.y as f32, v.z as f32),
            _ => Default::default(),
        }
    }
    pub fn vec3i(&self) -> Vector3i {
        match self {
            Variant::Vector3i(v) => *v,
            Variant::Vector3(v) => Vector3i::new(v.x as i32, v.y as i32, v.z as i32),
            _ => Default::default(),
        }
    }
    pub fn vec4(&self) -> Vector4 {
        match self {
            Variant::Vector4(v) => *v,
            Variant::Color(c) => Vector4::new(c.r, c.g, c.b, c.a),
            _ => Default::default(),
        }
    }
    pub fn rect(&self) -> Rect2 {
        match self {
            Variant::Rect2(v) => *v,
            Variant::Rect2i(v) => v.to_f(),
            _ => Default::default(),
        }
    }
    pub fn color(&self) -> Color {
        match self {
            Variant::Color(v) => *v,
            String(s) => Color::from_html(s).unwrap_or_default(),
            _ => Default::default(),
        }
    }
    pub fn xf3(&self) -> Transform3D {
        match self {
            Variant::Transform3D(v) => **v,
            Variant::Basis(b) => Transform3D::new(**b, Vector3::ZERO),
            Variant::Quaternion(q) => Transform3D::new(Basis::from_quat(*q), Vector3::ZERO),
            _ => Default::default(),
        }
    }
    pub fn xf2(&self) -> Transform2D {
        match self {
            Variant::Transform2D(v) => **v,
            _ => Default::default(),
        }
    }
    pub fn basis(&self) -> Basis {
        match self {
            Variant::Basis(v) => **v,
            Variant::Quaternion(q) => Basis::from_quat(*q),
            Variant::Transform3D(t) => t.basis,
            _ => Default::default(),
        }
    }
    pub fn quat(&self) -> Quaternion {
        match self {
            Variant::Quaternion(v) => *v,
            Variant::Basis(b) => b.to_quat(),
            _ => Default::default(),
        }
    }
    pub fn aabb(&self) -> Aabb {
        match self {
            AABB(v) => **v,
            _ => Default::default(),
        }
    }
    pub fn obj(&self) -> Option<&Obj> {
        match self {
            Object(o) if o.alive() => Some(o),
            _ => None,
        }
    }
    pub fn name(&self) -> Name {
        match self {
            StringName(n) => *n,
            String(s) | NodePath(s) => crate::names::name(s),
            _ => Name(0),
        }
    }
    pub fn str(&self) -> Rc<str> {
        match self {
            String(s) | NodePath(s) => s.clone(),
            v => v.text().into(),
        }
    }
    /// Text form used by `str()`, `%s` and string concatenation.
    pub fn text(&self) -> String {
        self.fmt(false)
    }
    fn fmt(&self, nested: bool) -> String {
        fn list(it: impl Iterator<Item = String>) -> String {
            format!("[{}]", it.collect::<Vec<_>>().join(", "))
        }
        match self {
            Nil => "<null>".into(),
            Bool(b) => b.to_string(),
            Int(i) => i.to_string(),
            Float(f) => ftext(*f),
            String(s) | NodePath(s) => {
                if nested {
                    quote(s)
                } else {
                    s.to_string()
                }
            }
            StringName(n) => {
                if nested {
                    format!("&{}", quote(n.as_str()))
                } else {
                    n.to_string()
                }
            }
            Variant::Vector2(v) => format!("({}, {})", f3(v.x), f3(v.y)),
            Variant::Vector2i(v) => format!("({}, {})", v.x, v.y),
            Variant::Vector3(v) => format!("({}, {}, {})", f3(v.x), f3(v.y), f3(v.z)),
            Variant::Vector3i(v) => format!("({}, {}, {})", v.x, v.y, v.z),
            Variant::Vector4(v) => format!("({}, {}, {}, {})", f3(v.x), f3(v.y), f3(v.z), f3(v.w)),
            Variant::Color(v) => format!("({}, {}, {}, {})", f3(v.r), f3(v.g), f3(v.b), f3(v.a)),
            Variant::Quaternion(v) => format!("({}, {}, {}, {})", f3(v.x), f3(v.y), f3(v.z), f3(v.w)),
            Variant::Rect2(r) => {
                format!("[P: ({}, {}), S: ({}, {})]", f3(r.position.x), f3(r.position.y), f3(r.size.x), f3(r.size.y))
            }
            Variant::Rect2i(r) => format!("[P: ({}, {}), S: ({}, {})]", r.position.x, r.position.y, r.size.x, r.size.y),
            Object(o) => {
                if o.alive() {
                    format!("<{}#{}>", o.class_name(), o.id)
                } else {
                    "<Freed Object>".into()
                }
            }
            Variant::Callable(c) => c.describe(),
            Signal(o, n) => format!("{}::[signal]{n}", o.class_name()),
            Array(a) => list(a.borrow().iter().map(|v| v.fmt(true))),
            Dictionary(d) => {
                let d = d.borrow();
                if d.is_empty() {
                    "{  }".into()
                } else {
                    format!(
                        "{{ {} }}",
                        d.iter()
                            .map(|(k, v)| format!("{}: {}", k.fmt(true), v.fmt(true)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Variant::Transform3D(t) => format!(
                "[X: {}, Y: {}, Z: {}, O: {}]",
                Variant::from(t.basis.col(0)).text(),
                Variant::from(t.basis.col(1)).text(),
                Variant::from(t.basis.col(2)).text(),
                Variant::from(t.origin).text()
            ),
            AABB(a) => format!("[P: {}, S: {}]", Variant::from(a.position).text(), Variant::from(a.size).text()),
            RID(r) => format!("RID({r})"),
            v => packed!(v, a => list(a.borrow().iter().map(|v| v.to_v().fmt(true))), format!("{:?}", v.ty())),
        }
    }
}
fn f3(v: f32) -> String {
    if v.is_finite() {
        let s = format!("{}", (v as f64 * 1e6).round() / 1e6);
        if s.contains('.') {
            s
        } else {
            s + ".0"
        }
    } else {
        ftext(v as f64)
    }
}
pub fn ftext(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let s = format!("{f}");
    if s.contains('.') {
        s
    } else {
        s + ".0"
    }
}
impl std::fmt::Debug for Variant {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&Variant::fmt(self, true))
    }
}

impl PartialEq for Variant {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Nil, Nil) => true,
            (Object(a), Object(b)) => Rc::ptr_eq(a, b),
            (Object(_), Nil) => self.is_null(),
            (Nil, Object(_)) => o.is_null(),
            (Bool(a), Bool(b)) => a == b,
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) => a == b,
            (Int(a), Float(b)) | (Float(b), Int(a)) => *a as f64 == *b,
            (String(a), String(b))
            | (NodePath(a), NodePath(b))
            | (String(a), NodePath(b))
            | (NodePath(a), String(b)) => a == b,
            (StringName(a), StringName(b)) => a == b,
            (StringName(a), String(b)) | (String(b), StringName(a)) => a.as_str() == &**b,
            (Variant::Vector2(a), Variant::Vector2(b)) => a == b,
            (Variant::Vector2i(a), Variant::Vector2i(b)) => a == b,
            (Variant::Vector3(a), Variant::Vector3(b)) => a == b,
            (Variant::Vector3i(a), Variant::Vector3i(b)) => a == b,
            (Variant::Vector4(a), Variant::Vector4(b)) => a == b,
            (Variant::Rect2(a), Variant::Rect2(b)) => a == b,
            (Variant::Rect2i(a), Variant::Rect2i(b)) => a == b,
            (Variant::Color(a), Variant::Color(b)) => a == b,
            (Variant::Plane(a), Variant::Plane(b)) => a == b,
            (Variant::Quaternion(a), Variant::Quaternion(b)) => a == b,
            (AABB(a), AABB(b)) => a == b,
            (Variant::Basis(a), Variant::Basis(b)) => a == b,
            (Variant::Transform3D(a), Variant::Transform3D(b)) => a == b,
            (Variant::Transform2D(a), Variant::Transform2D(b)) => a == b,
            (RID(a), RID(b)) => a == b,
            (Variant::Callable(a), Variant::Callable(b)) => a.same(b),
            (Signal(a, n), Signal(b, m)) => Rc::ptr_eq(a, b) && n == m,
            (Array(a), Array(b)) => Rc::ptr_eq(a, b) || *a.borrow() == *b.borrow(),
            (Dictionary(a), Dictionary(b)) => Rc::ptr_eq(a, b) || *a.borrow() == *b.borrow(),
            (Task(a), Task(b)) => Rc::ptr_eq(a, b),
            (PackedByteArray(a), PackedByteArray(b)) => a == b,
            (PackedInt32Array(a), PackedInt32Array(b)) => a == b,
            (PackedInt64Array(a), PackedInt64Array(b)) => a == b,
            (PackedFloat32Array(a), PackedFloat32Array(b)) => a == b,
            (PackedFloat64Array(a), PackedFloat64Array(b)) => a == b,
            (PackedStringArray(a), PackedStringArray(b)) => a == b,
            (PackedVector2Array(a), PackedVector2Array(b)) => a == b,
            (PackedVector3Array(a), PackedVector3Array(b)) => a == b,
            (PackedColorArray(a), PackedColorArray(b)) => a == b,
            _ => false,
        }
    }
}
// Dictionary keys never contain NaN in practice; reflexivity otherwise holds.
impl Eq for Variant {}
impl Hash for Variant {
    fn hash<H: Hasher>(&self, h: &mut H) {
        match self {
            Nil => 0u8.hash(h),
            Bool(b) => b.hash(h),
            Int(i) => (*i as f64).to_bits().hash(h),
            Float(f) => f.to_bits().hash(h),
            String(s) | NodePath(s) => s.hash(h),
            StringName(n) => n.as_str().hash(h),
            Variant::Vector2(v) => [v.x, v.y].map(|f| (f + 0.0).to_bits()).hash(h),
            Variant::Vector2i(v) => (v.x, v.y).hash(h),
            Variant::Vector3(v) => [v.x, v.y, v.z].map(|f| (f + 0.0).to_bits()).hash(h),
            Variant::Vector3i(v) => (v.x, v.y, v.z).hash(h),
            Object(o) => o.id.hash(h),
            v => (v.ty() as u8).hash(h),
        }
    }
}

/// Quotes a string the way the engine prints one inside a container.
fn quote(s: &str) -> std::string::String {
    let mut o = std::string::String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o += "\\\\",
            '\'' => o += "\\'",
            '"' => o += "\\\"",
            '\n' => o += "\\n",
            '\r' => o += "\\r",
            '\t' => o += "\\t",
            c => o.push(c),
        }
    }
    o + "\""
}

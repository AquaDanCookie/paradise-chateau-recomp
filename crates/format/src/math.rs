//! Engine math types. Storage is f32 and row-major bases, matching the data files.
use std::ops::*;

pub const EPS: f32 = 0.00001;

pub fn eq_approx(a: f32, b: f32) -> bool {
    if a == b {
        return true;
    }
    let tol = (EPS * a.abs()).max(EPS);
    (a - b).abs() < tol
}

macro_rules! vecn {
    ($n:ident, $t:ty, $($f:ident),+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        #[repr(C)]
        pub struct $n { $(pub $f: $t),+ }
        impl $n {
            #[inline] pub const fn new($($f: $t),+) -> Self { Self { $($f),+ } }
            #[inline] pub fn splat(v: $t) -> Self { Self { $($f: v),+ } }
            pub fn min(self, o: Self) -> Self { Self { $($f: self.$f.min(o.$f)),+ } }
            pub fn max(self, o: Self) -> Self { Self { $($f: self.$f.max(o.$f)),+ } }
            pub fn abs(self) -> Self { Self { $($f: self.$f.abs()),+ } }
        }
        impl Add for $n { type Output = Self; #[inline] fn add(self, o: Self) -> Self { Self { $($f: self.$f + o.$f),+ } } }
        impl Sub for $n { type Output = Self; #[inline] fn sub(self, o: Self) -> Self { Self { $($f: self.$f - o.$f),+ } } }
        impl Mul for $n { type Output = Self; #[inline] fn mul(self, o: Self) -> Self { Self { $($f: self.$f * o.$f),+ } } }
        impl Mul<$t> for $n { type Output = Self; #[inline] fn mul(self, o: $t) -> Self { Self { $($f: self.$f * o),+ } } }
        impl Neg for $n { type Output = Self; #[inline] fn neg(self) -> Self { Self { $($f: -self.$f),+ } } }
        impl AddAssign for $n { #[inline] fn add_assign(&mut self, o: Self) { *self = *self + o } }
        impl SubAssign for $n { #[inline] fn sub_assign(&mut self, o: Self) { *self = *self - o } }
    };
}
macro_rules! vecf {
    ($n:ident, $($f:ident),+) => {
        impl Div for $n { type Output = Self; #[inline] fn div(self, o: Self) -> Self { Self { $($f: self.$f / o.$f),+ } } }
        impl Div<f32> for $n { type Output = Self; #[inline] fn div(self, o: f32) -> Self { Self { $($f: self.$f / o),+ } } }
        impl $n {
            #[inline] pub fn dot(self, o: Self) -> f32 { 0.0 $(+ self.$f * o.$f)+ }
            #[inline] pub fn length_squared(self) -> f32 { self.dot(self) }
            #[inline] pub fn length(self) -> f32 { self.dot(self).sqrt() }
            pub fn normalized(self) -> Self {
                let l = self.length_squared();
                if l == 0.0 { Self::default() } else { self / l.sqrt() }
            }
            pub fn distance_to(self, o: Self) -> f32 { (self - o).length() }
            pub fn distance_squared_to(self, o: Self) -> f32 { (self - o).length_squared() }
            pub fn direction_to(self, o: Self) -> Self { (o - self).normalized() }
            pub fn lerp(self, o: Self, t: f32) -> Self { Self { $($f: self.$f + (o.$f - self.$f) * t),+ } }
            pub fn is_equal_approx(self, o: Self) -> bool { true $(&& eq_approx(self.$f, o.$f))+ }
            pub fn is_zero_approx(self) -> bool { true $(&& self.$f.abs() < EPS)+ }
            pub fn is_normalized(self) -> bool { (self.length_squared() - 1.0).abs() < 0.001 }
            pub fn floor(self) -> Self { Self { $($f: self.$f.floor()),+ } }
            pub fn ceil(self) -> Self { Self { $($f: self.$f.ceil()),+ } }
            pub fn round(self) -> Self { Self { $($f: self.$f.round()),+ } }
            pub fn sign(self) -> Self { Self { $($f: if self.$f > 0.0 { 1.0 } else if self.$f < 0.0 { -1.0 } else { 0.0 }),+ } }
            pub fn is_finite(self) -> bool { true $(&& self.$f.is_finite())+ }
            pub fn move_toward(self, to: Self, delta: f32) -> Self {
                let d = to - self; let l = d.length();
                if l <= delta || l < EPS { to } else { self + d / l * delta }
            }
            pub fn limit_length(self, l: f32) -> Self {
                let c = self.length(); if c > 0.0 && l < c { self / c * l } else { self }
            }
            pub fn project(self, o: Self) -> Self { o * (self.dot(o) / o.length_squared()) }
            pub fn slide(self, n: Self) -> Self { self - n * self.dot(n) }
            pub fn bounce(self, n: Self) -> Self { -(n * (2.0 * self.dot(n)) - self) }
            pub fn reflect(self, n: Self) -> Self { n * (2.0 * self.dot(n)) - self }
            pub fn snapped(self, s: Self) -> Self { Self { $($f: snap(self.$f, s.$f)),+ } }
        }
    };
}
pub fn snap(v: f32, s: f32) -> f32 {
    if s != 0.0 {
        (v / s + 0.5).floor() * s
    } else {
        v
    }
}

vecn!(Vector2, f32, x, y);
vecf!(Vector2, x, y);
vecn!(Vector3, f32, x, y, z);
vecf!(Vector3, x, y, z);
vecn!(Vector4, f32, x, y, z, w);
vecf!(Vector4, x, y, z, w);
vecn!(Vector2i, i32, x, y);
vecn!(Vector3i, i32, x, y, z);

impl Vector2 {
    pub const ZERO: Self = Self::new(0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0);
    pub fn cross(self, o: Self) -> f32 {
        self.x * o.y - self.y * o.x
    }
    pub fn angle(self) -> f32 {
        self.y.atan2(self.x)
    }
    pub fn angle_to(self, o: Self) -> f32 {
        self.cross(o).atan2(self.dot(o))
    }
    pub fn rotated(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn orthogonal(self) -> Self {
        Self::new(self.y, -self.x)
    }
    pub fn to_i(self) -> Vector2i {
        Vector2i::new(self.x as i32, self.y as i32)
    }
}
impl Vector2i {
    pub fn to_f(self) -> Vector2 {
        Vector2::new(self.x as f32, self.y as f32)
    }
}
impl Vector3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0);
    pub const UP: Self = Self::new(0.0, 1.0, 0.0);
    #[inline]
    pub fn cross(self, o: Self) -> Self {
        Self::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn angle_to(self, o: Self) -> f32 {
        self.cross(o).length().atan2(self.dot(o))
    }
    pub fn signed_angle_to(self, o: Self, axis: Self) -> f32 {
        let c = self.cross(o);
        let a = c.length().atan2(self.dot(o));
        if c.dot(axis) < 0.0 {
            -a
        } else {
            a
        }
    }
    pub fn rotated(self, axis: Self, a: f32) -> Self {
        Basis::from_axis_angle(axis, a).xform(self)
    }
    pub fn slerp(self, to: Self, w: f32) -> Self {
        let (sl, el) = (self.length_squared(), to.length_squared());
        if sl == 0.0 || el == 0.0 {
            return self.lerp(to, w);
        }
        let axis = self.cross(to);
        let al = axis.length_squared();
        if al == 0.0 {
            return self.lerp(to, w);
        }
        let axis = axis / al.sqrt();
        let start = sl.sqrt();
        let len = start + (el.sqrt() - start) * w;
        self.rotated(axis, self.angle_to(to) * w) * (len / start)
    }
    pub fn get(self, i: usize) -> f32 {
        match i {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }
    pub fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.x = v,
            1 => self.y = v,
            _ => self.z = v,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect2 {
    pub position: Vector2,
    pub size: Vector2,
}
impl Rect2 {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { position: Vector2::new(x, y), size: Vector2::new(w, h) }
    }
    pub fn from(p: Vector2, s: Vector2) -> Self {
        Self { position: p, size: s }
    }
    pub fn end(self) -> Vector2 {
        self.position + self.size
    }
    pub fn center(self) -> Vector2 {
        self.position + self.size * 0.5
    }
    pub fn has_point(self, p: Vector2) -> bool {
        p.x >= self.position.x
            && p.y >= self.position.y
            && p.x < self.position.x + self.size.x
            && p.y < self.position.y + self.size.y
    }
    pub fn has_area(self) -> bool {
        self.size.x > 0.0 && self.size.y > 0.0
    }
    pub fn intersects(self, o: Self) -> bool {
        self.position.x < o.position.x + o.size.x
            && self.position.x + self.size.x > o.position.x
            && self.position.y < o.position.y + o.size.y
            && self.position.y + self.size.y > o.position.y
    }
    pub fn intersection(self, o: Self) -> Self {
        if !self.intersects(o) {
            return Self::default();
        }
        let p = self.position.max(o.position);
        Self { position: p, size: self.end().min(o.end()) - p }
    }
    pub fn merge(self, o: Self) -> Self {
        let p = self.position.min(o.position);
        Self { position: p, size: self.end().max(o.end()) - p }
    }
    pub fn grow(self, a: f32) -> Self {
        Self { position: self.position - Vector2::splat(a), size: self.size + Vector2::splat(a * 2.0) }
    }
    pub fn encloses(self, o: Self) -> bool {
        o.position.x >= self.position.x
            && o.position.y >= self.position.y
            && o.end().x <= self.end().x
            && o.end().y <= self.end().y
    }
    pub fn expand(self, p: Vector2) -> Self {
        let b = self.position.min(p);
        Self { position: b, size: self.end().max(p) - b }
    }
    pub fn abs(self) -> Self {
        Self { position: self.position + self.size.min(Vector2::ZERO), size: self.size.abs() }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect2i {
    pub position: Vector2i,
    pub size: Vector2i,
}
impl Rect2i {
    pub fn to_f(self) -> Rect2 {
        Rect2 { position: self.position.to_f(), size: self.size.to_f() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    pub normal: Vector3,
    pub d: f32,
}
impl Plane {
    pub fn distance_to(self, p: Vector3) -> f32 {
        self.normal.dot(p) - self.d
    }
    pub fn intersects_ray(self, from: Vector3, dir: Vector3) -> Option<Vector3> {
        let den = self.normal.dot(dir);
        if den.abs() < EPS {
            return None;
        }
        let dist = (self.normal.dot(from) - self.d) / den;
        if dist > EPS {
            return None;
        }
        Some(from - dir * dist)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aabb {
    pub position: Vector3,
    pub size: Vector3,
}
impl Aabb {
    pub fn end(self) -> Vector3 {
        self.position + self.size
    }
    pub fn center(self) -> Vector3 {
        self.position + self.size * 0.5
    }
    pub fn from_points<'a>(it: impl IntoIterator<Item = &'a Vector3>) -> Self {
        let mut it = it.into_iter();
        let Some(f) = it.next() else { return Self::default() };
        let (mut a, mut b) = (*f, *f);
        for p in it {
            a = a.min(*p);
            b = b.max(*p);
        }
        Self { position: a, size: b - a }
    }
    pub fn merge(self, o: Self) -> Self {
        let p = self.position.min(o.position);
        Self { position: p, size: self.end().max(o.end()) - p }
    }
    pub fn expand(self, p: Vector3) -> Self {
        let b = self.position.min(p);
        Self { position: b, size: self.end().max(p) - b }
    }
    pub fn grow(self, a: f32) -> Self {
        Self { position: self.position - Vector3::splat(a), size: self.size + Vector3::splat(a * 2.0) }
    }
    pub fn has_point(self, p: Vector3) -> bool {
        let e = self.end();
        p.x >= self.position.x
            && p.y >= self.position.y
            && p.z >= self.position.z
            && p.x <= e.x
            && p.y <= e.y
            && p.z <= e.z
    }
    pub fn intersects(self, o: Self) -> bool {
        let (e, oe) = (self.end(), o.end());
        self.position.x < oe.x
            && e.x > o.position.x
            && self.position.y < oe.y
            && e.y > o.position.y
            && self.position.z < oe.z
            && e.z > o.position.z
    }
    pub fn corner(self, i: usize) -> Vector3 {
        self.position
            + Vector3::new(
                if i & 1 != 0 { self.size.x } else { 0.0 },
                if i & 2 != 0 { self.size.y } else { 0.0 },
                if i & 4 != 0 { self.size.z } else { 0.0 },
            )
    }
    /// First point of the box on the ray `from + dir * t`, for `t` up to `max`. A start inside the box hits at once.
    pub fn cast(self, from: Vector3, dir: Vector3, max: f32) -> Option<Vector3> {
        let (mut near, mut far) = (0.0f32, max);
        let e = self.end();
        for (o, d, a, b) in [
            (from.x, dir.x, self.position.x, e.x),
            (from.y, dir.y, self.position.y, e.y),
            (from.z, dir.z, self.position.z, e.z),
        ] {
            if d == 0.0 {
                if o < a || o > b {
                    return None;
                }
                continue;
            }
            let (t1, t2) = ((a - o) / d, (b - o) / d);
            near = near.max(t1.min(t2));
            far = far.min(t1.max(t2));
        }
        (near <= far).then(|| from + dir * near)
    }
    pub fn has_volume(self) -> bool {
        self.size.x > 0.0 && self.size.y > 0.0 && self.size.z > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quaternion {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}
impl Default for Quaternion {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }
    }
}
impl Quaternion {
    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }
    pub fn normalized(self) -> Self {
        let l = self.dot(self).sqrt();
        if l == 0.0 {
            Self::default()
        } else {
            Self::new(self.x / l, self.y / l, self.z / l, self.w / l)
        }
    }
    pub fn inverse(self) -> Self {
        Self::new(-self.x, -self.y, -self.z, self.w)
    }
    pub fn mul(self, q: Self) -> Self {
        Self::new(
            self.w * q.x + self.x * q.w + self.y * q.z - self.z * q.y,
            self.w * q.y + self.y * q.w + self.z * q.x - self.x * q.z,
            self.w * q.z + self.z * q.w + self.x * q.y - self.y * q.x,
            self.w * q.w - self.x * q.x - self.y * q.y - self.z * q.z,
        )
    }
    pub fn slerp(self, to: Self, t: f32) -> Self {
        let mut c = self.dot(to);
        let to = if c < 0.0 {
            c = -c;
            Self::new(-to.x, -to.y, -to.z, -to.w)
        } else {
            to
        };
        let (a, b) = if 1.0 - c > EPS {
            let o = c.acos();
            let s = o.sin();
            (((1.0 - t) * o).sin() / s, (t * o).sin() / s)
        } else {
            (1.0 - t, t)
        };
        Self::new(a * self.x + b * to.x, a * self.y + b * to.y, a * self.z + b * to.z, a * self.w + b * to.w)
    }
    pub fn from_axis_angle(axis: Vector3, a: f32) -> Self {
        let d = axis.length();
        if d == 0.0 {
            return Self::default();
        }
        let (s, c) = (a * 0.5).sin_cos();
        let s = s / d;
        Self::new(axis.x * s, axis.y * s, axis.z * s, c)
    }
    pub fn xform(self, v: Vector3) -> Vector3 {
        let u = Vector3::new(self.x, self.y, self.z);
        let uv = u.cross(v);
        v + (uv * self.w + u.cross(uv)) * 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basis {
    pub rows: [Vector3; 3],
}
impl Default for Basis {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Basis {
    pub const IDENTITY: Self =
        Self { rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)] };
    pub fn from_columns(x: Vector3, y: Vector3, z: Vector3) -> Self {
        Self { rows: [Vector3::new(x.x, y.x, z.x), Vector3::new(x.y, y.y, z.y), Vector3::new(x.z, y.z, z.z)] }
    }
    #[inline]
    pub fn col(&self, i: usize) -> Vector3 {
        Vector3::new(self.rows[0].get(i), self.rows[1].get(i), self.rows[2].get(i))
    }
    pub fn set_col(&mut self, i: usize, v: Vector3) {
        self.rows[0].set(i, v.x);
        self.rows[1].set(i, v.y);
        self.rows[2].set(i, v.z);
    }
    #[inline]
    pub fn xform(&self, v: Vector3) -> Vector3 {
        Vector3::new(self.rows[0].dot(v), self.rows[1].dot(v), self.rows[2].dot(v))
    }
    pub fn xform_inv(&self, v: Vector3) -> Vector3 {
        Vector3::new(self.col(0).dot(v), self.col(1).dot(v), self.col(2).dot(v))
    }
    pub fn mul(&self, o: &Self) -> Self {
        Self::from_columns(self.xform(o.col(0)), self.xform(o.col(1)), self.xform(o.col(2)))
    }
    pub fn transposed(&self) -> Self {
        Self { rows: [self.col(0), self.col(1), self.col(2)] }
    }
    pub fn determinant(&self) -> f32 {
        self.rows[0].dot(self.rows[1].cross(self.rows[2]))
    }
    pub fn inverse(&self) -> Self {
        let d = self.determinant();
        if d == 0.0 {
            return Self::IDENTITY;
        }
        let [a, b, c] = self.rows;
        Self::from_columns(b.cross(c) / d, c.cross(a) / d, a.cross(b) / d)
    }
    pub fn from_axis_angle(axis: Vector3, a: f32) -> Self {
        let axis = axis.normalized();
        let (s, c) = a.sin_cos();
        let t = 1.0 - c;
        let Vector3 { x, y, z } = axis;
        Self {
            rows: [
                Vector3::new(x * x * t + c, x * y * t - z * s, x * z * t + y * s),
                Vector3::new(x * y * t + z * s, y * y * t + c, y * z * t - x * s),
                Vector3::new(x * z * t - y * s, y * z * t + x * s, z * z * t + c),
            ],
        }
    }
    pub fn from_quat(q: Quaternion) -> Self {
        let d = q.dot(q);
        let s = 2.0 / d;
        let (xs, ys, zs) = (q.x * s, q.y * s, q.z * s);
        let (wx, wy, wz) = (q.w * xs, q.w * ys, q.w * zs);
        let (xx, xy, xz) = (q.x * xs, q.x * ys, q.x * zs);
        let (yy, yz, zz) = (q.y * ys, q.y * zs, q.z * zs);
        Self {
            rows: [
                Vector3::new(1.0 - (yy + zz), xy - wz, xz + wy),
                Vector3::new(xy + wz, 1.0 - (xx + zz), yz - wx),
                Vector3::new(xz - wy, yz + wx, 1.0 - (xx + yy)),
            ],
        }
    }
    pub fn from_scale(s: Vector3) -> Self {
        Self { rows: [Vector3::new(s.x, 0.0, 0.0), Vector3::new(0.0, s.y, 0.0), Vector3::new(0.0, 0.0, s.z)] }
    }
    /// Local (post-multiplied) scale.
    pub fn scaled_local(&self, s: Vector3) -> Self {
        Self::from_columns(self.col(0) * s.x, self.col(1) * s.y, self.col(2) * s.z)
    }
    pub fn scale(&self) -> Vector3 {
        let s = Vector3::new(self.col(0).length(), self.col(1).length(), self.col(2).length());
        if self.determinant() < 0.0 {
            -s
        } else {
            s
        }
    }
    pub fn orthonormalized(&self) -> Self {
        let x = self.col(0).normalized();
        let y = self.col(1);
        let y = (y - x * x.dot(y)).normalized();
        let z = self.col(2);
        let z = (z - x * x.dot(z) - y * y.dot(z)).normalized();
        Self::from_columns(x, y, z)
    }
    pub fn rotation(&self) -> Self {
        let m = self.orthonormalized();
        if m.determinant() < 0.0 {
            Self::from_columns(-m.col(0), -m.col(1), -m.col(2))
        } else {
            m
        }
    }
    pub fn to_quat(&self) -> Quaternion {
        let m = self.rotation().rows;
        let g = |r: usize, c: usize| m[r].get(c);
        let tr = g(0, 0) + g(1, 1) + g(2, 2);
        let mut t = [0.0f32; 4];
        if tr > 0.0 {
            let mut s = (tr + 1.0).sqrt();
            t[3] = s * 0.5;
            s = 0.5 / s;
            t[0] = (g(2, 1) - g(1, 2)) * s;
            t[1] = (g(0, 2) - g(2, 0)) * s;
            t[2] = (g(1, 0) - g(0, 1)) * s;
        } else {
            let i = if g(0, 0) < g(1, 1) {
                if g(1, 1) < g(2, 2) {
                    2
                } else {
                    1
                }
            } else if g(0, 0) < g(2, 2) {
                2
            } else {
                0
            };
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let mut s = (g(i, i) - g(j, j) - g(k, k) + 1.0).sqrt();
            t[i] = s * 0.5;
            s = 0.5 / s;
            t[3] = (g(k, j) - g(j, k)) * s;
            t[j] = (g(j, i) + g(i, j)) * s;
            t[k] = (g(k, i) + g(i, k)) * s;
        }
        Quaternion::new(t[0], t[1], t[2], t[3])
    }
    /// YXZ euler angles, the engine default.
    pub fn euler(&self) -> Vector3 {
        let r = self.rotation().rows;
        let m12 = r[1].z;
        if m12 < 1.0 - EPS {
            if m12 > -(1.0 - EPS) {
                if r[1].x == 0.0 && r[0].y == 0.0 && r[0].z == 0.0 && r[2].x == 0.0 && r[0].x == 1.0 {
                    return Vector3::new((-m12).atan2(r[1].y), 0.0, 0.0);
                }
                Vector3::new((-m12).asin(), r[0].z.atan2(r[2].z), r[1].x.atan2(r[1].y))
            } else {
                Vector3::new(std::f32::consts::FRAC_PI_2, r[0].y.atan2(r[0].x), 0.0)
            }
        } else {
            Vector3::new(-std::f32::consts::FRAC_PI_2, -(r[0].y.atan2(r[0].x)), 0.0)
        }
    }
    pub fn from_euler(e: Vector3) -> Self {
        let x = Self::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), e.x);
        let y = Self::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), e.y);
        let z = Self::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), e.z);
        y.mul(&x).mul(&z)
    }
    pub fn looking_at(target: Vector3, up: Vector3, model_front: bool) -> Self {
        let mut z = target.normalized();
        if !model_front {
            z = -z;
        }
        let mut x = up.cross(z);
        if x.is_zero_approx() {
            let a = z.abs();
            x = if a.x < a.y { Vector3::new(1.0, 0.0, 0.0).cross(z) } else { Vector3::new(0.0, 1.0, 0.0).cross(z) };
        }
        let x = x.normalized();
        Self::from_columns(x, z.cross(x), z)
    }
    pub fn slerp(&self, to: &Self, w: f32) -> Self {
        let q = self.to_quat().slerp(to.to_quat(), w);
        let mut b = Self::from_quat(q);
        for i in 0..3 {
            let (a, c) = (self.col(i).length(), to.col(i).length());
            let v = b.col(i) * (a + (c - a) * w);
            b.set_col(i, v);
        }
        b
    }
    pub fn is_equal_approx(&self, o: &Self) -> bool {
        (0..3).all(|i| self.rows[i].is_equal_approx(o.rows[i]))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transform3D {
    pub basis: Basis,
    pub origin: Vector3,
}
impl Transform3D {
    pub const IDENTITY: Self = Self { basis: Basis::IDENTITY, origin: Vector3::ZERO };
    pub fn new(basis: Basis, origin: Vector3) -> Self {
        Self { basis, origin }
    }
    #[inline]
    pub fn xform(&self, v: Vector3) -> Vector3 {
        self.basis.xform(v) + self.origin
    }
    #[inline]
    pub fn mul(&self, o: &Self) -> Self {
        Self { basis: self.basis.mul(&o.basis), origin: self.xform(o.origin) }
    }
    pub fn affine_inverse(&self) -> Self {
        let b = self.basis.inverse();
        Self { basis: b, origin: b.xform(-self.origin) }
    }
    pub fn inverse(&self) -> Self {
        let b = self.basis.transposed();
        Self { basis: b, origin: b.xform(-self.origin) }
    }
    pub fn xform_aabb(&self, a: Aabb) -> Aabb {
        let mut lo = self.origin;
        let mut hi = self.origin;
        let (amin, amax) = (a.position, a.end());
        for i in 0..3 {
            for j in 0..3 {
                let e = self.basis.rows[i].get(j) * amin.get(j);
                let f = self.basis.rows[i].get(j) * amax.get(j);
                lo.set(i, lo.get(i) + e.min(f));
                hi.set(i, hi.get(i) + e.max(f));
            }
        }
        Aabb { position: lo, size: hi - lo }
    }
    pub fn looking_at(&self, target: Vector3, up: Vector3, model_front: bool) -> Self {
        Self { basis: Basis::looking_at(target - self.origin, up, model_front), origin: self.origin }
    }
    pub fn interpolate(&self, o: &Self, w: f32) -> Self {
        let q = self.basis.to_quat().slerp(o.basis.to_quat(), w);
        let s = self.basis.scale().lerp(o.basis.scale(), w);
        Self { basis: Basis::from_quat(q).scaled_local(s), origin: self.origin.lerp(o.origin, w) }
    }
    pub fn is_equal_approx(&self, o: &Self) -> bool {
        self.basis.is_equal_approx(&o.basis) && self.origin.is_equal_approx(o.origin)
    }
    pub fn to_gl(&self) -> [f32; 16] {
        let r = &self.basis.rows;
        [
            r[0].x,
            r[1].x,
            r[2].x,
            0.0,
            r[0].y,
            r[1].y,
            r[2].y,
            0.0,
            r[0].z,
            r[1].z,
            r[2].z,
            0.0,
            self.origin.x,
            self.origin.y,
            self.origin.z,
            1.0,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D {
    pub x: Vector2,
    pub y: Vector2,
    pub origin: Vector2,
}
impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Transform2D {
    pub const IDENTITY: Self = Self { x: Vector2::new(1.0, 0.0), y: Vector2::new(0.0, 1.0), origin: Vector2::ZERO };
    pub fn from_rot_scale(rot: f32, scale: Vector2, origin: Vector2) -> Self {
        let (s, c) = rot.sin_cos();
        Self { x: Vector2::new(c, s) * scale.x, y: Vector2::new(-s, c) * scale.y, origin }
    }
    pub fn translation(o: Vector2) -> Self {
        Self { origin: o, ..Self::IDENTITY }
    }
    pub fn basis_xform(&self, v: Vector2) -> Vector2 {
        self.x * v.x + self.y * v.y
    }
    pub fn xform(&self, v: Vector2) -> Vector2 {
        self.basis_xform(v) + self.origin
    }
    pub fn mul(&self, o: &Self) -> Self {
        Self { x: self.basis_xform(o.x), y: self.basis_xform(o.y), origin: self.xform(o.origin) }
    }
    pub fn affine_inverse(&self) -> Self {
        let d = self.x.x * self.y.y - self.x.y * self.y.x;
        if d == 0.0 {
            return Self::IDENTITY;
        }
        let x = Vector2::new(self.y.y / d, -self.x.y / d);
        let y = Vector2::new(-self.y.x / d, self.x.x / d);
        let t = Self { x, y, origin: Vector2::ZERO };
        Self { x, y, origin: t.basis_xform(-self.origin) }
    }
    pub fn rotation(&self) -> f32 {
        self.x.y.atan2(self.x.x)
    }
    pub fn scale(&self) -> Vector2 {
        let d = self.x.x * self.y.y - self.x.y * self.y.x;
        Vector2::new(self.x.length(), self.y.length() * if d < 0.0 { -1.0 } else { 1.0 })
    }
    pub fn xform_rect(&self, r: Rect2) -> Rect2 {
        let p =
            [r.position, r.position + Vector2::new(r.size.x, 0.0), r.end(), r.position + Vector2::new(0.0, r.size.y)]
                .map(|p| self.xform(p));
        let a = p[0].min(p[1]).min(p[2]).min(p[3]);
        Rect2 { position: a, size: p[0].max(p[1]).max(p[2]).max(p[3]) - a }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
impl Default for Color {
    fn default() -> Self {
        Self { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }
    }
}
impl Color {
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
    pub fn mul(self, o: Self) -> Self {
        Self::new(self.r * o.r, self.g * o.g, self.b * o.b, self.a * o.a)
    }
    pub fn lerp(self, o: Self, t: f32) -> Self {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Self::new(l(self.r, o.r), l(self.g, o.g), l(self.b, o.b), l(self.a, o.a))
    }
    pub fn to_linear(self) -> Self {
        let f = |c: f32| if c < 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        Self::new(f(self.r), f(self.g), f(self.b), self.a)
    }
    pub fn arr(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
    pub fn luminance(self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
    pub fn from_html(s: &str) -> Option<Self> {
        let s = s.trim_start_matches('#');
        let h = |i: usize, n: usize| -> Option<f32> {
            let v = u32::from_str_radix(s.get(i * n..i * n + n)?, 16).ok()?;
            Some(if n == 1 { v * 17 } else { v } as f32 / 255.0)
        };
        let n = match s.len() {
            3 | 4 => 1,
            6 | 8 => 2,
            _ => return None,
        };
        let a = if s.len() == 4 || s.len() == 8 { h(3, n)? } else { 1.0 };
        Some(Self::new(h(0, n)?, h(1, n)?, h(2, n)?, a))
    }
    pub fn to_html(self, alpha: bool) -> String {
        let b = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut s = format!("{:02x}{:02x}{:02x}", b(self.r), b(self.g), b(self.b));
        if alpha {
            s += &format!("{:02x}", b(self.a));
        }
        s
    }
}

/// Column-major 4x4 matrix used for projections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);
impl Mat4 {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    pub fn mul(&self, o: &Self) -> Self {
        let mut r = [0.0; 16];
        for c in 0..4 {
            for i in 0..4 {
                r[c * 4 + i] = (0..4).map(|k| self.0[k * 4 + i] * o.0[c * 4 + k]).sum();
            }
        }
        Self(r)
    }
    pub fn xform4(&self, v: [f32; 4]) -> [f32; 4] {
        let mut r = [0.0; 4];
        for i in 0..4 {
            r[i] = (0..4).map(|k| self.0[k * 4 + i] * v[k]).sum();
        }
        r
    }
    pub fn perspective(fov_y_deg: f32, aspect: f32, near: f32, far: f32) -> Self {
        let half = fov_y_deg / 2.0 * (std::f32::consts::PI / 180.0);
        let f = half.cos() / half.sin();
        let d = far - near;
        Self([
            f / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            f,
            0.0,
            0.0,
            0.0,
            0.0,
            -(far + near) / d,
            -1.0,
            0.0,
            0.0,
            -2.0 * near * far / d,
            0.0,
        ])
    }
    pub fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Self {
        Self([
            2.0 / (r - l),
            0.0,
            0.0,
            0.0,
            0.0,
            2.0 / (t - b),
            0.0,
            0.0,
            0.0,
            0.0,
            -2.0 / (f - n),
            0.0,
            -(r + l) / (r - l),
            -(t + b) / (t - b),
            -(f + n) / (f - n),
            1.0,
        ])
    }
    pub fn inverse(&self) -> Self {
        let m = &self.0;
        let mut a = [[0.0f64; 8]; 4];
        for r in 0..4 {
            for c in 0..4 {
                a[r][c] = m[c * 4 + r] as f64;
            }
            a[r][4 + r] = 1.0;
        }
        for i in 0..4 {
            let p = (i..4).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs())).unwrap();
            a.swap(i, p);
            let d = a[i][i];
            if d == 0.0 {
                return Self::IDENTITY;
            }
            for c in 0..8 {
                a[i][c] /= d;
            }
            for r in 0..4 {
                if r != i {
                    let f = a[r][i];
                    for c in 0..8 {
                        a[r][c] -= f * a[i][c];
                    }
                }
            }
        }
        let mut o = [0.0; 16];
        for r in 0..4 {
            for c in 0..4 {
                o[c * 4 + r] = a[r][4 + c] as f32;
            }
        }
        Self(o)
    }
}

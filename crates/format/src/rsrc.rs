//! Binary resource container (RSRC, optionally zstd-block compressed as RSCC).
use crate::math::*;
use crate::reader::{unzstd, Reader, Res};
use crate::value::Value;
use std::borrow::Cow;

#[derive(Debug)]
pub struct External {
    pub kind: String,
    pub path: String,
    pub uid: u64,
}
#[derive(Debug)]
pub struct Internal {
    pub id: String,
    pub class: String,
    pub props: Vec<(String, Value)>,
}
#[derive(Debug)]
pub struct ResourceFile {
    pub class: String,
    pub script_class: String,
    pub external: Vec<External>,
    pub internal: Vec<Internal>,
}

fn decompress(b: &[u8]) -> Res<Vec<u8>> {
    let mut r = Reader::new(b);
    r.take(4)?;
    let mode = r.u32()?;
    let block = r.u32()? as usize;
    let total = r.u32()? as usize;
    if mode != 2 {
        return Err(format!("unsupported compression mode {mode}"));
    }
    let n = total.div_ceil(block).max(1);
    let n = if total % block == 0 { total / block + 1 } else { n };
    let sizes = (0..n).map(|_| r.u32()).collect::<Res<Vec<_>>>()?;
    let mut out = Vec::with_capacity(total);
    for s in sizes {
        let c = r.take(s as usize)?;
        let want = block.min(total - out.len());
        if want == 0 {
            break;
        }
        out.extend(unzstd(c, want)?);
    }
    Ok(out)
}

struct P<'a> {
    r: Reader<'a>,
    strings: Vec<String>,
}

pub fn parse(b: &[u8]) -> Res<ResourceFile> {
    let b: Cow<[u8]> = if b.starts_with(b"RSCC") { Cow::Owned(decompress(b)?) } else { Cow::Borrowed(b) };
    let mut r = Reader::new(&b);
    if b.starts_with(b"RSRC") {
        r.p = 4;
    }
    if r.u32()? != 0 {
        return Err("big-endian resources are not supported".into());
    }
    r.take(12)?;
    let format = r.u32()?;
    if format < 4 {
        return Err(format!("resource format {format} is too old"));
    }
    let class = r.string()?;
    r.u64()?;
    let flags = r.u32()?;
    r.u64()?;
    let script_class = if flags & 8 != 0 { r.string()? } else { String::new() };
    r.take(11 * 4)?;
    let strings = (0..r.u32()?).map(|_| r.string()).collect::<Res<Vec<_>>>()?;
    let mut external = vec![];
    for _ in 0..r.u32()? {
        external.push(External {
            kind: r.string()?,
            path: r.string()?,
            uid: if flags & 2 != 0 { r.u64()? } else { u64::MAX },
        });
    }
    let table = (0..r.u32()?).map(|_| Ok((r.string()?, r.u64()? as usize))).collect::<Res<Vec<_>>>()?;
    let mut p = P { r, strings };
    let mut internal = vec![];
    for (id, off) in table {
        p.r.p = off;
        let class = p.r.string()?;
        let n = p.r.u32()?;
        let mut props = Vec::with_capacity(n as usize);
        for _ in 0..n {
            props.push((p.name()?, p.value()?));
        }
        internal.push(Internal { id: id.trim_start_matches("local://").to_string(), class, props });
    }
    Ok(ResourceFile { class, script_class, external, internal })
}

impl P<'_> {
    fn name(&mut self) -> Res<String> {
        let id = self.r.u32()?;
        if id & 0x8000_0000 != 0 {
            let s = self.r.take((id & 0x7FFF_FFFF) as usize)?;
            let e = s.iter().position(|c| *c == 0).unwrap_or(s.len());
            return Ok(String::from_utf8_lossy(&s[..e]).into_owned());
        }
        self.strings.get(id as usize).cloned().ok_or_else(|| "bad string index".into())
    }
    fn v2(&mut self) -> Res<Vector2> {
        Ok(Vector2::new(self.r.f32()?, self.r.f32()?))
    }
    fn v3(&mut self) -> Res<Vector3> {
        Ok(Vector3::new(self.r.f32()?, self.r.f32()?, self.r.f32()?))
    }
    fn v4(&mut self) -> Res<Vector4> {
        Ok(Vector4::new(self.r.f32()?, self.r.f32()?, self.r.f32()?, self.r.f32()?))
    }
    fn v2i(&mut self) -> Res<Vector2i> {
        Ok(Vector2i::new(self.r.i32()?, self.r.i32()?))
    }
    fn basis(&mut self) -> Res<Basis> {
        Ok(Basis { rows: [self.v3()?, self.v3()?, self.v3()?] })
    }
    fn many<T>(&mut self, f: impl Fn(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        let n = self.r.u32()?;
        (0..n).map(|_| f(self)).collect()
    }
    fn value(&mut self) -> Res<Value> {
        Ok(match self.r.u32()? {
            1 => Value::Nil,
            2 => Value::Bool(self.r.u32()? != 0),
            3 => Value::Int(self.r.i32()? as i64),
            4 => Value::Float(self.r.f32()? as f64),
            5 => Value::String(self.r.string()?),
            10 => Value::Vector2(self.v2()?),
            11 => Value::Rect2(Rect2 { position: self.v2()?, size: self.v2()? }),
            12 => Value::Vector3(self.v3()?),
            13 => Value::Plane(Plane { normal: self.v3()?, d: self.r.f32()? }),
            14 => {
                let v = self.v4()?;
                Value::Quaternion(Quaternion::new(v.x, v.y, v.z, v.w))
            }
            15 => Value::Aabb(Aabb { position: self.v3()?, size: self.v3()? }),
            16 => Value::Basis(self.basis()?),
            17 => Value::Transform3D(Transform3D { basis: self.basis()?, origin: self.v3()? }),
            18 => Value::Transform2D(Transform2D { x: self.v2()?, y: self.v2()?, origin: self.v2()? }),
            20 => {
                let v = self.v4()?;
                Value::Color(Color::new(v.x, v.y, v.z, v.w))
            }
            22 => {
                let n = self.r.u16()?;
                let s = self.r.u16()?;
                let names = (0..n).map(|_| self.name()).collect::<Res<Vec<_>>>()?;
                let subs = (0..s & 0x7FFF).map(|_| self.name()).collect::<Res<Vec<_>>>()?;
                let mut o = if s & 0x8000 != 0 { "/".to_string() } else { String::new() };
                o += &names.join("/");
                for x in subs {
                    o.push(':');
                    o += &x;
                }
                Value::NodePath(o)
            }
            23 => Value::Int(self.r.u32()? as i64),
            24 => match self.r.u32()? {
                0 => Value::Nil,
                2 => Value::Internal(self.r.u32()? as usize),
                3 => Value::External(self.r.u32()? as usize),
                k => return Err(format!("unsupported object reference {k}")),
            },
            26 => {
                let n = self.r.u32()? & 0x7FFF_FFFF;
                Value::Dictionary((0..n).map(|_| Ok((self.value()?, self.value()?))).collect::<Res<_>>()?)
            }
            30 => {
                let n = self.r.u32()? & 0x7FFF_FFFF;
                Value::Array((0..n).map(|_| self.value()).collect::<Res<_>>()?)
            }
            31 => {
                let n = self.r.u32()? as usize;
                let v = self.r.take(n)?.to_vec();
                self.r.pad4(n)?;
                Value::Bytes(v)
            }
            32 => Value::Ints(self.many(|p| p.r.i32())?),
            33 => Value::Floats(self.many(|p| p.r.f32())?),
            34 => Value::Strings(self.many(|p| p.r.string())?),
            35 => Value::Vector3s(self.many(|p| p.v3())?),
            36 => Value::Colors(self.many(|p| p.v4().map(|v| Color::new(v.x, v.y, v.z, v.w)))?),
            37 => Value::Vector2s(self.many(|p| p.v2())?),
            40 => Value::Int(self.r.u64()? as i64),
            41 => Value::Float(self.r.f64()?),
            42 | 43 => Value::Nil,
            44 => Value::StringName(self.r.string()?),
            45 => Value::Vector2i(self.v2i()?),
            46 => Value::Rect2i(Rect2i { position: self.v2i()?, size: self.v2i()? }),
            47 => Value::Vector3i(Vector3i::new(self.r.i32()?, self.r.i32()?, self.r.i32()?)),
            48 => Value::Longs(self.many(|p| p.r.u64().map(|v| v as i64))?),
            49 => Value::Doubles(self.many(|p| p.r.f64())?),
            50 => Value::Vector4(self.v4()?),
            51 => {
                self.r.take(16)?;
                Value::Nil
            }
            52 => {
                let mut m = [0.0; 16];
                for v in &mut m {
                    *v = self.r.f32()?;
                }
                Value::Projection(m)
            }
            53 => Value::Vector4s(self.many(|p| p.v4())?),
            t => return Err(format!("unknown value type {t} at {}", self.r.p)),
        })
    }
}

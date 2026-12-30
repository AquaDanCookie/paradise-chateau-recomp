//! Resource loading from the game pack, with a path-keyed cache.
use crate::err;
use crate::image;
use crate::names::{name, N};
use crate::object::*;
use crate::ops::{conv, dict};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use pc_format::{rsrc, Pack, Value};
use rustc_hash::FxHashMap;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

pub struct Store {
    pub pack: Pack,
    pub uids: HashMap<String, String>,
    pub paths: HashMap<String, String>,
}
thread_local! {
    static STORE: OnceCell<Store> = const { OnceCell::new() };
    static CACHE: RefCell<FxHashMap<String, Obj>> = RefCell::default();
}
pub fn install(pack: Pack) {
    let uids = pc_format::project::uids(&pack);
    let paths = uids.iter().map(|(u, p)| (p.clone(), u.clone())).collect();
    STORE.with(|s| {
        let _ = s.set(Store { pack, uids, paths });
    });
}
pub fn store<R>(f: impl FnOnce(&Store) -> R) -> R {
    STORE.with(|s| f(s.get().expect("game data is not loaded")))
}
pub fn canonical(p: &str) -> String {
    if p.starts_with("uid://") {
        store(|s| s.uids.get(p).cloned()).unwrap_or_else(|| p.into())
    } else {
        p.into()
    }
}
pub fn exists(p: &str) -> bool {
    let p = canonical(p);
    script_by_path(&p).is_some() || store(|s| s.pack.resolve(&p).is_some())
}
pub fn bytes(p: &str) -> Option<Vec<u8>> {
    store(|s| s.pack.get(&s.pack.resolve(p)?).map(|b| b.to_vec()))
}

pub fn load(p: &str) -> Option<Obj> {
    let path = canonical(p);
    if let Some(s) = script_by_path(&path) {
        return script(s.idx).obj().cloned();
    }
    if let Some(o) = CACHE.with(|c| c.borrow().get(&path).cloned()) {
        return Some(o);
    }
    match read(&path) {
        Ok(o) => {
            if o.stored(N::resource_path).is_none() {
                o.put(N::resource_path, path.as_str().into());
            }
            CACHE.with(|c| c.borrow_mut().insert(path, o.clone()));
            Some(o)
        }
        Err(e) => {
            err(&format!("cannot load {path}: {e}"));
            None
        }
    }
}

fn read(path: &str) -> Result<Obj, String> {
    let file = store(|s| s.pack.resolve(path)).ok_or("not found")?;
    let ext = file.rsplit('.').next().unwrap_or("");
    let data = store(|s| s.pack.get(&file).map(|b| b.to_vec())).ok_or("not stored in the pack")?;
    match ext {
        "ctex" => {
            let (w, h) = image::ctex_size(&data).ok_or("bad texture header")?;
            let o = new_object(N::CompressedTexture2D);
            let _ = o.ext::<image::Tex>().src.set((data, w, h));
            Ok(o)
        }
        "po" => {
            let o = new_object(N::Translation);
            let text = String::from_utf8_lossy(&data).into_owned();
            let quoted = |l: &str| {
                l.split_once('"')
                    .and_then(|(_, r)| r.rsplit_once('"'))
                    .map_or(String::new(), |r| r.0.replace("\\n", "\n").replace("\\\"", "\""))
            };
            let mut id = String::new();
            let mut m = vec![];
            for l in text.lines() {
                if l.starts_with("msgid ") {
                    id = quoted(l);
                } else if l.starts_with("msgstr ") {
                    m.push((id.as_str().into(), quoted(l).into()));
                }
            }
            o.put(N::messages, crate::ops::dict(m));
            Ok(o)
        }
        "gdshader" => {
            let o = new_object(N::Shader);
            o.put(N::code, String::from_utf8_lossy(&data).into_owned().into());
            Ok(o)
        }
        "ogv" => {
            let o = new_object(N::VideoStreamTheora);
            o.put(N::file, path.into());
            Ok(o)
        }
        "tres" | "tscn" => text::read(&String::from_utf8_lossy(&data), path),
        "json" | "txt" | "cfg" => Err("not a resource".into()),
        "png" => {
            let o = new_object(N::ImageTexture);
            set_image(&o, image::png(&data)?);
            Ok(o)
        }
        _ => binary(&data, path),
    }
}
pub fn set_image(tex: &Obj, i: image::Img) {
    let im = new_object(N::Image);
    *im.ext::<image::ImgCell>().0.borrow_mut() = Some(i);
    tex.put(N::image, im.into());
}

fn binary(data: &[u8], path: &str) -> Result<Obj, String> {
    let f = rsrc::parse(data)?;
    let ext: Vec<Variant> = f
        .external
        .iter()
        .map(|e| {
            let u = pc_format::project::uid_text(e.uid);
            let p = store(|s| s.uids.get(&u).cloned()).unwrap_or_else(|| e.path.clone());
            load(&p).map_or_else(
                || {
                    err(&format!("{path}: missing dependency {p}"));
                    Nil
                },
                Object,
            )
        })
        .collect();
    let mut made: Vec<Variant> = vec![];
    let n = f.internal.len();
    for (i, r) in f.internal.into_iter().enumerate() {
        let props: Vec<(String, Variant)> = r.props.into_iter().map(|(k, v)| (k, convert(v, &ext, &made))).collect();
        let o = build(&r.class, props)?;
        if i + 1 < n {
            o.put(N::resource_path, format!("{path}::{}", r.id).into());
        }
        made.push(o.into());
    }
    made.pop().and_then(|v| v.obj().cloned()).ok_or_else(|| "empty resource".into())
}
fn build(class: &str, props: Vec<(String, Variant)>) -> Result<Obj, String> {
    let o = new_object(name(class));
    if let Some((_, s)) = props.iter().find(|p| p.0 == "script") {
        if let Some(s) = s.obj().and_then(script_of_res) {
            attach(&o, s);
        }
    }
    let _ = o.node.is_none() || return Err("node class in a resource file".into());
    for (k, v) in props {
        if k != "script" {
            sp(&o, name(&k), v);
        }
    }
    Ok(o)
}

/// A setting stored in the pack. Values the reader cannot decode count as missing.
pub fn project_setting(k: &str) -> Option<Variant> {
    thread_local!(static ALL: std::cell::OnceCell<FxHashMap<String, Variant>> = const { std::cell::OnceCell::new() });
    ALL.with(|a| {
        a.get_or_init(|| {
            store(|s| pc_format::project::settings(&s.pack))
                .into_iter()
                .map(|(k, v)| (k, convert(v, &[], &[])))
                .filter(|(_, v)| !v.is_nil())
                .collect()
        })
        .get(k)
        .cloned()
    })
}
fn convert(v: Value, ext: &[Variant], int: &[Variant]) -> Variant {
    match v {
        Value::Nil => Nil,
        Value::Bool(b) => Bool(b),
        Value::Int(i) => Int(i),
        Value::Float(f) => Float(f),
        Value::String(s) => s.into(),
        Value::StringName(s) => name(&s).into(),
        Value::NodePath(s) => NodePath(s.into()),
        Value::Vector2(v) => v.into(),
        Value::Vector2i(v) => v.into(),
        Value::Rect2(v) => v.into(),
        Value::Rect2i(v) => v.into(),
        Value::Vector3(v) => v.into(),
        Value::Vector3i(v) => v.into(),
        Value::Vector4(v) => Variant::Vector4(v),
        Value::Plane(v) => v.into(),
        Value::Quaternion(v) => v.into(),
        Value::Aabb(v) => v.into(),
        Value::Basis(v) => v.into(),
        Value::Transform3D(v) => v.into(),
        Value::Transform2D(v) => v.into(),
        Value::Projection(_) => Nil,
        Value::Color(v) => v.into(),
        Value::External(i) => ext.get(i).cloned().unwrap_or_default(),
        Value::Internal(i) => int.get(i).cloned().unwrap_or_default(),
        Value::Dictionary(d) => {
            dict(d.into_iter().map(|(k, v)| (convert(k, ext, int), convert(v, ext, int))).collect())
        }
        Value::Array(a) => a.into_iter().map(|v| convert(v, ext, int)).collect::<Vec<_>>().into(),
        Value::Bytes(v) => v.into(),
        Value::Ints(v) => v.into(),
        Value::Longs(v) => v.into(),
        Value::Floats(v) => v.into(),
        Value::Doubles(v) => v.into(),
        Value::Strings(v) => v.into_iter().map(Rc::<str>::from).collect::<Vec<_>>().into(),
        Value::Vector2s(v) => v.into(),
        Value::Vector3s(v) => v.into(),
        Value::Colors(v) => v.into(),
        Value::Vector4s(v) => v.into(),
    }
}

/// Text resources. Only the constructs that exported dialogue files use are supported.
mod text {
    use super::*;
    struct P<'a> {
        s: &'a [u8],
        p: usize,
        ext: HashMap<String, Variant>,
        sub: HashMap<String, Variant>,
    }
    type R<T> = Result<T, String>;

    impl P<'_> {
        fn ws(&mut self) {
            while let Some(c) = self.s.get(self.p) {
                if c.is_ascii_whitespace() {
                    self.p += 1;
                } else if *c == b';' {
                    while self.s.get(self.p).is_some_and(|c| *c != b'\n') {
                        self.p += 1;
                    }
                } else {
                    break;
                }
            }
        }
        fn peek(&mut self) -> u8 {
            self.ws();
            self.s.get(self.p).copied().unwrap_or(0)
        }
        fn eat(&mut self, c: u8) -> bool {
            if self.peek() == c {
                self.p += 1;
                true
            } else {
                false
            }
        }
        fn expect(&mut self, c: u8) -> R<()> {
            if self.eat(c) {
                Ok(())
            } else {
                Err(format!("expected '{}' at byte {}", c as char, self.p))
            }
        }
        fn word(&mut self) -> String {
            self.ws();
            let b = self.p;
            while self.s.get(self.p).is_some_and(|c| c.is_ascii_alphanumeric() || b"_/.-+".contains(c)) {
                self.p += 1;
            }
            String::from_utf8_lossy(&self.s[b..self.p]).into_owned()
        }
        fn string(&mut self) -> R<String> {
            self.expect(b'"')?;
            let mut o = vec![];
            loop {
                let c = *self.s.get(self.p).ok_or("unterminated string")?;
                self.p += 1;
                match c {
                    b'"' => return Ok(String::from_utf8_lossy(&o).into_owned()),
                    b'\\' => {
                        let e = *self.s.get(self.p).ok_or("unterminated escape")?;
                        self.p += 1;
                        match e {
                            b'n' => o.push(b'\n'),
                            b't' => o.push(b'\t'),
                            b'r' => o.push(b'\r'),
                            b'u' => {
                                let h = std::str::from_utf8(self.s.get(self.p..self.p + 4).ok_or("bad escape")?)
                                    .map_err(|e| e.to_string())?;
                                self.p += 4;
                                let c = u32::from_str_radix(h, 16).map_err(|e| e.to_string())?;
                                o.extend(char::from_u32(c).unwrap_or('?').to_string().bytes());
                            }
                            c => o.push(c),
                        }
                    }
                    c => o.push(c),
                }
            }
        }
        fn list(&mut self, end: u8) -> R<Vec<Variant>> {
            let mut v = vec![];
            while !self.eat(end) {
                v.push(self.value()?);
                self.eat(b',');
            }
            Ok(v)
        }
        fn value(&mut self) -> R<Variant> {
            Ok(match self.peek() {
                b'"' => self.string()?.into(),
                b'&' => {
                    self.p += 1;
                    name(&self.string()?).into()
                }
                b'^' => {
                    self.p += 1;
                    NodePath(self.string()?.into())
                }
                b'[' => {
                    self.p += 1;
                    self.list(b']')?.into()
                }
                b'{' => {
                    self.p += 1;
                    let mut v = vec![];
                    while !self.eat(b'}') {
                        let k = self.value()?;
                        self.expect(b':')?;
                        v.push((k, self.value()?));
                        self.eat(b',');
                    }
                    dict(v)
                }
                c if c.is_ascii_digit() || c == b'-' || c == b'.' => {
                    let w = self.word();
                    if w.contains(['.', 'e']) {
                        Float(parse_float(&w))
                    } else {
                        Int(parse_int(&w))
                    }
                }
                _ => {
                    let w = self.word();
                    match w.as_str() {
                        "null" | "nil" => return Ok(Nil),
                        "true" => return Ok(Bool(true)),
                        "false" => return Ok(Bool(false)),
                        "inf" => return Ok(Float(f64::INFINITY)),
                        "nan" => return Ok(Float(f64::NAN)),
                        "" => return Err(format!("unexpected character at byte {}", self.p)),
                        _ => {}
                    }
                    if self.eat(b'[') {
                        let mut d = 1;
                        while d > 0 {
                            match self.s.get(self.p).ok_or("unterminated type")? {
                                b'[' => d += 1,
                                b']' => d -= 1,
                                _ => {}
                            }
                            self.p += 1;
                        }
                    }
                    self.expect(b'(')?;
                    let a = self.list(b')')?;
                    match w.as_str() {
                        "ExtResource" => self.ext.get(&*a[0].str()).cloned().unwrap_or_default(),
                        "SubResource" => self.sub.get(&*a[0].str()).cloned().unwrap_or_default(),
                        "Array" | "Dictionary" => a.into_iter().next().unwrap_or_default(),
                        w => {
                            let t = (0..39)
                                .map(VT::from_u8)
                                .find(|t| format!("{t:?}") == w)
                                .ok_or_else(|| format!("unknown type {w}"))?;
                            if t >= VT::PackedByteArray {
                                conv(a.into(), t)
                            } else {
                                crate::builtin::ctor(t, &a)
                            }
                        }
                    }
                }
            })
        }
        fn props(&mut self) -> R<Vec<(String, Variant)>> {
            let mut v = vec![];
            while !matches!(self.peek(), b'[' | 0) {
                let k = if self.peek() == b'"' { self.string()? } else { self.word() };
                self.expect(b'=')?;
                v.push((k, self.value()?));
            }
            Ok(v)
        }
    }
    pub fn read(s: &str, path: &str) -> R<Obj> {
        let mut p = P { s: s.as_bytes(), p: 0, ext: Default::default(), sub: Default::default() };
        let mut class = "Resource".to_string();
        while p.eat(b'[') {
            let tag = p.word();
            let mut at: HashMap<String, Variant> = Default::default();
            while !p.eat(b']') {
                let k = p.word();
                p.expect(b'=')?;
                at.insert(k, p.value()?);
            }
            let g = |k: &str| at.get(k).map(|v| v.str().to_string()).unwrap_or_default();
            match tag.as_str() {
                "gd_resource" => class = g("type"),
                "ext_resource" => {
                    let u = g("uid");
                    let f = store(|s| s.uids.get(&u).cloned()).unwrap_or_else(|| g("path"));
                    let r = load(&f).map_or(Nil, Object);
                    p.ext.insert(g("id"), r);
                }
                "sub_resource" => {
                    let v = p.props()?;
                    let o = build(&g("type"), v)?;
                    o.put(N::resource_path, format!("{path}::{}", g("id")).into());
                    p.sub.insert(g("id"), o.into());
                }
                "resource" => {
                    let v = p.props()?;
                    return build(&class, v);
                }
                t => return Err(format!("unsupported section [{t}]")),
            }
        }
        Err("no [resource] section".into())
    }
}

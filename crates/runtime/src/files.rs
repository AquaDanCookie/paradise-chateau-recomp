//! File access, config files, JSON and regular expressions.
use crate::err;
use crate::names::{Name, N};
use crate::object::*;
use crate::ops::{dict, iter};
use crate::resource;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::{Cell, OnceCell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;
#[allow(unused_imports)]
use std::string::String as Str;

thread_local! { static LAST: Cell<i64> = const { Cell::new(0) }; static USER: OnceCell<PathBuf> = const { OnceCell::new() }; }
pub fn set_user_dir(p: PathBuf) {
    let _ = std::fs::create_dir_all(&p);
    USER.with(|u| {
        let _ = u.set(p);
    });
}
pub fn user_dir() -> PathBuf {
    USER.with(|u| u.get().cloned().unwrap_or_else(|| "save".into()))
}
/// Writes a whole file or leaves the old one alone, so a crash or power cut cannot leave half a save.
pub fn replace(to: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, to)
}
pub fn real_path(p: &str) -> PathBuf {
    match p.strip_prefix("user://") {
        Some(r) => user_dir().join(r),
        None => PathBuf::from(p),
    }
}

/// Directory listing of the pack, with import and remap suffixes removed.
pub fn list(p: &str) -> Vec<Str> {
    let d = p.trim_start_matches("res://").trim_end_matches('/').to_string() + "/";
    let d = if d == "/" { Str::new() } else { d };
    let mut v: Vec<Str> = resource::store(|s| {
        s.pack
            .names()
            .filter_map(|n| n.strip_prefix(&d))
            .map(|r| match r.split_once('/') {
                Some((h, _)) => format!("{h}/"),
                None => r.trim_end_matches(".remap").trim_end_matches(".import").to_string(),
            })
            .collect()
    });
    v.sort();
    v.dedup();
    v
}

#[derive(Default)]
pub struct FileState {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
    write: RefCell<Option<PathBuf>>,
}
impl Drop for FileState {
    fn drop(&mut self) {
        flush(self);
    }
}
fn flush(f: &FileState) {
    let Some(p) = &*f.write.borrow() else { return };
    if let Err(e) = replace(p, &f.data.borrow()) {
        err(&format!("cannot write {}: {e}", p.display()));
    }
}
pub fn file_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let f = o.ext::<FileState>();
    let take = |n: usize| -> Vec<u8> {
        let d = f.data.borrow();
        let b = f.pos.get().min(d.len());
        let e = (b + n).min(d.len());
        f.pos.set(e);
        d[b..e].to_vec()
    };
    Some(match m {
        N::get_as_text => Str::from_utf8_lossy(&f.data.borrow()).into_owned().into(),
        N::store_string => {
            f.data.borrow_mut().extend(a[0].str().bytes());
            Bool(true)
        }
        N::store_line => {
            f.data.borrow_mut().extend(a[0].str().bytes());
            f.data.borrow_mut().push(b'\n');
            Bool(true)
        }
        N::get_line => {
            let n = {
                let d = f.data.borrow();
                d[f.pos.get().min(d.len())..].iter().position(|c| *c == b'\n').map_or(usize::MAX / 2, |i| i + 1)
            };
            Str::from_utf8_lossy(&take(n)).trim_end_matches(['\n', '\r']).into()
        }
        N::eof_reached => Bool(f.pos.get() >= f.data.borrow().len()),
        N::get_length => Int(f.data.borrow().len() as i64),
        N::get_buffer => take(a[0].int() as usize).into(),
        N::store_buffer => {
            if let PackedByteArray(b) = &a[0] {
                f.data.borrow_mut().extend(b.borrow().iter());
            }
            Bool(true)
        }
        N::flush => {
            flush(&f);
            Nil
        }
        N::close => {
            flush(&f);
            *f.write.borrow_mut() = None;
            Nil
        }
        N::is_open => Bool(true),
        N::get_error => Int(0),
        _ => return None,
    })
}
fn open(p: &str, mode: i64) -> Variant {
    let o = new_object(N::FileAccess);
    let f = o.ext::<FileState>();
    let data = if mode == 2 {
        *f.write.borrow_mut() = Some(real_path(p));
        Some(vec![])
    } else {
        read(p)
    };
    match data {
        Some(d) => {
            *f.data.borrow_mut() = d;
            LAST.with(|l| l.set(0));
            o.into()
        }
        None => {
            LAST.with(|l| l.set(7));
            Nil
        }
    }
}
fn read(p: &str) -> Option<Vec<u8>> {
    if p.starts_with("res://") {
        resource::bytes(p)
    } else {
        std::fs::read(real_path(p)).ok()
    }
}

#[derive(Default)]
pub struct DirState {
    items: RefCell<Vec<Str>>,
    at: Cell<usize>,
}
pub fn dir_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let d = o.ext::<DirState>();
    let strs = |dirs: bool| -> Variant {
        d.items
            .borrow()
            .iter()
            .filter(|s| s.ends_with('/') == dirs)
            .map(|s| Rc::<str>::from(s.trim_end_matches('/')))
            .collect::<Vec<_>>()
            .into()
    };
    let path = |i: usize| {
        let p = a[i].str();
        if p.contains("://") {
            real_path(&p)
        } else {
            real_path(&o.ps(N::path)).join(&*p)
        }
    };
    let code = |r: std::io::Result<()>| Int(if r.is_ok() { 0 } else { 1 });
    Some(match m {
        N::get_files => strs(false),
        N::get_directories => strs(true),
        N::list_dir_begin => {
            d.at.set(0);
            Int(0)
        }
        N::get_next => {
            let i = d.at.get();
            d.at.set(i + 1);
            d.items.borrow().get(i).map_or("", |s| s.trim_end_matches('/')).into()
        }
        N::list_dir_end => Nil,
        N::current_is_dir => Bool(d.items.borrow().get(d.at.get().wrapping_sub(1)).is_some_and(|s| s.ends_with('/'))),
        N::file_exists => Bool(path(0).is_file()),
        N::dir_exists => Bool(path(0).is_dir()),
        N::make_dir | N::make_dir_recursive => code(std::fs::create_dir_all(path(0))),
        N::remove => code(std::fs::remove_file(path(0))),
        N::rename => code(std::fs::rename(path(0), path(1))),
        _ => return None,
    })
}
fn dir_open(p: &str) -> Variant {
    let items = if p.starts_with("res://") {
        list(p)
    } else {
        let Ok(r) = std::fs::read_dir(real_path(p)) else {
            LAST.with(|l| l.set(31));
            return Nil;
        };
        let mut v: Vec<Str> = r
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned() + if e.path().is_dir() { "/" } else { "" })
            .collect();
        v.sort();
        v
    };
    let o = new_object(N::DirAccess);
    o.put(N::path, p.into());
    *o.ext::<DirState>().items.borrow_mut() = items;
    o.into()
}

#[derive(Default)]
pub struct Config(RefCell<Vec<(Str, Vec<(Str, Variant)>)>>);
pub fn config_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let c = o.ext::<Config>();
    let find = |s: &str, k: &str| {
        c.0.borrow().iter().find(|x| x.0 == s).and_then(|x| x.1.iter().find(|y| y.0 == k).map(|y| y.1.clone()))
    };
    Some(match m {
        N::load => {
            let Some(b) = read(&a[0].str()) else { return Some(Int(7)) };
            let mut out: Vec<(Str, Vec<(Str, Variant)>)> = vec![];
            for l in Str::from_utf8_lossy(&b).lines().map(str::trim) {
                if let Some(s) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    out.push((s.into(), vec![]));
                } else if let Some((k, v)) = l.split_once('=') {
                    if out.is_empty() {
                        out.push((Str::new(), vec![]));
                    }
                    out.last_mut()
                        .unwrap()
                        .1
                        .push((k.trim().into(), json_parse(v.trim()).unwrap_or_else(|| v.trim().into())));
                }
            }
            *c.0.borrow_mut() = out;
            Int(0)
        }
        N::save => {
            let s: Str =
                c.0.borrow()
                    .iter()
                    .map(|(s, kv)| {
                        format!(
                            "[{s}]\n\n{}\n",
                            kv.iter().map(|(k, v)| format!("{k}={}\n", json_text(v, "", ""))).collect::<Str>()
                        )
                    })
                    .collect();
            match replace(&real_path(&a[0].str()), s.as_bytes()) {
                Ok(_) => Int(0),
                Err(_) => Int(1),
            }
        }
        N::get_value => find(&a[0].str(), &a[1].str()).unwrap_or_else(|| a.get(2).cloned().unwrap_or_default()),
        N::has_section_key => Bool(find(&a[0].str(), &a[1].str()).is_some()),
        N::has_section => Bool(c.0.borrow().iter().any(|x| x.0 == *a[0].str())),
        N::set_value => {
            let (s, k) = (a[0].str().to_string(), a[1].str().to_string());
            let mut c = c.0.borrow_mut();
            let i = c.iter().position(|x| x.0 == s).unwrap_or_else(|| {
                c.push((s, vec![]));
                c.len() - 1
            });
            match c[i].1.iter_mut().find(|x| x.0 == k) {
                Some(x) => x.1 = a[2].clone(),
                None => c[i].1.push((k, a[2].clone())),
            }
            Nil
        }
        N::get_sections => c.0.borrow().iter().map(|x| Rc::<str>::from(&*x.0)).collect::<Vec<_>>().into(),
        _ => return None,
    })
}

pub fn json_text(v: &Variant, indent: &str, cur: &str) -> Str {
    let q = |s: &str| {
        let mut o = Str::from("\"");
        for c in s.chars() {
            match c {
                '"' => o += "\\\"",
                '\\' => o += "\\\\",
                '\n' => o += "\\n",
                '\t' => o += "\\t",
                '\r' => o += "\\r",
                c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
                c => o.push(c),
            }
        }
        o + "\""
    };
    let next = format!("{cur}{indent}");
    let (nl, pad, end) = if indent.is_empty() { ("", "", "") } else { ("\n", &*next, cur) };
    let wrap = |b: &str, v: Vec<Str>, e: &str| {
        if v.is_empty() {
            format!("{b}{e}")
        } else {
            format!("{b}{nl}{pad}{}{nl}{end}{e}", v.join(&format!(",{nl}{pad}")))
        }
    };
    match v {
        Nil => "null".into(),
        Bool(b) => b.to_string(),
        Int(i) => i.to_string(),
        Float(f) => {
            if f.is_finite() {
                ftext(*f)
            } else {
                "null".into()
            }
        }
        Dictionary(d) => wrap(
            "{",
            d.borrow()
                .iter()
                .map(|(k, x)| {
                    format!(
                        "{}:{}{}",
                        q(&k.str()),
                        if indent.is_empty() { "" } else { " " },
                        json_text(x, indent, &next)
                    )
                })
                .collect(),
            "}",
        ),
        Array(_)
        | PackedStringArray(_)
        | PackedInt32Array(_)
        | PackedInt64Array(_)
        | PackedFloat32Array(_)
        | PackedFloat64Array(_) => wrap("[", iter(v).map(|x| json_text(&x, indent, &next)).collect(), "]"),
        v => q(&v.str()),
    }
}
/// JSON numbers always parse as floats, as in the original engine.
pub fn json_parse(s: &str) -> Option<Variant> {
    fn ws(b: &[u8], p: &mut usize) {
        while b.get(*p).is_some_and(|c| c.is_ascii_whitespace()) {
            *p += 1;
        }
    }
    fn string(b: &[u8], p: &mut usize) -> Option<Str> {
        *p += 1;
        let mut o: Vec<u8> = vec![];
        loop {
            let c = *b.get(*p)?;
            *p += 1;
            match c {
                b'"' => return Str::from_utf8(o).ok(),
                b'\\' => {
                    let e = *b.get(*p)?;
                    *p += 1;
                    match e {
                        b'n' => o.push(b'\n'),
                        b't' => o.push(b'\t'),
                        b'r' => o.push(b'\r'),
                        b'b' => o.push(8),
                        b'f' => o.push(12),
                        b'u' => {
                            let c = u32::from_str_radix(std::str::from_utf8(b.get(*p..*p + 4)?).ok()?, 16).ok()?;
                            *p += 4;
                            o.extend(char::from_u32(c).unwrap_or('?').to_string().bytes());
                        }
                        c => o.push(c),
                    }
                }
                c => o.push(c),
            }
        }
    }
    fn val(b: &[u8], p: &mut usize) -> Option<Variant> {
        ws(b, p);
        Some(match *b.get(*p)? {
            b'{' => {
                *p += 1;
                let mut v = vec![];
                loop {
                    ws(b, p);
                    match *b.get(*p)? {
                        b'}' => {
                            *p += 1;
                            break;
                        }
                        b',' => *p += 1,
                        b'"' => {
                            let k = string(b, p)?;
                            ws(b, p);
                            if *b.get(*p)? != b':' {
                                return None;
                            }
                            *p += 1;
                            v.push((k.into(), val(b, p)?));
                        }
                        _ => return None,
                    }
                }
                dict(v)
            }
            b'[' => {
                *p += 1;
                let mut v = vec![];
                loop {
                    ws(b, p);
                    match *b.get(*p)? {
                        b']' => {
                            *p += 1;
                            break;
                        }
                        b',' => *p += 1,
                        _ => v.push(val(b, p)?),
                    }
                }
                v.into()
            }
            b'"' => string(b, p)?.into(),
            _ => {
                let s = *p;
                while b.get(*p).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    *p += 1;
                }
                match std::str::from_utf8(&b[s..*p]).ok()? {
                    "true" => Bool(true),
                    "false" => Bool(false),
                    "null" => Nil,
                    w => Float(w.parse().ok()?),
                }
            }
        })
    }
    let (b, mut p) = (s.as_bytes(), 0);
    let v = val(b, &mut p)?;
    ws(b, &mut p);
    (p == b.len()).then_some(v)
}

#[derive(Default)]
pub struct Re(RefCell<Option<Rc<fancy_regex::Regex>>>);
#[derive(Default)]
pub struct ReMatch {
    groups: RefCell<Vec<Option<(usize, Str)>>>,
    names: RefCell<Vec<Option<Str>>>,
}
fn make_match(re: &fancy_regex::Regex, s: &str, c: &fancy_regex::Captures) -> Variant {
    let o = new_object(N::RegExMatch);
    let m = o.ext::<ReMatch>();
    *m.groups.borrow_mut() =
        (0..c.len()).map(|i| c.get(i).map(|g| (s[..g.start()].chars().count(), g.as_str().to_string()))).collect();
    *m.names.borrow_mut() = re.capture_names().map(|n| n.map(str::to_string)).collect();
    o.put(N::subject, s.into());
    o.into()
}
fn compile(o: &Obj, p: &str) -> Variant {
    match fancy_regex::Regex::new(p) {
        Ok(r) => {
            *o.ext::<Re>().0.borrow_mut() = Some(Rc::new(r));
            Int(0)
        }
        Err(e) => {
            err(&format!("regex: {e}"));
            Int(1)
        }
    }
}
pub fn regex_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    if m == N::compile {
        return Some(compile(o, &a[0].str()));
    }
    let re = o.ext::<Re>().0.borrow().clone();
    if m == N::is_valid {
        return Some(Bool(re.is_some()));
    }
    let re = re?;
    let s = a.first().map(|s| s.str()).unwrap_or_default();
    let from: usize = s.chars().take(a.get(1).map_or(0, |v| v.int().max(0) as usize)).map(char::len_utf8).sum();
    Some(match m {
        N::search => re.captures_from_pos(&s, from).ok().flatten().map_or(Nil, |c| make_match(&re, &s, &c)),
        N::search_all => re.captures_iter(&s).flatten().map(|c| make_match(&re, &s, &c)).collect::<Vec<_>>().into(),
        N::sub => {
            let r = a[1].str();
            if a.get(2).is_some_and(|b| b.truthy()) { re.replace_all(&s, &*r) } else { re.replace(&s, &*r) }
                .into_owned()
                .into()
        }
        _ => return None,
    })
}
pub fn match_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let x = o.ext::<ReMatch>();
    let ix = || match a.first() {
        None => Some(0),
        Some(Int(i)) => Some(*i as usize),
        Some(n) => x.names.borrow().iter().position(|k| k.as_deref() == Some(&*n.str())),
    };
    let g = ix().and_then(|i| x.groups.borrow().get(i).cloned().flatten());
    Some(match m {
        N::get_string => g.map_or("".into(), |g| g.1.into()),
        N::get_start => Int(g.map_or(-1, |g| g.0 as i64)),
        N::get_end => Int(g.map_or(-1, |g| (g.0 + g.1.chars().count()) as i64)),
        N::get_group_count => Int(x.groups.borrow().len() as i64 - 1),
        N::get_strings => x
            .groups
            .borrow()
            .iter()
            .map(|g| Rc::<str>::from(g.as_ref().map_or("", |g| &g.1)))
            .collect::<Vec<_>>()
            .into(),
        N::get_names => dict(
            x.names.borrow().iter().enumerate().filter_map(|(i, n)| Some((n.clone()?.into(), Int(i as i64)))).collect(),
        ),
        N::get_subject => o.p(N::subject),
        _ => return None,
    })
}
pub fn datetime() -> Variant {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (days, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    dict(
        [
            ("year", yoe + era * 400 + (month <= 2) as i64),
            ("month", month),
            ("day", doy - (153 * mp + 2) / 5 + 1),
            ("weekday", (days + 4).rem_euclid(7)),
            ("hour", s / 3600),
            ("minute", s / 60 % 60),
            ("second", s % 60),
        ]
        .map(|(k, v)| (k.into(), Int(v)))
        .to_vec(),
    )
}
pub fn statics(c: Name, m: Name, a: &[Variant]) -> Option<Variant> {
    let p = || a[0].str();
    Some(match (c, m) {
        (N::FileAccess, N::open) => open(&p(), a[1].int()),
        (N::FileAccess, N::file_exists) => {
            Bool(if p().starts_with("res://") { resource::exists(&p()) } else { real_path(&p()).is_file() })
        }
        (N::FileAccess, N::get_open_error) => Int(LAST.with(|l| l.get())),
        (N::FileAccess, N::get_file_as_string) => {
            Str::from_utf8_lossy(&read(&p()).unwrap_or_default()).into_owned().into()
        }
        (N::FileAccess, N::get_file_as_bytes) => read(&p()).unwrap_or_default().into(),
        (N::FileAccess, N::get_modified_time) => Int(std::fs::metadata(real_path(&p()))
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64)),
        (N::DirAccess, N::open) => dir_open(&p()),
        (N::DirAccess, N::dir_exists_absolute) => Bool(real_path(&p()).is_dir()),
        (N::DirAccess, N::make_dir_recursive_absolute | N::make_dir_absolute) => {
            Int(std::fs::create_dir_all(real_path(&p())).is_err() as i64)
        }
        (N::DirAccess, N::remove_absolute) => Int(std::fs::remove_file(real_path(&p())).is_err() as i64),
        (N::DirAccess, N::rename_absolute) => {
            Int(std::fs::rename(real_path(&p()), real_path(&a[1].str())).is_err() as i64)
        }
        (N::JSON, N::stringify) => json_text(&a[0], &a.get(1).map_or("".into(), |i| i.str()), "").into(),
        (N::JSON, N::parse_string) => json_parse(&p()).unwrap_or_default(),
        (N::RegEx, N::create_from_string) => {
            let o = new_object(N::RegEx);
            compile(&o, &p());
            o.into()
        }
        _ => return None,
    })
}

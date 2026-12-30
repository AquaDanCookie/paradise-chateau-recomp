//! Project settings and the resource UID table.
use crate::{gdc, reader::Reader, Pack, Value};
use std::collections::HashMap;

/// Base-34 text form of a resource UID (`a`-`y`, then `0`-`8`).
pub fn uid_text(mut id: u64) -> String {
    let mut s = vec![];
    loop {
        let c = (id % 34) as u8;
        s.push(if c < 25 { b'a' + c } else { b'0' + c - 25 });
        id /= 34;
        if id == 0 {
            break;
        }
    }
    s.reverse();
    format!("uid://{}", String::from_utf8(s).unwrap())
}

/// Maps `uid://...` strings to resource paths.
pub fn uids(p: &Pack) -> HashMap<String, String> {
    fn read(b: &[u8]) -> Option<HashMap<String, String>> {
        let mut r = Reader::new(b);
        let mut m = HashMap::new();
        for _ in 0..r.u32().ok()? {
            m.insert(uid_text(r.u64().ok()?), r.string().ok()?);
        }
        Some(m)
    }
    p.get(".godot/uid_cache.bin").and_then(read).unwrap_or_default()
}

/// Settings with simple types, in file order. Object-valued entries (input events) come back as `Nil`.
pub fn settings(p: &Pack) -> Vec<(String, Value)> {
    fn read(b: &[u8]) -> Option<Vec<(String, Value)>> {
        let mut r = Reader::new(b);
        r.take(4).ok()?;
        let mut v = vec![];
        for _ in 0..r.u32().ok()? {
            let k = r.string().ok()?;
            let n = r.u32().ok()? as usize;
            v.push((k, gdc::decode_variant(&mut Reader::new(r.take(n).ok()?)).unwrap_or(Value::Nil)));
        }
        Some(v)
    }
    p.get("project.binary").and_then(read).unwrap_or_default()
}

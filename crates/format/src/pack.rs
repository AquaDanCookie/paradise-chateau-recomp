//! Pack archive (GDPC) directory.
use crate::reader::{Reader, Res};
use std::collections::BTreeMap;

pub struct Pack {
    data: Vec<u8>,
    files: BTreeMap<String, (usize, usize)>,
}

impl Pack {
    pub fn empty() -> Self {
        Self { data: vec![], files: BTreeMap::new() }
    }
    pub fn open(path: &std::path::Path) -> Res<Self> {
        Self::parse(std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }
    pub fn parse(data: Vec<u8>) -> Res<Self> {
        let mut r = Reader::new(&data);
        if r.take(4)? != b"GDPC" {
            return Err("not a game pack".into());
        }
        let version = r.u32()?;
        r.take(12)?;
        let flags = r.u32()?;
        if flags & 1 != 0 {
            return Err("encrypted packs are not supported".into());
        }
        let mut base = r.u64()?;
        match version {
            2 => {
                r.take(64)?;
            }
            3 | 4 => r.p = r.u64()? as usize,
            _ => return Err(format!("unsupported pack version {version}")),
        }
        if version == 2 && flags & 2 == 0 {
            base = 0;
        }
        let mut files = BTreeMap::new();
        for _ in 0..r.u32()? {
            let name = r.string()?;
            let off = (base + r.u64()?) as usize;
            let size = r.u64()? as usize;
            r.take(16)?;
            let fl = r.u32()?;
            if fl & 2 != 0 {
                continue;
            }
            if off.checked_add(size).is_none_or(|e| e > data.len()) {
                return Err(format!("truncated pack: {name}"));
            }
            files.insert(name.trim_start_matches("res://").to_string(), (off, size));
        }
        Ok(Self { data, files })
    }
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        let (o, s) = *self.files.get(path.trim_start_matches("res://"))?;
        Some(&self.data[o..o + s])
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(|s| s.as_str())
    }
    pub fn text(&self, path: &str) -> Option<String> {
        Some(String::from_utf8_lossy(self.get(path)?).into_owned())
    }

    /// Follows `.remap` and `.import` redirects to the file that is actually stored.
    pub fn resolve(&self, path: &str) -> Option<String> {
        let p = path.trim_start_matches("res://");
        for ext in ["remap", "import"] {
            if let Some(t) = self.text(&format!("{p}.{ext}")) {
                for l in t.lines() {
                    if let Some((k, v)) = l.split_once('=') {
                        if k == "path" || k.starts_with("path.") {
                            return Some(v.trim().trim_matches('"').trim_start_matches("res://").to_string());
                        }
                    }
                }
            }
        }
        self.files.contains_key(p).then(|| p.to_string())
    }
}

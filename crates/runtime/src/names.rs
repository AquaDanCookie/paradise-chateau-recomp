//! Interned strings. Runtime names are compile-time constants; everything else is added on demand.
use rustc_hash::FxHashMap;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Name(pub u32);

include!(concat!(env!("OUT_DIR"), "/names.rs"));

#[derive(Default)]
struct Table {
    map: FxHashMap<&'static str, u32>,
    list: Vec<&'static str>,
}

thread_local! {
    static TABLE: RefCell<Table> = RefCell::new({
        let mut t = Table::default();
        for (i, n) in BUILTIN_NAMES.iter().enumerate() { t.map.insert(n, i as u32); t.list.push(n); }
        t
    });
}

pub fn name(s: &str) -> Name {
    TABLE.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(i) = t.map.get(s) {
            return Name(*i);
        }
        let s: &'static str = Box::leak(s.to_string().into_boxed_str());
        let i = t.list.len() as u32;
        t.map.insert(s, i);
        t.list.push(s);
        Name(i)
    })
}
impl Name {
    pub fn as_str(self) -> &'static str {
        TABLE.with(|t| t.borrow().list[self.0 as usize])
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}
impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

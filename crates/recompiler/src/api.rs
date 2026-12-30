//! Engine class metadata: constants, enums, singletons and builtin names.
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct NativeClass {
    pub parent: String,
    pub consts: HashMap<String, i64>,
    pub enums: HashMap<String, Vec<String>>,
}

#[derive(Default)]
pub struct Api {
    pub classes: HashMap<String, NativeClass>,
    pub globals: HashMap<String, i64>,
    pub genums: HashMap<String, Vec<String>>,
    pub singletons: HashSet<String>,
    pub utility: HashSet<String>,
    pub builtin: HashSet<String>,
}

impl Api {
    pub fn load() -> Self {
        let mut a = Api::default();
        for l in include_str!("api.txt").lines() {
            let mut w = l.split(' ');
            let kind = w.next().unwrap();
            let (mut consts, mut enums) = (HashMap::new(), HashMap::new());
            let head = if kind == "class" {
                (w.next().unwrap().to_string(), w.next().unwrap_or("").to_string())
            } else {
                Default::default()
            };
            let mut plain = HashSet::new();
            for t in w {
                if let Some((n, v)) = t.split_once('{') {
                    enums.insert(n.to_string(), v.trim_end_matches('}').split(',').map(str::to_string).collect());
                } else if let Some((n, v)) = t.split_once('=') {
                    consts.insert(n.to_string(), v.parse().unwrap());
                } else {
                    plain.insert(t.to_string());
                }
            }
            match kind {
                "class" => {
                    a.classes.insert(head.0, NativeClass { parent: head.1, consts, enums });
                }
                "global" => a.globals = consts,
                "genum" => a.genums = enums,
                "singletons" => a.singletons = plain,
                "utility" => a.utility = plain,
                "builtin" => a.builtin = plain,
                _ => {}
            }
        }
        a
    }
    fn chain<'a>(&'a self, c: &str) -> impl Iterator<Item = &'a NativeClass> {
        let mut cur = self.classes.get(c);
        std::iter::from_fn(move || {
            let r = cur?;
            cur = self.classes.get(&r.parent);
            Some(r)
        })
    }
    pub fn constant(&self, class: &str, name: &str) -> Option<i64> {
        self.chain(class).find_map(|c| c.consts.get(name).copied())
    }
    pub fn class_enum(&self, class: &str, name: &str) -> Option<Vec<(String, i64)>> {
        self.chain(class).find_map(|c| c.enums.get(name).map(|v| v.iter().map(|n| (n.clone(), c.consts[n])).collect()))
    }
    pub fn global_enum(&self, name: &str) -> Option<Vec<(String, i64)>> {
        Some(self.genums.get(name)?.iter().map(|n| (n.clone(), self.globals[n])).collect())
    }
}

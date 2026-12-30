//! Whole-program view of every script: inheritance, member slots, and name lookup.
use crate::api::Api;
use crate::ast::*;
use pc_format::{gdc, project, Pack, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub enum Base {
    Script(usize),
    Native(String),
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub idx: usize,
    pub owner: usize,
    pub decl: usize,
}

pub struct Info {
    pub path: String,
    pub ast: Class,
    pub base: Base,
    pub outer: Option<usize>,
    pub inner: HashMap<String, usize>,
    pub slots: HashMap<String, Slot>,
    pub nslots: usize,
    pub statics: HashMap<String, usize>,
    pub children: Vec<usize>,
    pub depth: usize,
}

pub struct World {
    pub api: Api,
    pub classes: Vec<Info>,
    pub by_name: HashMap<String, usize>,
    pub by_path: HashMap<String, usize>,
    pub autoloads: Vec<(String, String)>,
    pub uids: HashMap<String, String>,
    pub nstatics: usize,
}

fn mentions(c: &Class, out: &mut HashSet<String>) {
    // The debug form of the tree is a cheap way to collect every identifier and literal it contains.
    let s = format!("{c:?}");
    for w in s.split(|c: char| !(c.is_alphanumeric() || "_:/.".contains(c))) {
        out.insert(w.to_string());
    }
}

impl World {
    pub fn load(p: &Pack) -> Result<Self, String> {
        let uids = project::uids(p);
        let mut all = BTreeMap::new();
        for n in p.names().filter(|n| n.ends_with(".gdc")) {
            let c = gdc::parse(p.get(n).unwrap())
                .map(|mut s| {
                    absolute(&mut s, n);
                    s
                })
                .and_then(|s| crate::parser::Parser::new(s).file())
                .map_err(|e| format!("{n}: {e}"))?;
            all.insert(format!("res://{}", n.trim_end_matches('c')), c);
        }
        let names: HashMap<String, String> =
            all.iter().filter_map(|(p, c)| Some((c.name.clone()?, p.clone()))).collect();
        let editor = |c: &Class| c.extends.first().is_some_and(|e| e.starts_with("Editor"));
        let autoloads: Vec<(String, String)> = project::settings(p)
            .into_iter()
            .filter_map(|(k, v)| {
                Some((
                    k.strip_prefix("autoload/")?.to_string(),
                    match v {
                        Value::String(s) => s.trim_start_matches('*').to_string(),
                        _ => return None,
                    },
                ))
            })
            .collect();
        let resolve = |s: &str| uids.get(s).cloned().unwrap_or_else(|| s.to_string());

        let mut keep = HashSet::new();
        let mut todo: Vec<String> = all.keys().filter(|p| !p.starts_with("res://addons/")).cloned().collect();
        todo.extend(autoloads.iter().map(|a| resolve(&a.1)));
        for n in p.names().filter(|n| n.ends_with(".scn") || n.ends_with(".res")) {
            if n.contains("addons") && !n.contains("dialogue") {
                continue;
            }
            if let Ok(r) = pc_format::rsrc::parse(p.get(n).unwrap()) {
                if n.contains("DemoScene") {
                    continue;
                }
                todo.extend(r.external.iter().filter(|e| e.path.ends_with(".gd")).map(|e| e.path.clone()));
            }
        }
        while let Some(p) = todo.pop() {
            let Some(c) = all.get(&p) else { continue };
            if editor(c) || p.contains("/editor_ui/") || !keep.insert(p) {
                continue;
            }
            let mut m = HashSet::new();
            mentions(c, &mut m);
            for w in m {
                if let Some(q) = names.get(&w) {
                    todo.push(q.clone());
                }
                let q = resolve(&w);
                if q.ends_with(".gd") {
                    todo.push(q);
                }
            }
        }

        let mut w = World {
            api: Api::load(),
            classes: vec![],
            by_name: HashMap::new(),
            by_path: HashMap::new(),
            autoloads,
            uids,
            nstatics: 0,
        };
        for (p, c) in all {
            if keep.contains(&p) {
                w.add(p, c, None);
            }
        }
        for i in 0..w.classes.len() {
            let c = &w.classes[i];
            let b = if let Some(p) = &c.ast.extends_path {
                let p = w.uids.get(p).cloned().unwrap_or(p.clone());
                Base::Script(*w.by_path.get(&p).ok_or_else(|| format!("{}: unknown base {p}", c.path))?)
            } else if let Some(n) = c.ast.extends.first() {
                match w.find_class(i, n) {
                    Some(mut b) => {
                        for n in &c.ast.extends[1..] {
                            b = w.classes[b].inner[n];
                        }
                        Base::Script(b)
                    }
                    None => Base::Native(n.clone()),
                }
            } else {
                Base::Native("RefCounted".into())
            };
            w.classes[i].base = b;
        }
        for i in 0..w.classes.len() {
            w.layout(i);
        }
        Ok(w)
    }
    fn add(&mut self, path: String, mut ast: Class, outer: Option<usize>) -> usize {
        let i = self.classes.len();
        let inner = std::mem::take(&mut ast.inner);
        if outer.is_none() {
            if let Some(n) = &ast.name {
                self.by_name.insert(n.clone(), i);
            }
        }
        self.by_path.insert(path.clone(), i);
        self.classes.push(Info {
            path: path.clone(),
            ast,
            base: Base::Native(String::new()),
            outer,
            inner: HashMap::new(),
            slots: HashMap::new(),
            nslots: usize::MAX,
            statics: HashMap::new(),
            children: vec![],
            depth: 0,
        });
        for c in inner {
            let n = c.name.clone().unwrap();
            let k = self.add(format!("{path}::{n}"), c, Some(i));
            self.classes[i].inner.insert(n, k);
        }
        i
    }
    fn layout(&mut self, i: usize) {
        if self.classes[i].nslots != usize::MAX {
            return;
        }
        let (mut slots, mut n, mut d) = (HashMap::new(), 0, 0);
        if let Base::Script(b) = self.classes[i].base {
            self.layout(b);
            (slots, n, d) = (self.classes[b].slots.clone(), self.classes[b].nslots, self.classes[b].depth + 1);
            self.classes[b].children.push(i);
        }
        let c = &mut self.classes[i];
        for (k, v) in c.ast.vars.iter().enumerate() {
            if v.is_const {
                continue;
            }
            if v.is_static {
                c.statics.insert(v.name.clone(), self.nstatics);
                self.nstatics += 1;
                continue;
            }
            slots.insert(v.name.clone(), Slot { idx: n, owner: i, decl: k });
            n += 1;
        }
        (c.slots, c.nslots, c.depth) = (slots, n, d);
    }
    pub fn chain(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let mut cur = Some(i);
        std::iter::from_fn(move || {
            let r = cur?;
            cur = match self.classes[r].base {
                Base::Script(b) => Some(b),
                _ => None,
            };
            Some(r)
        })
    }
    pub fn native_base(&self, i: usize) -> &str {
        match &self.classes[self.chain(i).last().unwrap()].base {
            Base::Native(n) => n,
            _ => unreachable!(),
        }
    }
    /// Resolves a class name as seen from inside class `i`.
    pub fn find_class(&self, i: usize, n: &str) -> Option<usize> {
        let mut o = Some(i);
        while let Some(c) = o {
            if self.classes[c].ast.name.as_deref() == Some(n) {
                return Some(c);
            }
            for k in self.chain(c) {
                if let Some(x) = self.classes[k].inner.get(n) {
                    return Some(*x);
                }
                if self.classes[k].nslots == usize::MAX {
                    break;
                }
            }
            o = self.classes[c].outer;
        }
        self.by_name.get(n).copied()
    }
    pub fn func(&self, i: usize, n: &str) -> Option<(usize, usize)> {
        self.chain(i).find_map(|c| self.classes[c].ast.funcs.iter().position(|f| f.name == n).map(|k| (c, k)))
    }
    pub fn overridden(&self, i: usize, n: &str) -> bool {
        self.classes[i]
            .children
            .iter()
            .any(|c| self.classes[*c].ast.funcs.iter().any(|f| f.name == n) || self.overridden(*c, n))
    }
}

/// Rewrites script-relative `preload` paths to full ones, so every later step sees one form.
fn absolute(s: &mut gdc::Script, file: &str) {
    for i in 2..s.tokens.len() {
        if s.tokens[i - 2].kind != gdc::Tk::Preload {
            continue;
        }
        let Some(Value::String(v)) = &mut s.tokens[i].value else { continue };
        if !v.starts_with('.') {
            continue;
        }
        let mut dir: Vec<&str> = file.split('/').collect();
        dir.pop();
        let mut full: Vec<String> = dir.iter().map(|d| d.to_string()).collect();
        for p in v.split('/') {
            match p {
                "." => {}
                ".." => {
                    full.pop();
                }
                p => full.push(p.into()),
            }
        }
        *v = format!("res://{}", full.join("/")).into();
    }
}

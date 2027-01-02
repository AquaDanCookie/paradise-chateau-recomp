//! Rust code generation. Every script class becomes one module of plain functions.
use crate::ast::*;
use crate::world::*;
use pc_format::Value;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

#[derive(Clone, Debug)]
enum Static {
    Class(usize),
    Native(String),
    Enum(Vec<(String, i64)>),
    Builtin(String),
}

#[derive(Default)]
pub struct Tables {
    names: Vec<String>,
    name_ix: HashMap<String, usize>,
    strs: Vec<String>,
    str_ix: HashMap<String, usize>,
}
impl Tables {
    fn name(&mut self, s: &str) -> String {
        let n = self.names.len();
        let i = *self.name_ix.entry(s.to_string()).or_insert_with(|| {
            self.names.push(s.to_string());
            n
        });
        format!("n({i})")
    }
    fn string(&mut self, s: &str) -> String {
        let n = self.strs.len();
        let i = *self.str_ix.entry(s.to_string()).or_insert_with(|| {
            self.strs.push(s.to_string());
            n
        });
        format!("st({i})")
    }
}

struct Local {
    name: String,
    depth: usize,
    keep: bool,
}

pub struct Gen<'a> {
    w: &'a World,
    pub t: &'a mut Tables,
    cls: usize,
    locals: Vec<Vec<Local>>,
    lambda: usize,
    captures: Vec<BTreeSet<String>>,
    ret: Option<TypeRef>,
    accessor: Option<String>,
    tmp: usize,
    loops: usize,
    enum_cache: HashMap<(usize, String), Option<i64>>,
    statics_out: String,
    locals_func: String,
}

const KEYWORDS: &[&str] = &[
    "match", "type", "move", "ref", "loop", "use", "mod", "fn", "box", "in", "where", "final", "abstract", "override",
    "macro", "impl", "trait", "struct", "enum", "pub", "crate", "super", "self", "let", "mut", "dyn", "async", "await",
    "yield", "try", "priv", "virtual", "become", "do", "typeof", "unsized", "static", "const", "extern", "as", "break",
    "continue", "if", "else", "for", "while", "return", "true", "false", "unsafe",
];
fn id(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_string() } else { format!("u{:x}", c as u32) })
        .collect();
    if KEYWORDS.contains(&s.as_str()) {
        format!("{s}_")
    } else {
        s
    }
}

fn has_await_e(e: &Expr) -> bool {
    use Expr::*;
    match e {
        Await(_) => true,
        Array(v) => v.iter().any(has_await_e),
        Dict(v) => v.iter().any(|(a, b)| has_await_e(a) || has_await_e(b)),
        Unary(_, a) | Is(a, ..) | As(a, _) | Attr(a, _) | Preload(a) => has_await_e(a),
        Binary(_, a, b) | And(a, b) | Or(a, b) | Index(a, b) => has_await_e(a) || has_await_e(b),
        Ternary(a, b, c) => has_await_e(a) || has_await_e(b) || has_await_e(c),
        Call(a, v) => has_await_e(a) || v.iter().any(has_await_e),
        SuperCall(_, v) => v.iter().any(has_await_e),
        Lit(_) | Ident(_) | SelfRef | NodePath(_) | Lambda(_) => false,
    }
}
fn has_await(b: &[Stmt]) -> bool {
    b.iter().any(|s| match s {
        Stmt::Expr(e) => has_await_e(e),
        Stmt::Var(v) => v.init.as_ref().is_some_and(has_await_e),
        Stmt::Assign(a, _, b) => has_await_e(a) || has_await_e(b),
        Stmt::If(c, a, b) => has_await_e(c) || has_await(a) || has_await(b),
        Stmt::While(c, a) => has_await_e(c) || has_await(a),
        Stmt::For(_, _, e, a) => has_await_e(e) || has_await(a),
        Stmt::Match(e, bs) => {
            has_await_e(e) || bs.iter().any(|b| has_await(&b.body) || b.guard.as_ref().is_some_and(has_await_e))
        }
        Stmt::Return(e) => e.as_ref().is_some_and(has_await_e),
        _ => false,
    })
}
fn has_call(e: &Expr) -> bool {
    match e {
        Expr::Call(..) | Expr::SuperCall(..) | Expr::Await(_) => true,
        Expr::Attr(a, _) => has_call(a),
        Expr::Index(a, b) => has_call(a) || has_call(b),
        _ => false,
    }
}

impl<'a> Gen<'a> {
    pub fn new(w: &'a World, t: &'a mut Tables, cls: usize) -> Self {
        Gen {
            w,
            t,
            cls,
            locals: vec![],
            lambda: 0,
            captures: vec![],
            ret: None,
            accessor: None,
            tmp: 0,
            loops: 0,
            enum_cache: HashMap::new(),
            statics_out: String::new(),
            locals_func: String::new(),
        }
    }
    fn fresh(&mut self) -> usize {
        self.tmp += 1;
        self.tmp
    }

    // Name lookup

    fn local(&mut self, n: &str) -> Option<String> {
        let l = self.locals.iter().rev().flat_map(|s| s.iter().rev()).find(|l| l.name == n)?;
        let d = l.depth;
        for k in d..self.lambda {
            self.captures[k].insert(n.to_string());
        }
        Some(format!("l_{}", id(n)))
    }
    fn is_local(&self, n: &str) -> bool {
        self.locals.iter().flatten().any(|l| l.name == n)
    }
    fn declare(&mut self, n: &str, keep: bool) {
        let depth = self.lambda;
        self.locals.last_mut().unwrap().push(Local { name: n.to_string(), depth, keep });
    }

    /// The class (own chain, then enclosing classes) that satisfies `f`.
    fn owner<T>(&self, cls: usize, f: impl Fn(&Info) -> Option<T>) -> Option<(usize, T)> {
        let mut o = Some(cls);
        while let Some(c) = o {
            for k in self.w.chain(c) {
                if let Some(v) = f(&self.w.classes[k]) {
                    return Some((k, v));
                }
            }
            o = self.w.classes[c].outer;
        }
        None
    }
    fn const_decl(&self, cls: usize, n: &str) -> Option<(usize, Expr)> {
        self.owner(cls, |i| i.ast.vars.iter().find(|v| v.is_const && v.name == n).and_then(|v| v.init.clone()))
    }
    fn script_enum(&mut self, cls: usize, n: &str) -> Option<Vec<(String, i64)>> {
        let (c, k) = self.owner(cls, |i| i.ast.enums.iter().position(|e| e.name.as_deref() == Some(n)))?;
        Some(self.enum_values(c, k))
    }
    fn enum_values(&mut self, c: usize, k: usize) -> Vec<(String, i64)> {
        let e = self.w.classes[c].ast.enums[k].clone();
        let (mut out, mut next): (Vec<(String, i64)>, i64) = (vec![], 0);
        for (n, v) in e.values {
            if let Some(v) = v {
                next = self
                    .fold(c, &v, &out)
                    .unwrap_or_else(|| panic!("{}: enum value {n} is not constant", self.w.classes[c].path));
            }
            out.push((n, next));
            next += 1;
        }
        out
    }
    fn enum_const(&mut self, cls: usize, n: &str) -> Option<i64> {
        let key = (cls, n.to_string());
        if let Some(v) = self.enum_cache.get(&key) {
            return *v;
        }
        self.enum_cache.insert(key.clone(), None);
        let r = self
            .owner(cls, |i| i.ast.enums.iter().position(|e| e.name.is_none() && e.values.iter().any(|v| v.0 == n)))
            .and_then(|(c, k)| self.enum_values(c, k).into_iter().find(|v| v.0 == n).map(|v| v.1));
        self.enum_cache.insert(key, r);
        r
    }
    fn fold(&mut self, cls: usize, e: &Expr, scope: &[(String, i64)]) -> Option<i64> {
        Some(match e {
            Expr::Lit(Value::Int(i)) => *i,
            Expr::Unary("-", a) => -self.fold(cls, a, scope)?,
            Expr::Unary("~", a) => !self.fold(cls, a, scope)?,
            Expr::Binary(op, a, b) => {
                let (a, b) = (self.fold(cls, a, scope)?, self.fold(cls, b, scope)?);
                match *op {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "|" => a | b,
                    "&" => a & b,
                    "<<" => a << b,
                    ">>" => a >> b,
                    "/" if b != 0 => a / b,
                    _ => return None,
                }
            }
            Expr::Ident(n) => {
                if let Some(v) = scope.iter().find(|v| v.0 == *n) {
                    return Some(v.1);
                }
                if let Some((c, e)) = self.const_decl(cls, n) {
                    return self.fold(c, &e, &[]);
                }
                if let Some(v) = self.enum_const(cls, n) {
                    return Some(v);
                }
                self.w.api.constant(self.w.native_base(cls), n).or_else(|| self.w.api.globals.get(n).copied())?
            }
            Expr::Attr(b, n) => match self.stat(cls, b)? {
                Static::Enum(v) => v.iter().find(|v| v.0 == *n)?.1,
                Static::Class(c) => return self.fold(c, &Expr::Ident(n.clone()), &[]),
                Static::Native(c) => self.w.api.constant(&c, n)?,
                Static::Builtin(_) => return None,
            },
            _ => return None,
        })
    }

    /// Resolves an expression that names a class, enum, or builtin type rather than a value.
    fn stat(&mut self, cls: usize, e: &Expr) -> Option<Static> {
        match e {
            Expr::Ident(n) => {
                if self.is_local(n) || self.w.classes[cls].slots.contains_key(n) {
                    return None;
                }
                if let Some((c, e)) = self.const_decl(cls, n) {
                    return match &e {
                        Expr::Preload(p) => match &**p {
                            Expr::Lit(v) => {
                                let p = v.as_str();
                                let p = resolve(&self.w.classes[c].path, self.w.uids.get(p).map_or(p, |s| s));
                                self.w.by_path.get(&p).map(|i| Static::Class(*i))
                            }
                            _ => None,
                        },
                        Expr::Attr(..) | Expr::Ident(_) => self.stat(c, &e),
                        _ => None,
                    };
                }
                if let Some(v) = self.script_enum(cls, n) {
                    return Some(Static::Enum(v));
                }
                if let Some(c) = self.w.find_class(cls, n) {
                    return Some(Static::Class(c));
                }
                if self.w.autoloads.iter().any(|a| a.0 == *n) {
                    return None;
                }
                if let Some(v) = self.w.api.class_enum(self.w.native_base(cls), n) {
                    return Some(Static::Enum(v));
                }
                if let Some(v) = self.w.api.global_enum(n) {
                    return Some(Static::Enum(v));
                }
                if self.w.api.builtin.contains(n) {
                    return Some(Static::Builtin(n.clone()));
                }
                if self.w.api.classes.contains_key(n) || self.w.api.singletons.contains(n) {
                    return Some(Static::Native(n.clone()));
                }
                None
            }
            Expr::Attr(b, n) => match self.stat(cls, b)? {
                Static::Class(c) => {
                    if let Some((_, k)) = self.owner(c, |i| i.inner.get(n).copied()) {
                        return Some(Static::Class(k));
                    }
                    if self.const_decl(c, n).is_some() {
                        return self.stat(c, &Expr::Ident(n.clone()));
                    }
                    self.script_enum(c, n).or_else(|| self.w.api.class_enum(self.w.native_base(c), n)).map(Static::Enum)
                }
                Static::Native(c) => self.w.api.class_enum(&c, n).map(Static::Enum),
                Static::Builtin(b) if b == "Vector2" || b == "Vector3" => (n == "Axis")
                    .then(|| Static::Enum(vec![("AXIS_X".into(), 0), ("AXIS_Y".into(), 1), ("AXIS_Z".into(), 2)])),
                _ => None,
            },
            _ => None,
        }
    }

    // Types

    fn builtin_vt(&self, n: &str) -> Option<String> {
        Some(match n {
            "bool" | "int" | "float" | "String" | "StringName" | "NodePath" | "Dictionary" | "Array" | "Callable"
            | "Signal" | "Color" | "Vector2" | "Vector2i" | "Rect2" | "Rect2i" | "Vector3" | "Vector3i" | "Vector4"
            | "Plane" | "Quaternion" | "AABB" | "Basis" | "Transform2D" | "Transform3D" | "RID" | "Projection"
            | "Vector4i" | "PackedByteArray" | "PackedInt32Array" | "PackedInt64Array" | "PackedFloat32Array"
            | "PackedFloat64Array" | "PackedStringArray" | "PackedVector2Array" | "PackedVector3Array"
            | "PackedColorArray" | "PackedVector4Array" => {
                let mut c = n.chars();
                let h = c.next().unwrap().to_ascii_uppercase();
                format!("VT::{h}{}", c.as_str())
            }
            _ => return None,
        })
    }
    fn type_expr(&self, t: &str) -> Expr {
        let mut p = t.split('.');
        let mut e = Expr::Ident(p.next().unwrap().into());
        for n in p {
            e = Expr::Attr(e.into(), n.into());
        }
        e
    }
    /// Rust expression for a runtime type test.
    fn ty(&mut self, t: &TypeRef) -> String {
        if let Some(v) = self.builtin_vt(&t.name) {
            return format!("T::B({v})");
        }
        let e = self.type_expr(&t.name);
        match self.stat(self.cls, &e) {
            Some(Static::Class(c)) => format!("T::S({c})"),
            Some(Static::Native(n)) => format!("T::N({})", self.t.name(&n)),
            Some(Static::Enum(_)) => "T::B(VT::Int)".into(),
            _ => "T::Any".into(),
        }
    }
    fn vt(&mut self, t: &TypeRef) -> Option<String> {
        if let Some(v) = self.builtin_vt(&t.name) {
            return Some(v);
        }
        let e = self.type_expr(&t.name);
        matches!(self.stat(self.cls, &e), Some(Static::Enum(_))).then(|| "VT::Int".into())
    }
    fn conv(&mut self, t: &TypeRef, code: String) -> String {
        let Some(vt) = self.vt(t) else { return code };
        let lit = |p: &str| code.starts_with(p);
        match vt.as_str() {
            "VT::Float" if lit("F(") => code,
            "VT::Int" if lit("I(") => code,
            "VT::Bool" if lit("B(") => code,
            "VT::String" if lit("st(") => code,
            "VT::Float" => format!("cf({code})"),
            "VT::Int" => format!("ci({code})"),
            "VT::Array" => match t.args.first().and_then(|a| self.vt(a)) {
                Some(e) => format!("carr({code}, {e})"),
                None => format!("conv({code}, VT::Array)"),
            },
            "VT::Callable" | "VT::Signal" | "VT::Dictionary" | "VT::RID" => code,
            _ => format!("conv({code}, {vt})"),
        }
    }
    fn default(&mut self, t: &Option<TypeRef>) -> String {
        match t.as_ref().and_then(|t| self.vt(t)) {
            Some(v) => format!("dv({v})"),
            None => "Nil".into(),
        }
    }

    // Expressions

    fn lit(&mut self, v: &Value) -> String {
        match v {
            Value::Nil => "Nil".into(),
            Value::Bool(b) => format!("B({b})"),
            Value::Int(i) => format!("I({i})"),
            Value::Float(f) if f.is_nan() => "F(f64::NAN)".into(),
            Value::Float(f) if f.is_infinite() => format!("F({}f64::INFINITY)", if *f < 0.0 { "-" } else { "" }),
            Value::Float(f) => format!("F({f:?})"),
            Value::String(s) => self.t.string(s),
            Value::StringName(s) => format!("SN({})", self.t.name(s)),
            Value::NodePath(s) => format!("np({})", self.t.string(s)),
            _ => panic!("unsupported literal {v:?}"),
        }
    }
    fn args(&mut self, a: &[Expr]) -> String {
        if a.is_empty() {
            return "&[]".into();
        }
        let v: Vec<_> = a.iter().map(|e| self.expr(e)).collect();
        format!("&[{}]", v.join(", "))
    }
    /// An expression usable where a `&Variant` is expected, avoiding clones of locals.
    fn rf(&mut self, e: &Expr) -> String {
        if let Expr::Ident(n) = e {
            if let Some(l) = self.local(n) {
                return format!("&{l}");
            }
        }
        format!("&{}", self.expr(e))
    }
    fn cond(&mut self, e: &Expr) -> String {
        match e {
            Expr::And(a, b) => format!("({} && {})", self.cond(a), self.cond(b)),
            Expr::Or(a, b) => format!("({} || {})", self.cond(a), self.cond(b)),
            Expr::Unary("not", a) => format!("!{}", self.cond(a)),
            Expr::Binary(op @ ("==" | "!=" | "<" | "<=" | ">" | ">=" | "in"), a, b) => {
                let f = match *op {
                    "==" => "eq",
                    "!=" => "ne",
                    "<" => "lt",
                    "<=" => "le",
                    ">" => "gt",
                    ">=" => "ge",
                    _ => "has",
                };
                format!("{f}({}, {})", self.rf(a), self.rf(b))
            }
            Expr::Is(a, t, neg) => {
                let t = self.ty(t);
                format!("{}is_t({}, {t})", if *neg { "!" } else { "" }, self.rf(a))
            }
            Expr::Lit(Value::Bool(b)) => b.to_string(),
            _ => format!("truthy({})", self.rf(e)),
        }
    }
    fn const_ref(&mut self, c: usize, n: &str, e: &Expr) -> String {
        if let Expr::Lit(v @ (Value::Int(_) | Value::Float(_) | Value::Bool(_))) = e {
            return self.lit(v);
        }
        format!("s{c}::k_{}()", id(n))
    }
    fn edict(&mut self, v: &[(String, i64)]) -> String {
        let s: Vec<_> = v.iter().map(|(n, i)| format!("({n:?}, {i})")).collect();
        format!("edict(&[{}])", s.join(", "))
    }
    fn stat_value(&mut self, s: Static) -> String {
        match s {
            Static::Class(c) => format!("script({c})"),
            Static::Native(n) => format!("native_ref({})", self.t.name(&n)),
            Static::Enum(v) => self.edict(&v),
            Static::Builtin(b) => format!("native_ref({})", self.t.name(&b)),
        }
    }

    fn ident(&mut self, n: &str) -> String {
        if let Some(l) = self.local(n) {
            return format!("{l}.clone()");
        }
        let c = self.cls;
        if let Some(s) = self.w.classes[c].slots.get(n).cloned() {
            let d = &self.w.classes[s.owner].ast.vars[s.decl];
            if d.getter.is_some() && self.accessor.as_deref() != Some(n) {
                return format!("s{}::get_{}(this)", s.owner, id(n));
            }
            return format!("this.g({})", s.idx);
        }
        if let Some((_, i)) = self.owner(c, |i| i.statics.get(n).copied()) {
            return format!("sg({i})");
        }
        if let Some((o, e)) = self.const_decl(c, n) {
            return self.const_ref(o, n, &e);
        }
        if let Some(v) = self.enum_const(c, n) {
            return format!("I({v})");
        }
        if self.owner(c, |i| i.ast.signals.iter().any(|s| s.0 == n).then_some(())).is_some() {
            return format!("sig(this, {})", self.t.name(n));
        }
        if let Some((o, f)) = self.w.func(c, n) {
            if self.w.classes[o].ast.funcs[f].is_static {
                return format!("smref({o}, {})", self.t.name(n));
            }
            return format!("mref(this, {})", self.t.name(n));
        }
        if let Some(v) = self.w.api.constant(self.w.native_base(c), n) {
            return format!("I({v})");
        }
        if self.w.autoloads.iter().any(|a| a.0 == n) {
            return format!("autoload({})", self.t.name(n));
        }
        if let Some(s) = self.stat(c, &Expr::Ident(n.into())) {
            return self.stat_value(s);
        }
        if let Some(v) = self.w.api.globals.get(n) {
            return format!("I({v})");
        }
        if self.w.api.utility.contains(n) {
            return format!("ufn({})", self.t.name(n));
        }
        format!("gp(this, {})", self.t.name(n))
    }

    pub fn expr(&mut self, e: &Expr) -> String {
        match e {
            Expr::Lit(v) => self.lit(v),
            Expr::SelfRef => "O(this)".into(),
            Expr::Ident(n) => self.ident(n),
            Expr::And(..) | Expr::Or(..) | Expr::Unary("not", _) | Expr::Is(..) => format!("B({})", self.cond(e)),
            Expr::Binary("==" | "!=" | "<" | "<=" | ">" | ">=" | "in", ..) => format!("B({})", self.cond(e)),
            Expr::Binary(op, a, b) => {
                let f = match *op {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    "/" => "div",
                    "%" => "rem",
                    "**" => "powv",
                    "&" => "band",
                    "|" => "bor",
                    "^" => "bxor",
                    "<<" => "shl",
                    ">>" => "shr",
                    _ => panic!("operator {op}"),
                };
                format!("{f}({}, {})", self.rf(a), self.rf(b))
            }
            Expr::Unary("-", a) => format!("neg({})", self.rf(a)),
            Expr::Unary(_, a) => format!("bnot({})", self.rf(a)),
            Expr::Ternary(c, a, b) => {
                format!("(if {} {{ {} }} else {{ {} }})", self.cond(c), self.expr(a), self.expr(b))
            }
            Expr::As(a, t) => {
                let t = self.ty(t);
                format!("as_t({}, {t})", self.expr(a))
            }
            Expr::Await(a) => format!("awaitv({}).await", self.expr(a)),
            Expr::Array(v) => {
                let v: Vec<_> = v.iter().map(|e| self.expr(e)).collect();
                format!("arr(vec![{}])", v.join(", "))
            }
            Expr::Dict(v) => {
                let v: Vec<_> = v.iter().map(|(k, e)| format!("({}, {})", self.expr(k), self.expr(e))).collect();
                format!("dict(vec![{}])", v.join(", "))
            }
            Expr::Index(a, i) => format!("ix({}, {})", self.rf(a), self.rf(i)),
            Expr::NodePath(p) => {
                let p = self.t.string(p);
                format!("node_at(this, &{p})")
            }
            Expr::Preload(p) => {
                if let Expr::Lit(v) = &**p {
                    let p = v.as_str().to_string();
                    let q = self.w.uids.get(&p).cloned().unwrap_or(p);
                    let q = resolve(&self.w.classes[self.cls].path, &q);
                    if let Some(c) = self.w.by_path.get(&q) {
                        return format!("script({c})");
                    }
                    return format!("load_res(&{})", self.t.string(&q));
                }
                format!("load_res({})", self.rf(p))
            }
            Expr::Attr(b, n) => self.attr(b, n),
            Expr::Call(f, a) => self.call(f, a),
            Expr::SuperCall(n, a) => {
                let n = n.clone().unwrap_or_else(|| self.locals_func.clone());
                let args = self.args(a);
                if let Base::Script(b) = self.w.classes[self.cls].base {
                    if let Some((c, k)) = self.w.func(b, &n) {
                        return format!("s{c}::{}(this, {args})", fname(self.w, c, k));
                    }
                }
                format!("native_super(this, {}, {args})", self.t.name(&n))
            }
            Expr::Lambda(f) => self.lambda(f),
            _ => panic!("unhandled expression {e:?}"),
        }
    }

    fn attr(&mut self, b: &Expr, n: &str) -> String {
        if let Some(s) = self.stat(self.cls, &Expr::Attr(b.clone().into(), n.into())) {
            return self.stat_value(s);
        }
        match self.stat(self.cls, b) {
            Some(Static::Enum(v)) => {
                if let Some(x) = v.iter().find(|x| x.0 == n) {
                    return format!("I({})", x.1);
                }
            }
            Some(Static::Class(c)) => {
                if let Some((o, e)) = self.const_decl(c, n) {
                    return self.const_ref(o, n, &e);
                }
                if let Some(v) = self.enum_const(c, n) {
                    return format!("I({v})");
                }
                if let Some((_, i)) = self.owner(c, |i| i.statics.get(n).copied()) {
                    return format!("sg({i})");
                }
                if let Some((o, _)) = self.w.func(c, n) {
                    return format!("smref({o}, {})", self.t.name(n));
                }
                if let Some(v) = self.w.api.constant(self.w.native_base(c), n) {
                    return format!("I({v})");
                }
            }
            Some(Static::Native(c)) => {
                if let Some(v) = self.w.api.constant(&c, n) {
                    return format!("I({v})");
                }
                if self.w.api.singletons.contains(&c) {
                    return format!("get(&singleton({}), {})", self.t.name(&c), self.t.name(n));
                }
            }
            Some(Static::Builtin(t)) => {
                let vt = self.builtin_vt(&t).unwrap();
                return format!("bconst({vt}, {n:?})");
            }
            None => {}
        }
        format!("get({}, {})", self.rf(b), self.t.name(n))
    }

    fn direct(&mut self, c: usize, k: usize, args: &str) -> String {
        let f = &self.w.classes[c].ast.funcs[k];
        if !f.is_static && self.w.overridden(c, &f.name) {
            return format!("callv(this, {}, {args})", self.t.name(&f.name));
        }
        format!("s{c}::{}(this, {args})", fname(self.w, c, k))
    }

    fn call(&mut self, f: &Expr, a: &[Expr]) -> String {
        if let Expr::Ident(n) = f {
            if !self.is_local(n) {
                if let Some((c, k)) = self.owner(self.cls, |i| i.ast.funcs.iter().position(|f| f.name == *n)) {
                    let a = self.args(a);
                    return self.direct(c, k, &a);
                }
                match n.as_str() {
                    "new" => {
                        let a = self.args(a);
                        return format!("new_script({}, {a})", self.cls);
                    }
                    "preload" | "load" => return format!("load_res({})", self.rf(&a[0])),
                    "is_instance_valid" => return format!("B(valid({}))", self.rf(&a[0])),
                    "get_node" if a.len() == 1 => return format!("node_at(this, {})", self.rf(&a[0])),
                    _ => {}
                }
                if self.w.api.utility.contains(n)
                    || matches!(
                        n.as_str(),
                        "range"
                            | "len"
                            | "char"
                            | "ord"
                            | "convert"
                            | "Color8"
                            | "is_instance_of"
                            | "type_exists"
                            | "print_debug"
                            | "print_stack"
                            | "get_stack"
                            | "inst_to_dict"
                            | "dict_to_inst"
                    )
                {
                    return format!("gf::{}({})", id(n), self.args(a));
                }
                if let Some(vt) = self.builtin_vt(n) {
                    return match (n.as_str(), a.len()) {
                        ("Vector2", 2) => format!("v2({}, {})", self.rf(&a[0]), self.rf(&a[1])),
                        ("Vector3", 3) => format!("v3({}, {}, {})", self.rf(&a[0]), self.rf(&a[1]), self.rf(&a[2])),
                        ("float", 1) => format!("cf({})", self.expr(&a[0])),
                        ("int", 1) => format!("ci({})", self.expr(&a[0])),
                        _ => format!("ctor({vt}, {})", self.args(a)),
                    };
                }
                return format!("callv(this, {}, {})", self.t.name(n), self.args(a));
            }
        }
        if let Expr::Attr(b, n) = f {
            let args = self.args(a);
            match self.stat(self.cls, b) {
                Some(Static::Class(c)) => {
                    if n == "new" {
                        return format!("new_script({c}, {args})");
                    }
                    if let Some((o, k)) = self.w.func(c, n) {
                        if self.w.classes[o].ast.funcs[k].is_static {
                            return format!("s{o}::{}(this, {args})", fname(self.w, o, k));
                        }
                    }
                    if self.w.api.classes.contains_key(self.w.native_base(c))
                        && !matches!(
                            n.as_str(),
                            "get_script_constant_map"
                                | "get_global_name"
                                | "get_path"
                                | "get_base_script"
                                | "can_instantiate"
                                | "instance_has"
                                | "get_instance_base_type"
                        )
                    {
                        if self.const_decl(c, n).is_none()
                            && self.owner(c, |i| i.statics.get(n.as_str()).copied()).is_none()
                        {
                            return format!(
                                "call_static({}, {}, {args})",
                                {
                                    let b = self.w.native_base(c).to_string();
                                    self.t.name(&b)
                                },
                                self.t.name(n)
                            );
                        }
                    }
                }
                Some(Static::Native(c)) => {
                    let cn = self.t.name(&c);
                    if n == "new" {
                        return format!("new_native({cn})");
                    }
                    if self.w.api.singletons.contains(&c) {
                        return format!("call(&singleton({cn}), {}, {args})", self.t.name(n));
                    }
                    return format!("call_static({cn}, {}, {args})", self.t.name(n));
                }
                Some(Static::Builtin(t)) => {
                    let vt = self.builtin_vt(&t).unwrap();
                    return format!("bstatic({vt}, {}, {args})", self.t.name(n));
                }
                _ => {}
            }
            if matches!(**b, Expr::SelfRef) {
                if let Some((c, k)) = self.w.func(self.cls, n) {
                    return self.direct(c, k, &args);
                }
                return format!("callv(this, {}, {args})", self.t.name(n));
            }
            return format!("call({}, {}, {args})", self.rf(b), self.t.name(n));
        }
        format!("callc({}, {})", self.rf(f), self.args(a))
    }

    fn params(&mut self, f: &Func, out: &mut String) {
        for (i, p) in f.params.iter().enumerate() {
            let get = match &p.init {
                Some(d) => {
                    let d = self.expr(d);
                    format!("(if let Some(v) = a.get({i}) {{ v.clone() }} else {{ {d} }})")
                }
                None => format!("arg(a, {i})"),
            };
            let get = match &p.ty {
                Some(t) => self.conv(t, get),
                None if p.inferred => {
                    let d = self.expr(p.init.as_ref().unwrap());
                    format!("like(&{d}, {get})")
                }
                None => get,
            };
            writeln!(out, "let mut l_{} = {get};", id(&p.name)).unwrap();
            self.declare(&p.name, p.inferred);
        }
        if let Some(r) = &f.rest {
            writeln!(out, "let mut l_{} = arr(a.get({}..).unwrap_or(&[]).to_vec());", id(r), f.params.len()).unwrap();
            self.declare(r, false);
        }
    }

    fn lambda(&mut self, f: &Func) -> String {
        self.captures.push(BTreeSet::new());
        self.lambda += 1;
        self.locals.push(vec![]);
        let ret = std::mem::replace(&mut self.ret, f.ret.clone());
        let mut b = String::new();
        self.params(f, &mut b);
        self.block(&f.body, &mut b);
        self.ret = ret;
        self.locals.pop();
        self.lambda -= 1;
        let caps = self.captures.pop().unwrap();
        let clones: String = caps.iter().map(|c| format!("let mut l_{0} = l_{0}.clone(); ", id(c))).collect();
        if has_await(&f.body) {
            format!("{{ let own = this.clone(); {clones}lambda(this, move |a: &[Variant]| {{ let own = own.clone(); {clones}let a = a.to_vec(); spawn(&own.clone(), async move {{ let this = &own; let a = &a[..];\n{b}Nil }}) }}) }}")
        } else {
            format!("{{ let own = this.clone(); {clones}lambda(this, move |a: &[Variant]| {{ let this = &own; {clones}\n{b}Nil }}) }}")
        }
    }

    // Statements

    fn assign(&mut self, target: &Expr, val: String, out: &mut String) {
        match target {
            Expr::Ident(n) => {
                if let Some(l) = self.local(n) {
                    let keep =
                        self.locals.iter().rev().flat_map(|s| s.iter().rev()).find(|l| l.name == *n).unwrap().keep;
                    if keep { writeln!(out, "{l} = like(&{l}, {val});") } else { writeln!(out, "{l} = {val};") }
                        .unwrap();
                    return;
                }
                if let Some(s) = self.w.classes[self.cls].slots.get(n).cloned() {
                    let d = self.w.classes[s.owner].ast.vars[s.decl].clone();
                    if d.setter.is_some() && self.accessor.as_deref() != Some(n) {
                        writeln!(out, "{{ let v = {val}; s{}::set_{}(this, v); }}", s.owner, id(n)).unwrap();
                    } else {
                        let v = match &d.ty {
                            Some(t) => self.conv_in(s.owner, t, val),
                            None if d.inferred => format!("like(&this.g({}), {val})", s.idx),
                            None => val,
                        };
                        writeln!(out, "{{ let v = {v}; this.s({}, v); }}", s.idx).unwrap();
                    }
                    return;
                }
                if let Some((o, i)) = self.owner(self.cls, |i| i.statics.get(n.as_str()).copied()) {
                    let d = self.w.classes[o].ast.vars.iter().find(|v| v.name == *n).unwrap().clone();
                    let v = match &d.ty {
                        Some(t) => self.conv_in(o, t, val),
                        None if d.inferred => format!("like(&sg({i}), {val})"),
                        None => val,
                    };
                    writeln!(out, "{{ let v = {v}; ss({i}, v); }}").unwrap();
                    return;
                }
                writeln!(out, "sp(this, {}, {val});", self.t.name(n)).unwrap();
            }
            Expr::Attr(b, n) => {
                if let Some(Static::Class(c)) = self.stat(self.cls, b) {
                    if let Some((_, i)) = self.owner(c, |i| i.statics.get(n.as_str()).copied()) {
                        writeln!(out, "{{ let v = {val}; ss({i}, like(&sg({i}), v)); }}").unwrap();
                        return;
                    }
                }
                let k = self.fresh();
                let base = match self.stat(self.cls, b) {
                    Some(Static::Native(c)) => format!("singleton({})", self.t.name(&c)),
                    _ => self.expr(b),
                };
                let nm = self.t.name(n);
                self.write_back(
                    b,
                    &format!("let v{k} = {val}; let mut b{k} = {base}; if set(&mut b{k}, {nm}, v{k})"),
                    k,
                    out,
                );
            }
            Expr::Index(b, i) => {
                let k = self.fresh();
                let (base, i) = (self.expr(b), self.expr(i));
                self.write_back(
                    b,
                    &format!(
                        "let v{k} = {val}; let mut b{k} = {base}; let i{k} = {i}; if set_ix(&mut b{k}, &i{k}, v{k})"
                    ),
                    k,
                    out,
                );
            }
            _ => panic!("cannot assign to {target:?}"),
        }
    }
    /// Value types are copies, so a changed copy must be stored back into whatever held it.
    fn write_back(&mut self, b: &Expr, set: &str, k: usize, out: &mut String) {
        write!(out, "{{ {set} {{ ").unwrap();
        if !has_call(b)
            && matches!(b, Expr::Ident(_) | Expr::Attr(..) | Expr::Index(..))
            && self.stat(self.cls, b).is_none()
        {
            let fixed = matches!(b, Expr::Ident(n) if !self.is_local(n) && !self.w.classes[self.cls].slots.contains_key(n) && (self.w.autoloads.iter().any(|a| a.0 == *n) || self.const_decl(self.cls, n).is_some()));
            if !fixed {
                self.assign(b, format!("b{k}"), out);
            }
        }
        writeln!(out, "}} }}").unwrap();
    }
    fn conv_in(&mut self, cls: usize, t: &TypeRef, v: String) -> String {
        let save = std::mem::replace(&mut self.cls, cls);
        let r = self.conv(t, v);
        self.cls = save;
        r
    }

    fn block(&mut self, b: &[Stmt], out: &mut String) {
        self.locals.push(vec![]);
        for s in b {
            self.stmt(s, out);
        }
        self.locals.pop();
    }

    fn stmt(&mut self, s: &Stmt, out: &mut String) {
        match s {
            Stmt::Pass => {}
            Stmt::Break => writeln!(out, "break 'l{};", self.loops).unwrap(),
            Stmt::Continue => writeln!(out, "continue 'l{};", self.loops).unwrap(),
            Stmt::Expr(e) => {
                let e = self.expr(e);
                writeln!(out, "{e};").unwrap();
            }
            Stmt::Var(v) => {
                let init = match &v.init {
                    Some(e) => self.expr(e),
                    None => self.default(&v.ty),
                };
                let init = match &v.ty {
                    Some(t) if v.init.is_some() => self.conv(t, init),
                    _ => init,
                };
                writeln!(out, "let mut l_{} = {init};", id(&v.name)).unwrap();
                let numeric = v.inferred || v.ty.as_ref().is_some_and(|t| self.vt(t).is_some());
                self.declare(&v.name, numeric);
            }
            Stmt::Assign(t, None, v) => {
                let v = self.expr(v);
                self.assign(t, v, out);
            }
            Stmt::Assign(t, Some(op), v) => {
                if let (Expr::Attr(b, _) | Expr::Index(b, _), true) = (t, has_call(t)) {
                    if has_call(b) {
                        let k = self.fresh();
                        let base = self.expr(b);
                        let tmp = format!("tmp{k}");
                        writeln!(out, "{{ let mut l_{tmp} = {base};").unwrap();
                        self.locals.push(vec![]);
                        self.declare(&tmp, false);
                        let nb = Box::new(Expr::Ident(tmp));
                        let t = match t {
                            Expr::Attr(_, n) => Expr::Attr(nb, n.clone()),
                            Expr::Index(_, i) => Expr::Index(nb, i.clone()),
                            _ => unreachable!(),
                        };
                        self.stmt(&Stmt::Assign(t, Some(op), v.clone()), out);
                        self.locals.pop();
                        writeln!(out, "}}").unwrap();
                        return;
                    }
                }
                let e = self.expr(&Expr::Binary(op, t.clone().into(), v.clone().into()));
                self.assign(t, e, out);
            }
            Stmt::If(c, a, b) => {
                writeln!(out, "if {} {{", self.cond(c)).unwrap();
                self.block(a, out);
                if !b.is_empty() {
                    writeln!(out, "}} else {{").unwrap();
                    self.block(b, out);
                }
                writeln!(out, "}}").unwrap();
            }
            Stmt::While(c, b) => {
                let c = self.cond(c);
                let save = self.enter_loop();
                writeln!(out, "'l{}: while {c} {{", self.loops).unwrap();
                self.block(b, out);
                writeln!(out, "}}").unwrap();
                self.loops = save;
            }
            Stmt::For(n, t, e, b) => {
                let it = match e {
                    Expr::Call(f, a) if matches!(&**f, Expr::Ident(n) if n == "range") => {
                        format!("irange({})", self.args(a))
                    }
                    _ => format!("iter({})", self.rf(e)),
                };
                let save = self.enter_loop();
                writeln!(out, "'l{}: for it in {it} {{", self.loops).unwrap();
                self.locals.push(vec![]);
                let v = match t {
                    Some(t) => self.conv(t, "it".into()),
                    None => "it".into(),
                };
                writeln!(out, "let mut l_{} = {v};", id(n)).unwrap();
                self.declare(n, false);
                self.block(b, out);
                self.locals.pop();
                writeln!(out, "}}").unwrap();
                self.loops = save;
            }
            Stmt::Match(e, bs) => {
                let k = self.fresh();
                let v = self.expr(e);
                writeln!(out, "'m{k}: {{ let m{k} = {v};").unwrap();
                for b in bs {
                    self.locals.push(vec![]);
                    let mut binds = vec![];
                    let c: Vec<_> = b.patterns.iter().map(|p| self.pattern(p, &format!("m{k}"), &mut binds)).collect();
                    writeln!(out, "if {} {{", c.join(" || ")).unwrap();
                    for (n, code) in binds {
                        writeln!(out, "let mut l_{} = {code};", id(&n)).unwrap();
                        self.declare(&n, false);
                    }
                    if let Some(g) = &b.guard {
                        writeln!(out, "if {} {{", self.cond(g)).unwrap();
                    }
                    self.block(&b.body, out);
                    writeln!(out, "break 'm{k};").unwrap();
                    if b.guard.is_some() {
                        writeln!(out, "}}").unwrap();
                    }
                    writeln!(out, "}}").unwrap();
                    self.locals.pop();
                }
                writeln!(out, "}}").unwrap();
            }
            Stmt::Return(None) => writeln!(out, "return Nil;").unwrap(),
            Stmt::Return(Some(e)) => {
                let v = self.expr(e);
                let v = match self.ret.clone() {
                    Some(t) if t.name != "void" => self.conv(&t, v),
                    _ => v,
                };
                writeln!(out, "return {v};").unwrap();
            }
        }
    }
    fn enter_loop(&mut self) -> usize {
        let s = self.loops;
        self.loops = 1000 + self.fresh();
        s
    }

    fn pattern(&mut self, p: &Pattern, v: &str, binds: &mut Vec<(String, String)>) -> String {
        match p {
            Pattern::Wild | Pattern::Rest => "true".into(),
            Pattern::Bind(n) => {
                binds.push((n.clone(), format!("{v}.clone()")));
                "true".into()
            }
            Pattern::Expr(e) => format!("pat(&{v}, {})", self.rf(e)),
            Pattern::Array(ps) => {
                let open = matches!(ps.last(), Some(Pattern::Rest));
                let n = ps.len() - open as usize;
                let mut c = vec![format!("pat_arr(&{v}, {n}, {open})")];
                for (i, p) in ps[..n].iter().enumerate() {
                    c.push(self.pattern(p, &format!("ix(&{v}, &I({i}))"), binds));
                }
                format!("({})", c.join(" && "))
            }
            Pattern::Dict(ps, open) => {
                let mut c = vec![format!("pat_dict(&{v}, {}, {open})", ps.len())];
                for (k, p) in ps {
                    let k = self.expr(k);
                    c.push(format!("has(&{k}, &{v})"));
                    if let Some(p) = p {
                        c.push(self.pattern(p, &format!("ix(&{v}, &{k})"), binds));
                    }
                }
                format!("({})", c.join(" && "))
            }
        }
    }

    // Declarations

    fn func(&mut self, name: &str, f: &Func, out: &mut String) {
        self.locals = vec![vec![]];
        self.ret = f.ret.clone();
        self.locals_func = f.name.clone();
        let mut b = String::new();
        self.params(f, &mut b);
        if f.name == "_init" && !calls_super(&f.body) {
            if let Base::Script(p) = self.w.classes[self.cls].base {
                if let Some((c, k)) = self.w.func(p, "_init") {
                    writeln!(b, "s{c}::{}(this, &[]);", fname(self.w, c, k)).unwrap();
                }
            }
        }
        self.block(&f.body, &mut b);
        let tag = format!("{}:{}", self.w.classes[self.cls].path.trim_start_matches("res://"), f.name);
        if has_await(&f.body) {
            writeln!(out, "pub fn {name}(this: &Obj, a: &[Variant]) -> Variant {{ let own = this.clone(); let a = a.to_vec(); spawn(this, async move {{ let this = &own; let a = &a[..];\n{b}Nil }}) }}").unwrap();
        } else {
            writeln!(out, "pub fn {name}(this: &Obj, a: &[Variant]) -> Variant {{ let _t = trace({tag:?});\n{b}Nil }}")
                .unwrap();
        }
    }

    pub fn class(&mut self) -> (String, String) {
        let i = self.cls;
        let info = &self.w.classes[i];
        let mut o = String::new();
        let mut init = String::new();
        let mut ready = String::new();
        let mut vars = String::new();
        let mut consts = String::new();
        self.locals = vec![vec![]];
        for v in info.ast.vars.iter() {
            if v.is_const {
                let e = v.init.clone().unwrap();
                let c = self.expr(&e);
                let c = match &v.ty {
                    Some(t) => self.conv(t, c),
                    None => c,
                };
                writeln!(o, "konst!(k_{}, {c});", id(&v.name)).unwrap();
                write!(consts, "({:?}, k_{} as fn() -> Variant), ", v.name, id(&v.name)).unwrap();
                continue;
            }
            let c = match &v.init {
                Some(e) => self.expr(e),
                None => self.default(&v.ty),
            };
            let c = match &v.ty {
                Some(t) if v.init.is_some() => self.conv(t, c),
                _ => c,
            };
            if v.is_static {
                self.statics_out.push_str(&format!(
                    "{{ let this = &null_obj(); let v = {c}; ss({}, v); }}\n",
                    info.statics[&v.name]
                ));
                continue;
            }
            let ix = info.slots[&v.name].idx;
            if v.onready {
                let d = self.default(&v.ty);
                writeln!(init, "this.s({ix}, {d});").unwrap();
                writeln!(ready, "{{ let v = {c}; this.s({ix}, v); }}").unwrap();
            } else {
                writeln!(init, "{{ let v = {c}; this.s({ix}, v); }}").unwrap();
            }
            let cv = match &v.ty {
                Some(t) => {
                    let t = t.clone();
                    let c = self.conv(&t, "v".into());
                    if c == "v" {
                        "None".into()
                    } else {
                        format!("Some(|v| {c})")
                    }
                }
                None if v.inferred => "Some(|v| v)".to_string(),
                None => "None".into(),
            };
            let vt = v.ty.as_ref().and_then(|t| self.vt(t)).unwrap_or("VT::Nil".into());
            let acc = |a: &Option<Accessor>, k: &str| {
                if a.is_some() {
                    format!("Some({k}_{})", id(&v.name))
                } else {
                    "None".into()
                }
            };
            writeln!(
                vars,
                "VarDef {{ name: {:?}, slot: {ix}, vt: {vt}, like: {}, export: {}, conv: {cv}, get: {}, set: {} }},",
                v.name,
                v.inferred,
                v.export,
                acc(&v.getter, "get"),
                acc(&v.setter, "set")
            )
            .unwrap();
        }
        o.push_str(&format!("pub fn init(this: &Obj) {{\n{init}}}\npub fn onready(this: &Obj) {{\n{ready}}}\n"));
        for v in info.ast.vars.iter().filter(|v| !v.is_const && !v.is_static) {
            self.accessor = Some(v.name.clone());
            if let Some(g) = &v.getter {
                match g {
                    Accessor::Named(n) => {
                        let c = self.call(&Expr::Ident(n.clone()), &[]);
                        writeln!(o, "pub fn get_{}(this: &Obj) -> Variant {{ {c} }}", id(&v.name)).unwrap();
                    }
                    Accessor::Body(_, b) => {
                        self.locals = vec![vec![]];
                        self.ret = v.ty.clone();
                        let mut s = String::new();
                        self.block(b, &mut s);
                        writeln!(o, "pub fn get_{}(this: &Obj) -> Variant {{\n{s}Nil }}", id(&v.name)).unwrap();
                    }
                }
            }
            if let Some(g) = &v.setter {
                let conv = match &v.ty {
                    Some(t) => self.conv(t, "v".into()),
                    None => "v".into(),
                };
                match g {
                    Accessor::Named(n) => {
                        self.locals = vec![vec![]];
                        self.declare("value", false);
                        let c = self.call(&Expr::Ident(n.clone()), &[Expr::Ident("value".into())]);
                        writeln!(
                            o,
                            "pub fn set_{}(this: &Obj, v: Variant) {{ let l_value = {conv}; {c}; }}",
                            id(&v.name)
                        )
                        .unwrap();
                    }
                    Accessor::Body(p, b) => {
                        self.locals = vec![vec![]];
                        self.declare(p, false);
                        self.ret = None;
                        let mut s = String::new();
                        self.block(b, &mut s);
                        writeln!(o, "pub fn set_{}(this: &Obj, v: Variant) {{ let mut l_{} = {conv}; (|| -> Variant {{\n{s}Nil }})(); }}", id(&v.name), id(p)).unwrap();
                    }
                }
            }
            self.accessor = None;
        }
        let mut funcs = String::new();
        for (k, f) in info.ast.funcs.iter().enumerate() {
            let n = fname(self.w, i, k);
            // `x = v` inside a named accessor writes the backing slot directly.
            self.accessor = info
                .ast
                .vars
                .iter()
                .find(|v| {
                    matches!(&v.setter, Some(Accessor::Named(s)) if *s == f.name)
                        || matches!(&v.getter, Some(Accessor::Named(s)) if *s == f.name)
                })
                .map(|v| v.name.clone());
            self.func(&n, f, &mut o);
            self.accessor = None;
            let ps: Vec<_> = f
                .params
                .iter()
                .map(|p| {
                    format!("({:?}, {})", p.name, p.ty.as_ref().and_then(|t| self.vt(t)).unwrap_or("VT::Nil".into()))
                })
                .collect();
            writeln!(
                funcs,
                "FuncDef {{ name: {:?}, f: {n}, is_static: {}, params: &[{}], defaults: {} }},",
                f.name,
                f.is_static,
                ps.join(", "),
                f.params.iter().filter(|p| p.init.is_some()).count()
            )
            .unwrap();
        }
        for (k, e) in info.ast.enums.iter().enumerate() {
            let v = self.enum_values(i, k);
            if let Some(n) = &e.name {
                let d = self.edict(&v);
                writeln!(o, "konst!(k_{}, {d});", id(n)).unwrap();
                write!(consts, "({n:?}, k_{} as fn() -> Variant), ", id(n)).unwrap();
            }
        }
        let sigs: Vec<_> = info.ast.signals.iter().map(|s| format!("{:?}", s.0)).collect();
        let (base, native) = match &info.base {
            Base::Script(b) => (format!("Some({b})"), self.w.native_base(i).to_string()),
            Base::Native(n) => ("None".into(), n.clone()),
        };
        writeln!(o, "pub fn def() -> ScriptDef {{ ScriptDef {{ path: {:?}, name: {:?}, base: {base}, native: {native:?}, nslots: {}, vars: &[\n{vars}], funcs: &[\n{funcs}], signals: &[{}], consts: &[{consts}], init, onready }} }}",
            info.path, info.ast.name.clone().unwrap_or_default(), info.nslots, sigs.join(", ")).unwrap();
        (format!("//! {}\nuse super::*;\n\n{o}", info.path), std::mem::take(&mut self.statics_out))
    }
}

/// Makes a script-relative resource path absolute.
fn resolve(from: &str, p: &str) -> String {
    if p.contains("://") {
        return p.to_string();
    }
    let mut d: Vec<&str> = from.split("::").next().unwrap().trim_start_matches("res://").split('/').collect();
    d.pop();
    for s in p.split('/') {
        match s {
            "." | "" => {}
            ".." => {
                d.pop();
            }
            s => d.push(s),
        }
    }
    format!("res://{}", d.join("/"))
}
fn calls_super(b: &[Stmt]) -> bool {
    format!("{b:?}").contains("SuperCall")
}
fn fname(w: &World, c: usize, k: usize) -> String {
    format!("f_{}", id(&w.classes[c].ast.funcs[k].name))
}

/// Generates every module. Returns (file name, contents) pairs.
pub fn generate(w: &World) -> Vec<(String, String)> {
    let mut t = Tables::default();
    let mut out = vec![];
    let mut statics = String::new();
    for i in 0..w.classes.len() {
        let (code, st) = Gen::new(w, &mut t, i).class();
        out.push((format!("s{i}.rs"), code));
        statics += &st;
    }
    let n = w.classes.len();
    let mods: String = (0..n).map(|i| format!("mod s{i};\n")).collect();
    let defs: String = (0..n).map(|i| format!("s{i}::def(), ")).collect();
    let autoloads: String = w.autoloads.iter().map(|(n, p)| format!("({n:?}, {p:?}), ")).collect();
    let names: String = t.names.iter().map(|s| format!("{s:?},\n")).collect();
    let strs: String = t.strs.iter().map(|s| format!("{s:?},\n")).collect();
    out.push(("mod.rs".into(), format!(
        "#![allow(warnings)]\nuse pc_runtime::gen::*;\n\n{mods}\npub fn program() -> Program {{ Program {{ scripts: vec![{defs}], names: NAMES, strings: STRINGS, shaders: SHADERS, autoloads: &[{autoloads}], statics: {}, init_statics }} }}\n\nfn init_statics() {{\n{statics}}}\n\nstatic NAMES: &[&str] = &[\n{names}];\nstatic STRINGS: &[&str] = &[\n{strs}];\n", w.nstatics)));
    out
}

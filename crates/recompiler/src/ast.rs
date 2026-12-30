use pc_format::Value;

#[derive(Clone, Debug)]
pub struct TypeRef {
    pub name: String,
    pub args: Vec<TypeRef>,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Lit(Value),
    Ident(String),
    SelfRef,
    Array(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Is(Box<Expr>, TypeRef, bool),
    As(Box<Expr>, TypeRef),
    Await(Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    SuperCall(Option<String>, Vec<Expr>),
    Attr(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    NodePath(String),
    Preload(Box<Expr>),
    Lambda(Box<Func>),
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Expr(Expr),
    Bind(String),
    Wild,
    Rest,
    Array(Vec<Pattern>),
    Dict(Vec<(Expr, Option<Pattern>)>, bool),
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub patterns: Vec<Pattern>,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Expr(Expr),
    Var(VarDecl),
    Assign(Expr, Option<&'static str>, Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    For(String, Option<TypeRef>, Expr, Vec<Stmt>),
    Match(Expr, Vec<Branch>),
    Return(Option<Expr>),
    Break,
    Continue,
    Pass,
}

#[derive(Clone, Debug, Default)]
pub struct VarDecl {
    pub name: String,
    pub ty: Option<TypeRef>,
    pub inferred: bool,
    pub init: Option<Expr>,
    pub is_const: bool,
    pub is_static: bool,
    pub onready: bool,
    pub export: bool,
    pub getter: Option<Accessor>,
    pub setter: Option<Accessor>,
}
#[derive(Clone, Debug)]
pub enum Accessor {
    Named(String),
    Body(String, Vec<Stmt>),
}

#[derive(Clone, Debug, Default)]
pub struct Func {
    pub name: String,
    pub params: Vec<VarDecl>,
    pub ret: Option<TypeRef>,
    pub body: Vec<Stmt>,
    pub is_static: bool,
    pub rest: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct EnumDecl {
    pub name: Option<String>,
    pub values: Vec<(String, Option<Expr>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Class {
    pub name: Option<String>,
    pub extends: Vec<String>,
    pub extends_path: Option<String>,
    pub vars: Vec<VarDecl>,
    pub funcs: Vec<Func>,
    pub signals: Vec<(String, Vec<String>)>,
    pub enums: Vec<EnumDecl>,
    pub inner: Vec<Class>,
}

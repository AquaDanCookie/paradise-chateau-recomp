//! Recursive-descent parser over the compiled token stream.
use crate::ast::*;
use pc_format::gdc::{Script, Tk, Token};
use pc_format::Value;
use std::collections::HashMap;

type R<T> = Result<T, String>;

pub struct Parser {
    toks: Vec<Token>,
    lines: HashMap<u32, (u32, u32)>,
    pos: usize,
    indents: Vec<u32>,
    stash: Vec<Vec<u32>>,
    multiline: Vec<bool>,
    pending: i32,
    after_newline: bool,
    cur: Token,
    line: u32,
}

fn synth(kind: Tk, line: u32) -> Token {
    Token { kind, text: String::new(), value: None, line }
}

fn keyword(t: &Token) -> Option<&str> {
    use Tk::*;
    Some(match t.kind {
        Identifier => &t.text,
        And => "and",
        Or => "or",
        Not => "not",
        If => "if",
        Elif => "elif",
        Else => "else",
        For => "for",
        While => "while",
        Break => "break",
        Continue => "continue",
        Pass => "pass",
        Return => "return",
        Match => "match",
        When => "when",
        As => "as",
        Assert => "assert",
        Await => "await",
        Breakpoint => "breakpoint",
        Class => "class",
        ClassName => "class_name",
        Const => "const",
        Enum => "enum",
        Extends => "extends",
        Func => "func",
        In => "in",
        Is => "is",
        Namespace => "namespace",
        Preload => "preload",
        SelfKw => "self",
        Signal => "signal",
        Static => "static",
        Super => "super",
        Trait => "trait",
        Var => "var",
        Void => "void",
        Yield => "yield",
        Underscore => "_",
        Pi => "PI",
        Tau => "TAU",
        Inf => "INF",
        Nan => "NAN",
        _ => return None,
    })
}

impl Parser {
    pub fn new(s: Script) -> Self {
        let lines = s.lines.iter().map(|(t, l, c)| (*t, (*l, *c))).collect();
        let mut p = Parser {
            toks: s.tokens,
            lines,
            pos: 0,
            indents: vec![],
            stash: vec![],
            multiline: vec![false],
            pending: 0,
            after_newline: true,
            cur: synth(Tk::Empty, 0),
            line: 1,
        };
        p.advance();
        p
    }
    fn scan(&mut self) -> Token {
        if self.pos >= self.toks.len() && !self.after_newline {
            self.after_newline = true;
            return synth(Tk::Newline, self.line);
        }
        if self.pending > 0 {
            self.pending -= 1;
            return synth(Tk::Indent, self.line);
        }
        if self.pending < 0 {
            self.pending += 1;
            return synth(Tk::Dedent, self.line);
        }
        if self.pos >= self.toks.len() {
            if !self.indents.is_empty() {
                self.pending -= self.indents.len() as i32;
                self.indents.clear();
                return self.scan();
            }
            return synth(Tk::Eof, self.line);
        }
        if !self.after_newline {
            if let Some(&(l, c)) = self.lines.get(&(self.pos as u32)) {
                self.line = l;
                if !*self.multiline.last().unwrap() {
                    let col = c - 1;
                    let mut prev = self.indents.last().copied().unwrap_or(0);
                    if col > prev {
                        self.pending += 1;
                        self.indents.push(col);
                    } else {
                        while col < prev {
                            self.pending -= 1;
                            self.indents.pop();
                            let Some(p) = self.indents.last() else { break };
                            prev = *p;
                        }
                    }
                    self.after_newline = true;
                    return synth(Tk::Newline, l);
                }
            }
        }
        self.after_newline = false;
        self.pos += 1;
        self.toks[self.pos - 1].clone()
    }
    fn advance(&mut self) -> Token {
        let n = self.scan();
        std::mem::replace(&mut self.cur, n)
    }
    fn push_ml(&mut self, s: bool) {
        self.multiline.push(s);
        if s {
            while matches!(self.cur.kind, Tk::Newline | Tk::Indent | Tk::Dedent) {
                self.advance();
            }
        }
    }
    fn pop_ml(&mut self) {
        self.multiline.pop();
    }
    fn is(&self, k: Tk) -> bool {
        self.cur.kind == k
    }
    fn eat(&mut self, k: Tk) -> bool {
        if self.is(k) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn err<T>(&self, m: &str) -> R<T> {
        Err(format!("line {}: {m}, found {:?} '{}'", self.cur.line, self.cur.kind, self.cur.text))
    }
    fn expect(&mut self, k: Tk) -> R<Token> {
        if self.is(k) {
            Ok(self.advance())
        } else {
            self.err(&format!("expected {k:?}"))
        }
    }
    fn ident(&mut self) -> R<String> {
        match keyword(&self.cur) {
            Some(s) => {
                let s = s.to_string();
                self.advance();
                Ok(s)
            }
            None => self.err("expected a name"),
        }
    }
    /// Closes a bracketed group. Multiline mode ends before the closer is consumed so the next newline counts.
    fn close(&mut self, k: Tk) -> R<()> {
        self.pop_ml();
        self.expect(k).map(|_| ())
    }

    pub fn file(mut self) -> R<Class> {
        let mut c = Class::default();
        self.class_body(&mut c, true)?;
        Ok(c)
    }

    fn end_stmt(&mut self) -> R<()> {
        while self.is(Tk::Newline) || self.is(Tk::Semicolon) {
            self.advance();
        }
        Ok(())
    }

    fn extends(&mut self, c: &mut Class) -> R<()> {
        if self.is(Tk::Literal) {
            c.extends_path = Some(self.advance().value.unwrap().as_str().to_string());
            if !self.eat(Tk::Period) {
                return Ok(());
            }
        }
        c.extends.push(self.ident()?);
        while self.eat(Tk::Period) {
            let i = self.ident()?;
            c.extends.push(i);
        }
        Ok(())
    }

    fn class_body(&mut self, c: &mut Class, top: bool) -> R<()> {
        let (mut onready, mut export, mut stat) = (false, false, false);
        loop {
            match self.cur.kind {
                Tk::Eof => return if top { Ok(()) } else { self.err("unexpected end") },
                Tk::Dedent if !top => return Ok(()),
                Tk::Newline | Tk::Semicolon | Tk::Pass | Tk::Dedent | Tk::Indent => {
                    self.advance();
                    continue;
                }
                Tk::Annotation => {
                    let n = self.advance().text;
                    onready |= n.contains("onready");
                    export |= n.contains("export") && !n.contains("group") && !n.contains("category");
                    if self.is(Tk::ParenOpen) {
                        self.args()?;
                    }
                    continue;
                }
                Tk::Static => {
                    self.advance();
                    stat = true;
                    continue;
                }
                Tk::ClassName => {
                    self.advance();
                    c.name = Some(self.ident()?);
                    if self.eat(Tk::Extends) {
                        self.extends(c)?;
                    }
                }
                Tk::Extends => {
                    self.advance();
                    self.extends(c)?;
                }
                Tk::Signal => {
                    self.advance();
                    let n = self.ident()?;
                    let ps = if self.is(Tk::ParenOpen) { self.params(Tk::ParenClose)?.0 } else { vec![] };
                    c.signals.push((n, ps.into_iter().map(|p| p.name).collect()));
                }
                Tk::Enum => {
                    let e = self.enum_decl()?;
                    c.enums.push(e);
                }
                Tk::Const | Tk::Var => {
                    let mut v = self.var()?;
                    v.is_static = stat;
                    v.onready = onready;
                    v.export = export;
                    c.vars.push(v);
                }
                Tk::Func => {
                    let mut f = self.func()?;
                    f.is_static = stat;
                    c.funcs.push(f);
                }
                Tk::Class => {
                    self.advance();
                    let mut k = Class { name: Some(self.ident()?), ..Default::default() };
                    if self.eat(Tk::Extends) {
                        self.extends(&mut k)?;
                    }
                    self.expect(Tk::Colon)?;
                    self.expect(Tk::Newline)?;
                    self.expect(Tk::Indent)?;
                    self.class_body(&mut k, false)?;
                    self.expect(Tk::Dedent)?;
                    c.inner.push(k);
                }
                _ => return self.err("unexpected token in class body"),
            }
            (onready, export, stat) = (false, false, false);
        }
    }

    fn enum_decl(&mut self) -> R<EnumDecl> {
        self.advance();
        let mut e = EnumDecl::default();
        if !self.is(Tk::BraceOpen) {
            e.name = Some(self.ident()?);
        }
        self.push_ml(true);
        self.expect(Tk::BraceOpen)?;
        while !self.is(Tk::BraceClose) {
            let n = self.ident()?;
            let v = if self.eat(Tk::Equal) { Some(self.expr()?) } else { None };
            e.values.push((n, v));
            if !self.eat(Tk::Comma) {
                break;
            }
        }
        self.close(Tk::BraceClose)?;
        Ok(e)
    }

    fn ty(&mut self) -> R<TypeRef> {
        let mut name = self.ident()?;
        while self.eat(Tk::Period) {
            name.push('.');
            name += &self.ident()?;
        }
        let mut args = vec![];
        if self.is(Tk::BracketOpen) {
            self.push_ml(true);
            self.advance();
            loop {
                args.push(self.ty()?);
                if !self.eat(Tk::Comma) {
                    break;
                }
            }
            self.close(Tk::BracketClose)?;
        }
        Ok(TypeRef { name, args })
    }

    fn typed(&mut self, v: &mut VarDecl) -> R<()> {
        if self.eat(Tk::Colon) {
            if self.is(Tk::Equal) {
                v.inferred = true;
            } else {
                v.ty = Some(self.ty()?);
            }
        }
        Ok(())
    }

    fn var(&mut self) -> R<VarDecl> {
        let is_const = self.advance().kind == Tk::Const;
        let mut v = VarDecl { name: self.ident()?, is_const, ..Default::default() };
        let mut block = false;
        if self.eat(Tk::Colon) {
            if self.is(Tk::Equal) {
                v.inferred = true;
            } else if self.is(Tk::Newline)
                || (self.is(Tk::Identifier) && matches!(self.cur.text.as_str(), "get" | "set"))
            {
                block = true;
            } else {
                v.ty = Some(self.ty()?);
            }
        }
        if !block {
            if self.eat(Tk::Equal) {
                v.init = Some(self.expr()?);
            }
            block = self.eat(Tk::Colon);
        }
        if block {
            self.accessors(&mut v)?;
        }
        Ok(v)
    }

    fn accessors(&mut self, v: &mut VarDecl) -> R<()> {
        let indented = self.eat(Tk::Newline);
        if indented {
            self.expect(Tk::Indent)?;
        }
        loop {
            while self.is(Tk::Newline) && indented {
                self.advance();
            }
            if !self.is(Tk::Identifier) {
                break;
            }
            let k = self.ident()?;
            let get = k == "get";
            let acc = if self.eat(Tk::Equal) {
                Accessor::Named(self.ident()?)
            } else {
                let mut p = "value".to_string();
                if self.eat(Tk::ParenOpen) {
                    if !self.is(Tk::ParenClose) {
                        p = self.ident()?;
                        if self.eat(Tk::Colon) {
                            self.ty()?;
                        }
                    }
                    self.expect(Tk::ParenClose)?;
                }
                self.expect(Tk::Colon)?;
                Accessor::Body(p, self.suite()?)
            };
            if get {
                v.getter = Some(acc)
            } else {
                v.setter = Some(acc)
            }
            self.eat(Tk::Comma);
        }
        if indented {
            self.expect(Tk::Dedent)?;
        }
        Ok(())
    }

    fn params(&mut self, end: Tk) -> R<(Vec<VarDecl>, Option<String>)> {
        self.push_ml(true);
        self.advance();
        let (mut ps, mut rest) = (vec![], None);
        while !self.is(end) {
            let dots = self.eat(Tk::PeriodPeriodPeriod);
            let mut v = VarDecl { name: self.ident()?, ..Default::default() };
            self.typed(&mut v)?;
            if self.eat(Tk::Equal) {
                v.init = Some(self.expr()?);
            }
            if dots {
                rest = Some(v.name)
            } else {
                ps.push(v)
            }
            if !self.eat(Tk::Comma) {
                break;
            }
        }
        self.close(end)?;
        Ok((ps, rest))
    }

    fn func(&mut self) -> R<Func> {
        self.advance();
        let mut f = Func::default();
        if !self.is(Tk::ParenOpen) {
            f.name = self.ident()?;
        }
        (f.params, f.rest) = self.params(Tk::ParenClose)?;
        if self.eat(Tk::Arrow) {
            f.ret = Some(self.ty()?);
        }
        if self.eat(Tk::Colon) {
            f.body = self.suite()?;
        }
        Ok(f)
    }

    /// An indented block, or statements on the same line.
    fn suite(&mut self) -> R<Vec<Stmt>> {
        let mut out = vec![];
        if self.eat(Tk::Newline) {
            if !self.eat(Tk::Indent) {
                return self.err("expected an indented block");
            }
            while !self.is(Tk::Dedent) && !self.is(Tk::Eof) && !self.at_closer() {
                self.stmt(&mut out)?;
            }
            self.eat(Tk::Dedent);
        } else {
            loop {
                self.stmt_inline(&mut out)?;
                if !self.eat(Tk::Semicolon) || self.is(Tk::Newline) {
                    break;
                }
            }
            if self.is(Tk::Newline) && !*self.multiline.last().unwrap() {
                self.advance();
            }
        }
        Ok(out)
    }
    /// A comma or closing bracket ends a lambda body even without a dedent.
    fn at_closer(&self) -> bool {
        matches!(self.cur.kind, Tk::Comma | Tk::ParenClose | Tk::BracketClose | Tk::BraceClose)
    }
    fn stmt(&mut self, out: &mut Vec<Stmt>) -> R<()> {
        self.end_stmt()?;
        if self.is(Tk::Dedent) || self.is(Tk::Eof) {
            return Ok(());
        }
        self.stmt_inline(out)?;
        self.end_stmt()
    }

    fn stmt_inline(&mut self, out: &mut Vec<Stmt>) -> R<()> {
        let s = match self.cur.kind {
            Tk::Pass | Tk::Breakpoint => {
                self.advance();
                Stmt::Pass
            }
            Tk::Break => {
                self.advance();
                Stmt::Break
            }
            Tk::Continue => {
                self.advance();
                Stmt::Continue
            }
            Tk::Annotation => {
                self.advance();
                if self.is(Tk::ParenOpen) {
                    self.args()?;
                }
                return Ok(());
            }
            Tk::Var | Tk::Const => Stmt::Var(self.var()?),
            Tk::Return => {
                self.advance();
                let none = matches!(
                    self.cur.kind,
                    Tk::Newline
                        | Tk::Semicolon
                        | Tk::Eof
                        | Tk::Dedent
                        | Tk::ParenClose
                        | Tk::Comma
                        | Tk::BracketClose
                        | Tk::BraceClose
                );
                Stmt::Return(if none { None } else { Some(self.expr()?) })
            }
            Tk::Assert => {
                self.advance();
                self.args()?;
                Stmt::Pass
            }
            Tk::If => {
                self.advance();
                self.if_rest()?
            }
            Tk::While => {
                self.advance();
                let c = self.expr()?;
                self.expect(Tk::Colon)?;
                Stmt::While(c, self.suite()?)
            }
            Tk::For => {
                self.advance();
                let n = self.ident()?;
                let t = if self.eat(Tk::Colon) { Some(self.ty()?) } else { None };
                self.expect(Tk::In)?;
                let e = self.expr()?;
                self.expect(Tk::Colon)?;
                Stmt::For(n, t, e, self.suite()?)
            }
            Tk::Match => {
                let save = (self.pos, self.cur.clone(), self.after_newline);
                self.advance();
                if matches!(self.cur.kind, Tk::Equal | Tk::Period | Tk::ParenOpen | Tk::BracketOpen)
                    && self.cur.kind != Tk::ParenOpen
                {
                    (self.pos, self.cur, self.after_newline) = save;
                    self.cur.kind = Tk::Identifier;
                    self.cur.text = "match".into();
                    self.simple()?
                } else {
                    self.match_stmt()?
                }
            }
            _ => self.simple()?,
        };
        out.push(s);
        Ok(())
    }

    fn if_rest(&mut self) -> R<Stmt> {
        let c = self.expr()?;
        self.expect(Tk::Colon)?;
        let a = self.suite()?;
        let b = if self.eat(Tk::Elif) {
            vec![self.if_rest()?]
        } else if self.eat(Tk::Else) {
            self.expect(Tk::Colon)?;
            self.suite()?
        } else {
            vec![]
        };
        Ok(Stmt::If(c, a, b))
    }

    fn match_stmt(&mut self) -> R<Stmt> {
        let e = self.expr()?;
        self.expect(Tk::Colon)?;
        self.expect(Tk::Newline)?;
        self.expect(Tk::Indent)?;
        let mut bs = vec![];
        loop {
            self.end_stmt()?;
            if self.is(Tk::Dedent) || self.is(Tk::Eof) {
                break;
            }
            let mut patterns = vec![self.pattern()?];
            while self.eat(Tk::Comma) {
                patterns.push(self.pattern()?);
            }
            let guard = if self.eat(Tk::When) { Some(self.expr()?) } else { None };
            self.expect(Tk::Colon)?;
            bs.push(Branch { patterns, guard, body: self.suite()? });
        }
        self.eat(Tk::Dedent);
        Ok(Stmt::Match(e, bs))
    }

    fn pattern(&mut self) -> R<Pattern> {
        Ok(match self.cur.kind {
            Tk::Underscore => {
                self.advance();
                Pattern::Wild
            }
            Tk::PeriodPeriod => {
                self.advance();
                Pattern::Rest
            }
            Tk::Var => {
                self.advance();
                Pattern::Bind(self.ident()?)
            }
            Tk::BracketOpen => {
                self.push_ml(true);
                self.advance();
                let mut v = vec![];
                while !self.is(Tk::BracketClose) {
                    v.push(self.pattern()?);
                    if !self.eat(Tk::Comma) {
                        break;
                    }
                }
                self.close(Tk::BracketClose)?;
                Pattern::Array(v)
            }
            Tk::BraceOpen => {
                self.push_ml(true);
                self.advance();
                let (mut v, mut open) = (vec![], false);
                while !self.is(Tk::BraceClose) {
                    if self.eat(Tk::PeriodPeriod) {
                        open = true;
                    } else {
                        let k = self.expr()?;
                        v.push((k, if self.eat(Tk::Colon) { Some(self.pattern()?) } else { None }));
                    }
                    if !self.eat(Tk::Comma) {
                        break;
                    }
                }
                self.close(Tk::BraceClose)?;
                Pattern::Dict(v, open)
            }
            _ => Pattern::Expr(self.expr()?),
        })
    }

    fn simple(&mut self) -> R<Stmt> {
        let e = self.expr()?;
        let op = match self.cur.kind {
            Tk::Equal => None,
            Tk::PlusEqual => Some("+"),
            Tk::MinusEqual => Some("-"),
            Tk::StarEqual => Some("*"),
            Tk::SlashEqual => Some("/"),
            Tk::StarStarEqual => Some("**"),
            Tk::PercentEqual => Some("%"),
            Tk::LessLessEqual => Some("<<"),
            Tk::GreaterGreaterEqual => Some(">>"),
            Tk::AmpEqual => Some("&"),
            Tk::PipeEqual => Some("|"),
            Tk::CaretEqual => Some("^"),
            _ => return Ok(Stmt::Expr(e)),
        };
        self.advance();
        let v = self.expr()?;
        Ok(Stmt::Assign(e, op, v))
    }

    fn args(&mut self) -> R<Vec<Expr>> {
        self.push_ml(true);
        self.expect(Tk::ParenOpen)?;
        let mut v = vec![];
        while !self.is(Tk::ParenClose) {
            v.push(self.expr()?);
            if !self.eat(Tk::Comma) {
                break;
            }
        }
        self.close(Tk::ParenClose)?;
        Ok(v)
    }

    pub fn expr(&mut self) -> R<Expr> {
        let mut e = self.ternary()?;
        while self.eat(Tk::As) {
            e = Expr::As(e.into(), self.ty()?);
        }
        Ok(e)
    }
    fn ternary(&mut self) -> R<Expr> {
        let a = self.or()?;
        if self.eat(Tk::If) {
            let c = self.ternary()?;
            self.expect(Tk::Else)?;
            let b = self.ternary()?;
            return Ok(Expr::Ternary(c.into(), a.into(), b.into()));
        }
        Ok(a)
    }
    fn or(&mut self) -> R<Expr> {
        let mut a = self.and()?;
        while self.is(Tk::Or) || self.is(Tk::PipePipe) {
            self.advance();
            a = Expr::Or(a.into(), self.and()?.into());
        }
        Ok(a)
    }
    fn and(&mut self) -> R<Expr> {
        let mut a = self.not()?;
        while self.is(Tk::And) || self.is(Tk::AmpAmp) {
            self.advance();
            a = Expr::And(a.into(), self.not()?.into());
        }
        Ok(a)
    }
    fn not(&mut self) -> R<Expr> {
        if self.is(Tk::Not) || self.is(Tk::Bang) {
            self.advance();
            return Ok(Expr::Unary("not", self.not()?.into()));
        }
        self.contains()
    }
    fn contains(&mut self) -> R<Expr> {
        let mut a = self.binary(0)?;
        loop {
            if self.eat(Tk::In) {
                a = Expr::Binary("in", a.into(), self.binary(0)?.into());
            } else if self.is(Tk::Not) {
                self.advance();
                self.expect(Tk::In)?;
                a = Expr::Unary("not", Expr::Binary("in", a.into(), self.binary(0)?.into()).into());
            } else {
                return Ok(a);
            }
        }
    }
    fn binary(&mut self, level: usize) -> R<Expr> {
        const L: &[&[(Tk, &str)]] = &[
            &[
                (Tk::EqualEqual, "=="),
                (Tk::BangEqual, "!="),
                (Tk::Less, "<"),
                (Tk::LessEqual, "<="),
                (Tk::Greater, ">"),
                (Tk::GreaterEqual, ">="),
            ],
            &[(Tk::Pipe, "|")],
            &[(Tk::Caret, "^")],
            &[(Tk::Amp, "&")],
            &[(Tk::LessLess, "<<"), (Tk::GreaterGreater, ">>")],
            &[(Tk::Plus, "+"), (Tk::Minus, "-")],
            &[(Tk::Star, "*"), (Tk::Slash, "/"), (Tk::Percent, "%")],
        ];
        if level == L.len() {
            return self.sign();
        }
        let mut a = self.binary(level + 1)?;
        while let Some((_, op)) = L[level].iter().find(|(k, _)| *k == self.cur.kind) {
            self.advance();
            a = Expr::Binary(op, a.into(), self.binary(level + 1)?.into());
        }
        Ok(a)
    }
    fn sign(&mut self) -> R<Expr> {
        if self.eat(Tk::Minus) {
            return Ok(match self.sign()? {
                Expr::Lit(Value::Int(i)) => Expr::Lit(Value::Int(-i)),
                Expr::Lit(Value::Float(f)) => Expr::Lit(Value::Float(-f)),
                e => Expr::Unary("-", e.into()),
            });
        }
        if self.eat(Tk::Plus) {
            return self.sign();
        }
        if self.eat(Tk::Tilde) {
            return Ok(Expr::Unary("~", self.sign()?.into()));
        }
        let mut a = self.type_test()?;
        while self.eat(Tk::StarStar) {
            a = Expr::Binary("**", a.into(), self.type_test()?.into());
        }
        Ok(a)
    }
    fn type_test(&mut self) -> R<Expr> {
        let mut a = self.awaited()?;
        while self.eat(Tk::Is) {
            let neg = self.eat(Tk::Not);
            a = Expr::Is(a.into(), self.ty()?, neg);
        }
        Ok(a)
    }
    fn awaited(&mut self) -> R<Expr> {
        if self.eat(Tk::Await) {
            return Ok(Expr::Await(self.awaited()?.into()));
        }
        let a = self.primary()?;
        self.postfix(a)
    }
    fn postfix(&mut self, mut a: Expr) -> R<Expr> {
        loop {
            match self.cur.kind {
                Tk::Period => {
                    self.advance();
                    a = Expr::Attr(a.into(), self.ident()?);
                }
                Tk::ParenOpen => {
                    let v = self.args()?;
                    a = Expr::Call(a.into(), v);
                }
                Tk::BracketOpen => {
                    self.push_ml(true);
                    self.advance();
                    let i = self.expr()?;
                    self.close(Tk::BracketClose)?;
                    a = Expr::Index(a.into(), i.into());
                }
                _ => return Ok(a),
            }
        }
    }

    fn node_path(&mut self, unique: bool) -> R<Expr> {
        let mut s = String::new();
        if unique {
            s.push('%');
        } else if self.eat(Tk::Slash) {
            s.push('/');
        }
        loop {
            if self.eat(Tk::Percent) {
                s.push('%');
            }
            if self.is(Tk::Literal) {
                s += self.advance().value.unwrap().as_str();
            } else {
                s += &self.ident()?;
            }
            if !self.is(Tk::Slash) {
                break;
            }
            self.advance();
            s.push('/');
        }
        Ok(Expr::NodePath(s))
    }

    fn primary(&mut self) -> R<Expr> {
        let f = |v| Ok(Expr::Lit(Value::Float(v)));
        match self.cur.kind {
            Tk::Literal => Ok(Expr::Lit(self.advance().value.unwrap())),
            Tk::Pi => {
                self.advance();
                f(std::f64::consts::PI)
            }
            Tk::Tau => {
                self.advance();
                f(std::f64::consts::TAU)
            }
            Tk::Inf => {
                self.advance();
                f(f64::INFINITY)
            }
            Tk::Nan => {
                self.advance();
                f(f64::NAN)
            }
            Tk::SelfKw => {
                self.advance();
                Ok(Expr::SelfRef)
            }
            Tk::Dollar => {
                self.advance();
                self.node_path(false)
            }
            Tk::Percent => {
                self.advance();
                self.node_path(true)
            }
            Tk::Preload => {
                self.advance();
                let mut a = self.args()?;
                Ok(Expr::Preload(a.remove(0).into()))
            }
            Tk::Super => {
                self.advance();
                let n = if self.eat(Tk::Period) { Some(self.ident()?) } else { None };
                Ok(Expr::SuperCall(n, self.args()?))
            }
            Tk::ParenOpen => {
                self.push_ml(true);
                self.advance();
                let e = self.expr()?;
                self.close(Tk::ParenClose)?;
                Ok(e)
            }
            Tk::BracketOpen => {
                self.push_ml(true);
                self.advance();
                let mut v = vec![];
                while !self.is(Tk::BracketClose) {
                    v.push(self.expr()?);
                    if !self.eat(Tk::Comma) {
                        break;
                    }
                }
                self.close(Tk::BracketClose)?;
                Ok(Expr::Array(v))
            }
            Tk::BraceOpen => {
                self.push_ml(true);
                self.advance();
                let mut v = vec![];
                while !self.is(Tk::BraceClose) {
                    let k = self.expr()?;
                    if self.eat(Tk::Colon) {
                        v.push((k, self.expr()?));
                    } else {
                        self.expect(Tk::Equal)?;
                        let k = match k {
                            Expr::Ident(k) => Expr::Lit(Value::String(k)),
                            k => k,
                        };
                        v.push((k, self.expr()?));
                    }
                    if !self.eat(Tk::Comma) {
                        break;
                    }
                }
                self.close(Tk::BraceClose)?;
                Ok(Expr::Dict(v))
            }
            Tk::Func => self.lambda(),
            _ if keyword(&self.cur).is_some() => Ok(Expr::Ident(self.ident()?)),
            _ => self.err("expected an expression"),
        }
    }

    fn lambda(&mut self) -> R<Expr> {
        let outer = *self.multiline.last().unwrap();
        self.multiline.push(false);
        if outer {
            self.stash.push(self.indents.clone());
            self.indents.push(self.line_indent());
        }
        self.advance();
        let mut f = Func::default();
        if !self.is(Tk::ParenOpen) {
            f.name = self.ident()?;
        }
        (f.params, f.rest) = self.params(Tk::ParenClose)?;
        if self.eat(Tk::Arrow) {
            f.ret = Some(self.ty()?);
        }
        self.expect(Tk::Colon)?;
        if self.is(Tk::Newline) {
            f.body = self.suite()?;
        } else {
            loop {
                self.stmt_inline(&mut f.body)?;
                if !self.eat(Tk::Semicolon) {
                    break;
                }
            }
        }
        self.multiline.pop();
        if outer {
            self.indents = self.stash.pop().unwrap();
            self.pending = 0;
            while matches!(self.cur.kind, Tk::Newline | Tk::Indent | Tk::Dedent) {
                self.advance();
            }
        }
        Ok(Expr::Lambda(f.into()))
    }
    /// Indentation of the source line holding the current token.
    fn line_indent(&self) -> u32 {
        (0..self.pos as u32).rev().find_map(|i| self.lines.get(&i)).map_or(0, |(_, c)| c - 1)
    }
}

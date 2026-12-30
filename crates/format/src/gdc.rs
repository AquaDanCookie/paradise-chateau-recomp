//! Compiled script token stream (GDSC).
use crate::math::*;
use crate::reader::{unzstd, Reader, Res};
use crate::value::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
#[rustfmt::skip]
pub enum Tk {
    Empty, Annotation, Identifier, Literal, Less, LessEqual, Greater, GreaterEqual, EqualEqual, BangEqual,
    And, Or, Not, AmpAmp, PipePipe, Bang, Amp, Pipe, Tilde, Caret, LessLess, GreaterGreater,
    Plus, Minus, Star, StarStar, Slash, Percent,
    Equal, PlusEqual, MinusEqual, StarEqual, StarStarEqual, SlashEqual, PercentEqual, LessLessEqual, GreaterGreaterEqual, AmpEqual, PipeEqual, CaretEqual,
    If, Elif, Else, For, While, Break, Continue, Pass, Return, Match, When,
    As, Assert, Await, Breakpoint, Class, ClassName, Const, Enum, Extends, Func, In, Is, Namespace, Preload, SelfKw, Signal, Static, Super, Trait, Var, Void, Yield,
    BracketOpen, BracketClose, BraceOpen, BraceClose, ParenOpen, ParenClose, Comma, Semicolon, Period, PeriodPeriod, PeriodPeriodPeriod, Colon, Dollar, Arrow, Underscore,
    Newline, Indent, Dedent, Pi, Tau, Inf, Nan, Conflict, Backtick, Question, Error, Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Tk,
    pub text: String,
    pub value: Option<Value>,
    pub line: u32,
}

/// Tokens plus the (token index, line, column) of the first token on each source line.
pub struct Script {
    pub tokens: Vec<Token>,
    pub lines: Vec<(u32, u32, u32)>,
}

/// Skips the element type of a typed container.
fn container(r: &mut Reader, kind: u32) -> Res<()> {
    match kind {
        0 => {}
        1 => {
            r.u32()?;
        }
        _ => {
            let n = r.u32()? as usize;
            r.take(n)?;
            r.pad4(n)?;
        }
    }
    Ok(())
}

pub fn decode_variant(r: &mut Reader) -> Res<Value> {
    let h = r.u32()?;
    let wide = h & (1 << 16) != 0;
    let f = |r: &mut Reader| -> Res<f32> {
        if wide {
            Ok(r.f64()? as f32)
        } else {
            r.f32()
        }
    };
    let s = |r: &mut Reader| -> Res<String> {
        let n = r.u32()? as usize;
        let v = String::from_utf8_lossy(r.take(n)?).into_owned();
        r.pad4(n)?;
        Ok(v)
    };
    Ok(match h & 0xFF {
        0 => Value::Nil,
        1 => Value::Bool(r.u32()? != 0),
        2 => Value::Int(if wide { r.u64()? as i64 } else { r.i32()? as i64 }),
        3 => Value::Float(if wide { r.f64()? } else { r.f32()? as f64 }),
        4 => Value::String(s(r)?),
        5 => Value::Vector2(Vector2::new(f(r)?, f(r)?)),
        21 => Value::StringName(s(r)?),
        22 => {
            let n = r.u32()?;
            if n & 0x8000_0000 == 0 {
                return Err("old NodePath encoding".into());
            }
            let n = n & 0x7FFF_FFFF;
            let subs = r.u32()?;
            let fl = r.u32()?;
            let mut o = if fl & 1 != 0 { "/".to_string() } else { String::new() };
            for i in 0..n + subs {
                let t = s(r)?;
                if i >= n {
                    o.push(':')
                } else if i > 0 {
                    o.push('/')
                }
                o += &t;
            }
            Value::NodePath(o)
        }
        20 => Value::Color(Color::new(r.f32()?, r.f32()?, r.f32()?, r.f32()?)),
        24 => {
            // Full object: class name, then named properties. Reported as a dictionary with a "class" entry.
            let c = s(r)?;
            if c.is_empty() {
                return Ok(Value::Nil);
            }
            let mut d = vec![(Value::String("class".into()), Value::String(c))];
            for _ in 0..r.u32()? {
                d.push((Value::String(s(r)?), decode_variant(r)?));
            }
            Value::Dictionary(d)
        }
        27 => {
            container(r, h >> 16 & 3)?;
            container(r, h >> 18 & 3)?;
            let n = r.u32()? & 0x7FFF_FFFF;
            Value::Dictionary((0..n).map(|_| Ok((decode_variant(r)?, decode_variant(r)?))).collect::<Res<_>>()?)
        }
        28 => {
            container(r, h >> 16 & 3)?;
            let n = r.u32()? & 0x7FFF_FFFF;
            Value::Array((0..n).map(|_| decode_variant(r)).collect::<Res<_>>()?)
        }
        t => return Err(format!("unsupported constant type {t}")),
    })
}

pub fn parse(b: &[u8]) -> Res<Script> {
    let mut r = Reader::new(b);
    if r.take(4)? != b"GDSC" {
        return Err("not a compiled script".into());
    }
    let ver = r.u32()?;
    if ver != 101 {
        return Err(format!("unsupported script version {ver}"));
    }
    let n = r.u32()? as usize;
    let buf = if n == 0 { b[12..].to_vec() } else { unzstd(&b[12..], n)? };
    let mut r = Reader::new(&buf);
    let (ni, nc, nl, nt) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let mut idents = vec![];
    for _ in 0..ni {
        let n = r.u32()?;
        idents
            .push((0..n).map(|_| Ok(char::from_u32(r.u32()? ^ 0xb6b6_b6b6).unwrap_or('?'))).collect::<Res<String>>()?);
    }
    let consts = (0..nc).map(|_| decode_variant(&mut r)).collect::<Res<Vec<_>>>()?;
    let ls = (0..nl).map(|_| Ok((r.u32()?, r.u32()?))).collect::<Res<Vec<_>>>()?;
    let cs = (0..nl).map(|_| Ok((r.u32()?, r.u32()?))).collect::<Res<std::collections::HashMap<_, _>>>()?;
    let mut lines: Vec<_> = ls.into_iter().map(|(t, l)| (t, l, cs.get(&t).copied().unwrap_or(1))).collect();
    lines.sort();
    let mut tokens = vec![];
    for _ in 0..nt {
        let wide = r.b.get(r.p).is_some_and(|c| c & 0x80 != 0);
        let v = if wide { r.u32()? } else { r.u8()? as u32 };
        let line = r.u32()?;
        let k = (v & 0x7F) as u8;
        if k > Tk::Eof as u8 {
            return Err(format!("bad token {k}"));
        }
        // SAFETY: Tk is repr(u8), contiguous from 0, and k was range-checked above.
        let kind: Tk = unsafe { std::mem::transmute(k) };
        let i = (v >> 8) as usize;
        let mut t = Token { kind, text: String::new(), value: None, line };
        match kind {
            Tk::Annotation | Tk::Identifier => t.text = idents.get(i).cloned().ok_or("bad identifier index")?,
            Tk::Literal | Tk::Error => t.value = Some(consts.get(i).cloned().ok_or("bad constant index")?),
            _ => {}
        }
        tokens.push(t);
    }
    Ok(Script { tokens, lines })
}

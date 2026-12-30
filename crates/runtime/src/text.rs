//! Text layout for labels, buttons and rich text.
use crate::font::{self, Font};
use crate::names::{Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::theme;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::RefCell;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;
#[allow(unused_imports)]
use std::string::String as Str;

/// Moving text: waves with frequency and height, or shakes with rate and strength.
#[derive(Clone, Copy, PartialEq)]
pub enum Fx {
    Wave(f32, f32),
    Shake(f32, f32),
}
impl Fx {
    /// Offset of the character `ix`, drawn at `x`, at time `t`.
    pub fn at(self, x: f32, ix: usize, t: f64) -> Vector2 {
        match self {
            Fx::Wave(freq, amp) => Vector2::new(0.0, ((freq as f64 * t + x as f64 / 50.0).sin()) as f32 * amp / 10.0),
            Fx::Shake(rate, level) => {
                let step = (t * rate as f64).floor();
                let blend = (((t * rate as f64) - step) * 2.0).min(1.0);
                let angle = |k: f64| {
                    let mut h = (k as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    h = (h ^ h >> 31).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    (h.rotate_right(ix as u32 % 64) % 0x7FFF_FFFF) as f64 / 0x7FFF_FFFF as f64 * std::f64::consts::TAU
                };
                let (a, b) = (angle(step - 1.0), angle(step));
                Vector2::new(
                    (a.sin() + (b.sin() - a.sin()) * blend) as f32,
                    (a.cos() + (b.cos() - a.cos()) * blend) as f32,
                ) * (level / 10.0)
            }
        }
    }
}
#[derive(Clone)]
pub struct Span {
    pub text: Str,
    pub font: Obj,
    pub size: u32,
    pub color: Option<Color>,
    pub underline: bool,
    pub align: i64,
    pub url: Option<Rc<str>>,
    pub fx: Option<Fx>,
}
#[derive(Clone)]
pub struct Gl {
    pub font: Obj,
    pub size: u32,
    pub gid: u16,
    pub x: f32,
    pub adv: f32,
    pub ix: usize,
    pub color: Option<Color>,
    pub underline: bool,
    pub blank: bool,
    pub url: Option<Rc<str>>,
    pub fx: Option<Fx>,
}
#[derive(Clone, Default)]
pub struct Line {
    pub g: Vec<Gl>,
    pub w: f32,
    pub asc: f32,
    pub h: f32,
    pub align: i64,
}
#[derive(Default)]
pub struct Block {
    pub lines: Vec<Line>,
    pub chars: usize,
    pub plain: Str,
}
impl Block {
    pub fn width(&self) -> f32 {
        self.lines.iter().map(|l| l.w).fold(0.0, f32::max)
    }
    pub fn height(&self, gap: f32) -> f32 {
        self.lines.iter().map(|l| l.h + gap).sum::<f32>() - if self.lines.is_empty() { 0.0 } else { gap }
    }
}

pub fn fallback_font() -> Option<Obj> {
    thread_local!(static F: std::cell::OnceCell<Option<Obj>> = const { std::cell::OnceCell::new() });
    F.with(|f| {
        f.get_or_init(|| theme::setting("gui/theme/custom_font").and_then(|p| crate::resource::load(&p))).clone()
    })
}
/// Lays out spans. `wrap` is the wrap mode: 0 off, 1 anywhere, 2 words, 3 words then anywhere.
pub fn layout(spans: &[Span], width: f32, wrap: i64) -> Block {
    let mut b = Block::default();
    let mut para: Vec<(Gl, char)> = vec![];
    let mut align = 0;
    let mut metrics = (0.0f32, 0.0f32);
    let flush = |para: &mut Vec<(Gl, char)>, align: i64, m: (f32, f32), b: &mut Block| {
        let mut start = 0;
        loop {
            let (mut x, mut end, mut space) = (0.0, para.len(), None);
            if wrap > 0 {
                for i in start..para.len() {
                    let (g, c) = &para[i];
                    if x + g.adv > width + 0.01 && *c != ' ' && i > start {
                        end = match (wrap, space) {
                            (2 | 3, Some(s)) => s,
                            (2, None) => {
                                x += g.adv;
                                continue;
                            }
                            _ => i,
                        };
                        break;
                    }
                    x += g.adv;
                    if *c == ' ' || *c == '-' || *c == '\t' {
                        space = Some(i + 1);
                    }
                }
            }
            let mut l = Line { align, asc: m.0, h: m.0 + m.1, ..Default::default() };
            let mut x = 0.0;
            for (g, _) in &para[start..end] {
                let mut g = g.clone();
                g.x = x;
                x += g.adv;
                l.g.push(g);
            }
            l.w = l.g.iter().rev().find(|g| !g.blank).map_or(if end == para.len() { x } else { 0.0 }, |g| {
                if end == para.len() {
                    x
                } else {
                    g.x + g.adv
                }
            });
            for g in &l.g {
                if let Some(f) = font::get(&g.font) {
                    l.asc = l.asc.max(f.ascent(g.size));
                    l.h = l.h.max(l.asc + f.descent(g.size));
                }
            }
            b.lines.push(l);
            if end >= para.len() {
                break;
            }
            start = end;
        }
        para.clear();
    };
    for s in spans {
        let Some(f) = font::get(&s.font) else { continue };
        let vm = |f: &Font| (f.ascent(s.size), f.descent(s.size));
        if metrics.0 == 0.0 {
            metrics = vm(&f);
        }
        align = s.align;
        for (c, (gid, adv)) in s.text.chars().zip(f.shape(&s.text, s.size)) {
            b.plain.push(c);
            if c == '\n' {
                flush(&mut para, align, metrics, &mut b);
                metrics = vm(&f);
                b.chars += 1;
                continue;
            }
            para.push((
                Gl {
                    font: s.font.clone(),
                    size: s.size,
                    gid,
                    x: 0.0,
                    adv,
                    ix: b.chars,
                    color: s.color,
                    underline: s.underline,
                    blank: c.is_whitespace(),
                    url: s.url.clone(),
                    fx: s.fx,
                },
                c,
            ));
            b.chars += 1;
        }
    }
    flush(&mut para, align, metrics, &mut b);
    b
}
pub fn simple(o: &Obj, text: &str, width: f32, wrap: i64) -> Block {
    let Some(font) = theme::font(o, N::font) else { return Block::default() };
    layout(
        &[Span {
            text: text.into(),
            font,
            size: theme::font_size(o, N::font_size),
            color: None,
            underline: false,
            align: 0,
            url: None,
            fx: None,
        }],
        width,
        wrap,
    )
}

#[derive(Default)]
pub struct Cached(RefCell<Option<(Str, Rc<Block>)>>);
/// Layout of a label or rich text node at its current width.
pub fn block(o: &Obj, width: f32) -> Rc<Block> {
    let rich = o.is(N::RichTextLabel);
    let wrap = o.pi(N::autowrap_mode);
    let (text, f, s) = (
        o.ps(N::text),
        theme::font(o, if rich { N::normal_font } else { N::font }),
        theme::font_size(o, if rich { N::normal_font_size } else { N::font_size }),
    );
    let key = format!("{}|{s}|{wrap}|{}|{text}", f.as_ref().map_or(0, |f| f.id), if wrap > 0 { width } else { 0.0 });
    let c = o.ext::<Cached>();
    if let Some((k, b)) = &*c.0.borrow() {
        if *k == key {
            return b.clone();
        }
    }
    let b = Rc::new(if rich {
        layout(&spans(o, &text), width, wrap)
    } else {
        let t = if o.pb(N::uppercase) { text.to_uppercase() } else { text.to_string() };
        simple(o, &t, width, wrap)
    });
    *c.0.borrow_mut() = Some((key, b.clone()));
    b
}
fn spans(o: &Obj, text: &str) -> Vec<Span> {
    let fonts = [N::normal_font, N::bold_font, N::italics_font, N::bold_italics_font].map(|n| theme::font(o, n));
    let sizes = [N::normal_font_size, N::bold_font_size, N::italics_font_size, N::bold_italics_font_size]
        .map(|n| theme::font_size(o, n));
    let mut out = vec![];
    let mut st: Vec<(Str, Str)> = vec![];
    let emit = |t: &str, st: &[(Str, Str)], out: &mut Vec<Span>| {
        if t.is_empty() {
            return;
        }
        let has = |k: &str| st.iter().rev().find(|s| s.0 == k).map(|s| s.1.clone());
        let i = has("b").is_some() as usize + 2 * has("i").is_some() as usize;
        let Some(font) = fonts[i].clone().or_else(|| fonts[0].clone()) else { return };
        let align = st
            .iter()
            .rev()
            .find_map(|s| match s.0.as_str() {
                "center" => Some(1),
                "right" => Some(2),
                "fill" => Some(3),
                "left" => Some(0),
                _ => None,
            })
            .unwrap_or(o.pi(N::horizontal_alignment));
        out.push(Span {
            text: t.replace('\r', ""),
            font,
            size: has("font_size").map_or(sizes[i], |s| parse_int(&s).max(1) as u32),
            color: has("color").map(|c| named(&c)),
            underline: has("u").is_some() || has("url").is_some() && o.pb(N::meta_underlined),
            align,
            url: has("url").map(|u| u.as_str().into()),
            fx: st.iter().rev().find_map(|s| {
                let opt = |k: &str, d: f32| {
                    s.1.split_whitespace()
                        .find_map(|w| w.strip_prefix(k)?.strip_prefix('='))
                        .map_or(d, |v| parse_float(v.trim_matches('"')) as f32)
                };
                match s.0.as_str() {
                    "wave" => Some(Fx::Wave(opt("freq", 5.0), opt("amp", 20.0))),
                    "shake" => Some(Fx::Shake(opt("rate", 20.0), opt("level", 5.0))),
                    _ => None,
                }
            }),
        });
    };
    if !o.pb(N::bbcode_enabled) {
        emit(text, &st, &mut out);
    } else {
        let mut rest = text;
        let mut buf = Str::new();
        while let Some(i) = rest.find('[') {
            buf += &rest[..i];
            rest = &rest[i..];
            let Some(e) = rest.find(']') else { break };
            let tag = &rest[1..e];
            // `[color=red]` keeps its value; `[wave amp=15 freq=5]` keeps its list of options.
            let (k, v) = tag.split_once(['=', ' ']).unwrap_or((tag, ""));
            let known = |k: &str| {
                matches!(
                    k,
                    "b" | "i"
                        | "u"
                        | "s"
                        | "code"
                        | "color"
                        | "center"
                        | "right"
                        | "left"
                        | "fill"
                        | "p"
                        | "font_size"
                        | "url"
                        | "font"
                        | "outline_size"
                        | "outline_color"
                        | "wave"
                        | "shake"
                        | "tornado"
                        | "rainbow"
                        | "fade"
                        | "pulse"
                        | "indent"
                        | "bgcolor"
                        | "fgcolor"
                        | "hint"
                        | "lang"
                )
            };
            match k {
                "lb" => buf.push('['),
                "rb" => buf.push(']'),
                "br" => buf.push('\n'),
                k if k.strip_prefix('/').is_some_and(known) => {
                    emit(&buf, &st, &mut out);
                    buf.clear();
                    if let Some(p) = st.iter().rposition(|s| s.0 == k[1..]) {
                        st.remove(p);
                    }
                }
                k if known(k) => {
                    emit(&buf, &st, &mut out);
                    buf.clear();
                    st.push((k.into(), v.trim_matches('"').into()));
                }
                _ => {
                    buf.push('[');
                    rest = &rest[1..];
                    continue;
                }
            }
            rest = &rest[e + 1..];
        }
        buf += rest;
        emit(&buf, &st, &mut out);
    }
    if out.is_empty() {
        if let Some(font) = fonts[0].clone() {
            out.push(Span {
                text: Str::new(),
                font,
                size: sizes[0],
                color: None,
                underline: false,
                align: 0,
                url: None,
                fx: None,
            });
        }
    }
    out
}
pub fn named(c: &str) -> Color {
    if let Some(c) = Color::from_html(c) {
        return c;
    }
    match c.to_lowercase().as_str() {
        "white" => Color::WHITE,
        "red" => Color::new(1.0, 0.0, 0.0, 1.0),
        "green" => Color::new(0.0, 1.0, 0.0, 1.0),
        "blue" => Color::new(0.0, 0.0, 1.0, 1.0),
        "yellow" => Color::new(1.0, 1.0, 0.0, 1.0),
        "gray" | "grey" => Color::new(0.75, 0.75, 0.75, 1.0),
        "orange" => Color::new(1.0, 0.65, 0.0, 1.0),
        _ => Color::default(),
    }
}
pub fn min_size(o: &Obj) -> Vector2 {
    let wrap = o.pi(N::autowrap_mode);
    let w = o.n().place.size.get().x;
    if o.is(N::RichTextLabel) {
        if !o.pb(N::fit_content) {
            return Vector2::ZERO;
        }
        let b = block(o, w);
        return Vector2::new(
            if wrap == 0 { b.width().ceil() } else { 0.0 },
            b.height(theme::constant(o, N::line_separation)).ceil(),
        );
    }
    let b = block(o, if wrap > 0 { w.max(o.p(N::custom_minimum_size).vec2().x) } else { 0.0 });
    let h = b.height(theme::constant(o, N::line_spacing)).max(0.0);
    let h = if b.lines.is_empty() { 0.0 } else { h };
    if wrap > 0 {
        return Vector2::new(1.0, if o.pb(N::clip_text) || o.pi(N::text_overrun_behavior) > 0 { 1.0 } else { h });
    }
    Vector2::new(if o.pb(N::clip_text) || o.pi(N::text_overrun_behavior) > 0 { 1.0 } else { b.width().ceil() }, h)
}
/// Characters currently shown, or None for all.
pub fn shown(o: &Obj) -> Option<usize> {
    let v = o.pi(N::visible_characters);
    (v >= 0).then_some(v as usize)
}

pub fn handler(c: Name) -> Option<&'static Handler> {
    static L: Handler = Handler { call: Some(label_call), changed: Some(label_changed), ..H };
    static F: Handler = Handler { call: Some(font_call), ..H };
    match c {
        N::Label | N::RichTextLabel => Some(&L),
        N::Font => Some(&F),
        _ => None,
    }
}
fn label_changed(o: &Obj, n: Name) {
    match n {
        N::visible_characters => {
            let t = block(o, o.n().place.size.get().x).chars;
            let v = o.pi(n);
            o.put(N::visible_ratio, Float(if v < 0 || t == 0 { 1.0 } else { (v as f64 / t as f64).min(1.0) }));
        }
        N::visible_ratio => {
            let r = o.p(n).float();
            o.put(
                N::visible_characters,
                Int(if r >= 1.0 {
                    -1
                } else if r <= 0.0 {
                    0
                } else {
                    (block(o, o.n().place.size.get().x).chars as f64 * r) as i64
                }),
            );
        }
        N::text => {
            let r = o.p(N::visible_ratio).float();
            if r < 1.0 && o.is(N::RichTextLabel) {
                label_changed(o, N::visible_ratio);
            }
            crate::control::min_changed(o);
        }
        N::autowrap_mode | N::bbcode_enabled | N::fit_content | N::label_settings | N::uppercase | N::clip_text => {
            crate::control::min_changed(o)
        }
        _ => {}
    }
}
fn label_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let b = || block(o, o.n().place.size.get().x);
    let gap = || theme::constant(o, if o.is(N::Label) { N::line_spacing } else { N::line_separation });
    Some(match m {
        N::get_total_character_count => Int(b().chars as i64),
        N::get_parsed_text => b().plain.as_str().into(),
        N::get_line_count => Int(b().lines.len() as i64),
        N::get_visible_line_count => Int(b().lines.len() as i64),
        N::get_content_height => Int(b().height(gap()) as i64),
        N::get_content_width => Int(b().width() as i64),
        N::get_line_height => Int(b().lines.first().map_or(0.0, |l| l.h) as i64),
        N::append_text | N::add_text => {
            set_native(o, N::text, format!("{}{}", o.ps(N::text), a[0].str()).into());
            Nil
        }
        N::clear => {
            set_native(o, N::text, "".into());
            Nil
        }
        N::newline => {
            set_native(o, N::text, format!("{}\n", o.ps(N::text)).into());
            Nil
        }
        N::scroll_to_line | N::update_image | N::pop => Nil,
        N::is_ready | N::is_finished => Bool(true),
        _ => return None,
    })
}
fn font_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let f = font::get(o)?;
    let s = |i: usize| a.get(i).map_or(16, |v| v.int().max(1) as u32);
    Some(match m {
        N::get_height => f.height(s(0)).into(),
        N::get_ascent => f.ascent(s(0)).into(),
        N::get_descent => f.descent(s(0)).into(),
        N::get_string_size | N::get_multiline_string_size => {
            let z = s(3);
            let w = a.get(2).map_or(-1.0, |v| v.f32());
            let b = layout(
                &[Span {
                    text: a[0].str().to_string(),
                    font: o.clone(),
                    size: z,
                    color: None,
                    underline: false,
                    align: 0,
                    url: None,
                    fx: None,
                }],
                w,
                if m == N::get_multiline_string_size && w > 0.0 { 3 } else { 0 },
            );
            Vector2::new(b.width(), b.height(0.0)).into()
        }
        N::get_char_size => {
            let g = f.shape(&char::from_u32(a[0].int() as u32)?.to_string(), s(1));
            Vector2::new(g[0].1, f.height(s(1))).into()
        }
        N::has_char => Bool(true),
        _ => return None,
    })
}

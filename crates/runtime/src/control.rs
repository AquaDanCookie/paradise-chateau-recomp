//! Control layout, containers, focus, buttons and pointer routing.
use crate::canvas::{global, to_viewport, visible};
use crate::names::{Name, N};
use crate::native::{viewport_of, Handler, H};
use crate::object::*;
use crate::scene::{find_node, root, tree};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use crate::{input, text, texture, theme};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

thread_local! {
    static SORT: RefCell<Vec<Obj>> = const { RefCell::new(vec![]) }; static MIN: RefCell<Vec<Obj>> = const { RefCell::new(vec![]) };
    static FOCUS: RefCell<Option<Obj>> = const { RefCell::new(None) }; static FOCUS_SHOWN: Cell<bool> = const { Cell::new(true) };
    static HOVER: RefCell<Vec<Obj>> = const { RefCell::new(vec![]) }; static GRAB: RefCell<Option<Obj>> = const { RefCell::new(None) }; static ACCEPTED: Cell<bool> = const { Cell::new(false) };
}
const ANCHOR: [Name; 4] = [N::anchor_left, N::anchor_top, N::anchor_right, N::anchor_bottom];
const OFFSET: [Name; 4] = [N::offset_left, N::offset_top, N::offset_right, N::offset_bottom];

pub fn handler(c: Name) -> Option<&'static Handler> {
    static C: Handler = Handler {
        call: Some(call),
        get: Some(get),
        set: Some(set),
        changed: Some(changed),
        enter: Some(|o| {
            if parent(o).is_some_and(|p| p.is(N::Container)) {
                queue_sort(&parent(o).unwrap());
            } else {
                size_changed(o);
            }
            if o.is(N::Container) {
                queue_sort(o);
            }
        }),
        exit: Some(|o| {
            hidden(o);
            GRAB.with(|g| {
                if g.borrow().as_ref().is_some_and(|x| Rc::ptr_eq(x, o)) {
                    *g.borrow_mut() = None;
                }
            });
        }),
        ..H
    };
    static K: Handler = Handler {
        call: Some(|o, m, a| {
            match m {
                N::queue_sort => queue_sort(o),
                N::fit_child_in_rect => fit(a[0].obj()?, a[1].rect()),
                _ => return None,
            }
            Some(Nil)
        }),
        changed: Some(|o, _| {
            min_changed(o);
            queue_sort(o);
        }),
        ..H
    };
    static B: Handler = Handler {
        call: Some(button_call),
        get: Some(|o, n| (n == N::button_pressed).then(|| Bool(o.ext::<Button>().toggled.get()))),
        set: Some(|o, n, v| {
            if n == N::button_pressed {
                let b = o.ext::<Button>();
                if o.pb(N::toggle_mode) && b.toggled.replace(v.truthy()) != v.truthy() {
                    emit(o, N::toggled, &[Bool(v.truthy())]);
                }
                true
            } else {
                false
            }
        }),
        ..H
    };
    static R: Handler = Handler {
        set: Some(range_set),
        call: Some(|o, m, a| {
            match m {
                N::set_value_no_signal => o.put(N::value, clamp(o, a[0].float())),
                N::get_as_ratio => return Some(Float(ratio(o))),
                _ => return None,
            }
            Some(Nil)
        }),
        get: Some(|o, n| (n == N::ratio).then(|| Float(ratio(o)))),
        ..H
    };
    static T: Handler = Handler {
        call: Some(tab_call),
        set: Some(|o, n, v| n == N::current_tab && o.pi(n) == v.int()),
        changed: Some(|o, n| {
            if n == N::current_tab {
                show_tab(o);
                emit(o, N::tab_changed, &[o.p(n)]);
            }
        }),
        ready: Some(show_tab),
        ..H
    };
    Some(match c {
        N::Control => &C,
        N::Container => &K,
        N::BaseButton => &B,
        N::Range => &R,
        N::TabContainer => &T,
        _ => return None,
    })
}
pub fn parent(o: &Obj) -> Option<Obj> {
    o.n().parent().filter(|p| p.class.control)
}
fn kids(o: &Obj) -> Vec<Obj> {
    o.n().children.borrow().iter().filter(|c| c.class.control && c.alive()).cloned().collect()
}
/// Children a container arranges.
fn sortable(o: &Obj) -> Vec<Obj> {
    kids(o).into_iter().filter(|c| c.pb(N::visible) && !c.pb(N::top_level)).collect()
}

// Minimum size

pub fn min_size(o: &Obj) -> Vector2 {
    if let Some(m) = o.n().place.min.get() {
        return m;
    }
    let m = own_min(o).max(o.p(N::custom_minimum_size).vec2());
    let m = match hook(o, N::_get_minimum_size, &[]) {
        Some(v) => m.max(v.vec2()),
        None => m,
    };
    o.n().place.min.set(Some(m));
    m
}
fn own_min(o: &Obj) -> Vector2 {
    let c = |n| theme::constant(o, n);
    let largest = || sortable(o).iter().map(min_size).fold(Vector2::ZERO, |a, b| a.max(b));
    let st = |n| theme::style(o, n).map_or(Vector2::ZERO, |s| theme::min_size(&s));
    let tex = |n| o.po(n).map_or(Vector2::ZERO, |t| texture::size(&t));
    match o.class.name {
        N::Label | N::RichTextLabel => text::min_size(o),
        N::Button | N::CheckBox | N::CheckButton => {
            let s = [N::normal, N::pressed, N::hover, N::hover_pressed, N::disabled, N::focus]
                .map(st)
                .into_iter()
                .fold(Vector2::ZERO, |a, b| a.max(b));
            let t = o.ps(N::text);
            let b = text::simple(o, &t, 0.0, 0);
            let mut z = if t.is_empty() { Vector2::ZERO } else { Vector2::new(b.width().ceil(), b.height(0.0)) };
            if t.is_empty() {
                z.y = b.height(0.0).max(0.0);
            }
            if o.pb(N::clip_text) {
                z.x = 0.0;
            }
            if let Some(i) = icon_size(o) {
                if !o.pb(N::expand_icon) {
                    z.x += i.x + if t.is_empty() { 0.0 } else { c(N::h_separation).max(0.0) };
                    z.y = z.y.max(i.y);
                }
            }
            z + s
        }
        N::TextureButton => {
            if o.pb(N::ignore_texture_size) {
                Vector2::ZERO
            } else {
                [N::texture_normal, N::texture_pressed, N::texture_hover]
                    .map(tex)
                    .into_iter()
                    .find(|v| v.x > 0.0)
                    .unwrap_or_default()
            }
        }
        N::TextureRect => {
            let t = tex(N::texture);
            let z = o.n().place.size.get();
            match o.pi(N::expand_mode) {
                0 => t,
                2 => Vector2::new(z.y, 0.0),
                3 if t.y > 0.0 => Vector2::new(z.y * t.x / t.y, 0.0),
                4 => Vector2::new(0.0, z.x),
                5 if t.x > 0.0 => Vector2::new(0.0, z.x * t.y / t.x),
                _ => Vector2::ZERO,
            }
        }
        N::NinePatchRect => Vector2::new(
            o.pf(N::patch_margin_left) + o.pf(N::patch_margin_right),
            o.pf(N::patch_margin_top) + o.pf(N::patch_margin_bottom),
        ),
        N::VideoStreamPlayer => {
            if o.pb(N::expand) {
                Vector2::ZERO
            } else {
                crate::video::size(o)
            }
        }
        N::PanelContainer => largest() + st(N::panel),
        N::CenterContainer | N::Container => {
            if o.is(N::CenterContainer) || o.script().is_some() {
                largest()
            } else {
                Vector2::ZERO
            }
        }
        N::MarginContainer => {
            largest() + Vector2::new(c(N::margin_left) + c(N::margin_right), c(N::margin_top) + c(N::margin_bottom))
        }
        N::HBoxContainer | N::VBoxContainer | N::BoxContainer => {
            let v = o.is(N::VBoxContainer) || o.pb(N::vertical);
            let k = sortable(o);
            let gap = c(N::separation) * k.len().saturating_sub(1) as f32;
            let mut z = Vector2::ZERO;
            for x in &k {
                let m = min_size(x).ceil();
                if v {
                    z.y += m.y;
                    z.x = z.x.max(m.x);
                } else {
                    z.x += m.x;
                    z.y = z.y.max(m.y);
                }
            }
            if v {
                z.y += gap;
            } else {
                z.x += gap;
            }
            z
        }
        N::GridContainer => {
            let (w, h) = grid(o);
            let g = |v: &[f32], s: f32| v.iter().sum::<f32>() + s * v.len().saturating_sub(1) as f32;
            Vector2::new(g(&w, c(N::h_separation)), g(&h, c(N::v_separation)))
        }
        N::TabContainer => {
            let mut z = kids(o).iter().map(min_size).fold(Vector2::ZERO, |a, b| a.max(b)) + st(N::panel);
            z.y += tab_height(o);
            z
        }
        N::ProgressBar => {
            let s = st(N::background).max(st(N::fill));
            if o.pb(N::show_percentage) {
                s.max(Vector2::new(
                    1.0,
                    s.y + theme::font(o, N::font)
                        .and_then(|f| crate::font::get(&f))
                        .map_or(0.0, |f| f.height(theme::font_size(o, N::font_size))),
                ))
            } else {
                Vector2::new(s.x.max(1.0), s.y.max(1.0))
            }
        }
        N::SubViewportContainer => {
            if o.pb(N::stretch) {
                Vector2::ZERO
            } else {
                o.n()
                    .kids()
                    .iter()
                    .filter(|k| k.is(N::SubViewport))
                    .map(|v| v.p(N::size).vec2())
                    .fold(Vector2::ZERO, |a, b| a.max(b))
            }
        }
        N::LineEdit | N::ItemList => Vector2::new(
            64.0,
            theme::font(o, N::font)
                .and_then(|f| crate::font::get(&f))
                .map_or(16.0, |f| f.height(theme::font_size(o, N::font_size)))
                + 8.0,
        ),
        _ => Vector2::ZERO,
    }
}
/// Button icon size after the width limit.
pub fn icon_size(o: &Obj) -> Option<Vector2> {
    let t = texture::size(&o.po(N::icon)?);
    let m = theme::constant(o, N::icon_max_width);
    Some(if m > 0.0 && t.x > m { Vector2::new(m, t.y * m / t.x) } else { t })
}
pub fn tab_height(o: &Obj) -> f32 {
    if !o.pb(N::tabs_visible) {
        return 0.0;
    }
    let s = theme::style(o, N::tab_unselected).map_or(Vector2::ZERO, |s| theme::min_size(&s));
    s.y + theme::font(o, N::font)
        .and_then(|f| crate::font::get(&f))
        .map_or(0.0, |f| f.height(theme::font_size(o, N::font_size)))
}

/// Drops the cached minimum of a control and of every container above it.
pub fn min_changed(o: &Obj) {
    o.n().place.min.set(None);
    if !o.n().inside.get() {
        return;
    }
    MIN.with(|m| m.borrow_mut().push(o.clone()));
    min_changed_parent(o);
}
pub fn min_changed_parent(o: &Obj) {
    let mut p = parent(o);
    while let Some(x) = p {
        if !x.is(N::Container) {
            break;
        }
        x.n().place.min.set(None);
        queue_sort(&x);
        if x.n().inside.get() {
            MIN.with(|m| m.borrow_mut().push(x.clone()));
        }
        p = parent(&x);
    }
}
pub fn theme_changed(o: &Obj) {
    min_changed(o);
    if o.is(N::Container) {
        queue_sort(o);
    }
}
pub fn queue_sort(o: &Obj) {
    if o.is(N::Container) && !o.n().place.sort.replace(true) {
        SORT.with(|s| s.borrow_mut().push(o.clone()));
    }
}
pub fn parent_changed(o: &Obj) {
    if o.class.control {
        o.n().place.min.set(None);
    }
}
pub fn children_changed(o: &Obj) {
    if o.class.control && o.is(N::Container) {
        min_changed(o);
        queue_sort(o);
        if o.is(N::TabContainer) {
            show_tab(o);
        }
    }
}

/// Applies pending minimum-size updates and container sorts.
pub fn flush_layout() {
    for _ in 0..64 {
        let m = MIN.with(|m| m.take());
        let s = SORT.with(|s| s.take());
        if m.is_empty() && s.is_empty() {
            return;
        }
        for o in m {
            if o.alive() && o.n().inside.get() {
                size_changed(&o);
            }
        }
        for o in s {
            if o.alive() {
                o.n().place.sort.set(false);
                if o.n().inside.get() && visible(&o) {
                    sort(&o);
                    emit(&o, N::sort_children, &[]);
                }
            }
        }
    }
}

/// Lays everything out again after the picture changed its shape.
pub fn view_changed() {
    for o in tree().nodes().iter().filter(|o| o.alive() && o.class.control) {
        if o.pb(N::top_level) || !o.n().parent().is_some_and(|p| p.class.canvas) {
            size_changed(o);
        }
    }
    flush_layout();
    emit(&root(), N::size_changed, &[]);
}

/// With a saved game the main menu has a fifth button, which pushed the list up into the title. The rows then move a
/// little closer together and down.
pub fn space_menu(o: &Obj) {
    if &*o.n().name.borrow() as &str != "ContinueButton" {
        return;
    }
    let Some(list) = o.n().parent().filter(|p| &*p.n().name.borrow() as &str == "MainButtons") else { return };
    let Some(area) = list.n().parent() else { return };
    for (n, k, five, four) in [(&list, "separation", 19, 24), (&area, "margin_bottom", 36, 50)] {
        callv(n, N::add_theme_constant_override, &[k.into(), Int(if o.pb(N::visible) { five } else { four })]);
    }
}

// Rectangles

fn parent_size(o: &Obj) -> Vector2 {
    if !o.n().inside.get() {
        return Vector2::ZERO;
    }
    match o.n().parent() {
        Some(p) if p.class.control && !o.pb(N::top_level) => p.n().place.size.get(),
        Some(p) if p.class.canvas => Vector2::ZERO,
        _ => crate::camera::viewport_size(&viewport_of(o)),
    }
}
fn size_changed(o: &Obj) {
    let ps = parent_size(o);
    let e: [f32; 4] = std::array::from_fn(|i| o.pf(OFFSET[i]) + o.pf(ANCHOR[i]) * if i & 1 == 0 { ps.x } else { ps.y });
    let mut pos = Vector2::new(e[0], e[1]);
    let mut size = Vector2::new(e[2], e[3]) - pos;
    let min = min_size(o);
    let grow = |g: i64, d: f32| match g {
        0 => d,
        2 => d * 0.5,
        _ => 0.0,
    };
    if min.x > size.x {
        pos.x += grow(o.pi(N::grow_horizontal), size.x - min.x);
        size.x = min.x;
    }
    if min.y > size.y {
        pos.y += grow(o.pi(N::grow_vertical), size.y - min.y);
        size.y = min.y;
    }
    let p = &o.n().place;
    let moved = p.pos.replace(pos) != pos;
    let old = p.size.replace(size);
    let sized = (old - size).abs().x > 0.01 || (old - size).abs().y > 0.01;
    if sized {
        // Wrapped text changes height with width.
        if old.x != size.x
            && (o.class.name == N::Label || o.class.name == N::RichTextLabel)
            && o.pi(N::autowrap_mode) != 0
        {
            min_changed(o);
        }
        if o.is(N::Container) {
            queue_sort(o);
        } else {
            for c in kids(o) {
                size_changed(&c);
            }
        }
        if o.is(N::SubViewportContainer) && o.pb(N::stretch) {
            for v in o.n().kids() {
                if v.is(N::SubViewport) {
                    v.put(N::size, (size / o.pf(N::stretch_shrink).max(1.0)).to_i().into());
                    for c in v.n().kids() {
                        if c.class.control {
                            size_changed(&c);
                        }
                    }
                }
            }
        }
        emit(o, N::resized, &[]);
    }
    if moved || sized {
        emit(o, N::item_rect_changed, &[]);
    }
}
fn set_offsets(o: &Obj, r: Rect2) {
    let ps = parent_size(o);
    let e = r.end();
    for (i, v) in [r.position.x, r.position.y, e.x, e.y].into_iter().enumerate() {
        o.put(OFFSET[i], Float((v - o.pf(ANCHOR[i]) * if i & 1 == 0 { ps.x } else { ps.y }) as f64));
    }
}
pub fn rect(o: &Obj) -> Rect2 {
    Rect2::from(o.n().place.pos.get(), o.n().place.size.get())
}
fn set_rect(o: &Obj, r: Rect2) {
    set_offsets(o, r);
    size_changed(o);
}
fn fit(c: &Obj, r: Rect2) {
    let m = min_size(c);
    let (h, v) = (c.pi(N::size_flags_horizontal), c.pi(N::size_flags_vertical));
    let mut q = r;
    let shrink = |f: i64, space: f32| {
        if f & 8 != 0 {
            space
        } else if f & 4 != 0 {
            (space / 2.0).floor()
        } else {
            0.0
        }
    };
    if h & 1 == 0 {
        q.size.x = m.x;
        q.position.x += shrink(h, r.size.x - m.x);
    }
    if v & 1 == 0 {
        q.size.y = m.y;
        q.position.y += shrink(v, r.size.y - m.y);
    }
    for a in ANCHOR {
        c.put(a, Float(0.0));
    }
    set_rect(c, q);
    c.n().place.rot.set(0.0);
    c.n().place.scale.set(Vector2::ONE);
}
fn grid(o: &Obj) -> (Vec<f32>, Vec<f32>) {
    let cols = o.pi(N::columns).max(1) as usize;
    let k = sortable(o);
    let (mut w, mut h) = (vec![0.0f32; cols.min(k.len())], vec![0.0f32; k.len().div_ceil(cols)]);
    for (i, c) in k.iter().enumerate() {
        let m = min_size(c).ceil();
        w[i % cols] = w[i % cols].max(m.x);
        h[i / cols] = h[i / cols].max(m.y);
    }
    (w, h)
}
/// Distributes space along one axis: (minimum, expands, ratio) per item.
fn stretch(items: &[(f32, bool, f32)], space: f32) -> Vec<f32> {
    let mut size: Vec<f32> = items.iter().map(|i| i.0).collect();
    let mut on: Vec<bool> = items.iter().map(|i| i.1).collect();
    let mut avail = items.iter().filter(|i| i.1).map(|i| i.0).sum::<f32>()
        + (space - items.iter().map(|i| i.0).sum::<f32>()).max(0.0);
    let mut total: f32 = items.iter().filter(|i| i.1).map(|i| i.2).sum();
    while total > 0.0 {
        let mut ok = true;
        let mut e = 0.0;
        for i in 0..items.len() {
            if !on[i] {
                continue;
            }
            let f = avail * items[i].2 / total;
            e += f - f.floor();
            if f < items[i].0 {
                on[i] = false;
                total -= items[i].2;
                avail -= items[i].0;
                size[i] = items[i].0;
                ok = false;
                break;
            }
            size[i] = f.floor();
            if e >= 1.0 {
                size[i] += 1.0;
                e -= 1.0;
            }
        }
        if ok {
            break;
        }
    }
    size
}
/// Grid tracks: growing tracks share the space equally, and the first ones take the pixels left over.
fn share(min: &[f32], grows: &dyn Fn(usize) -> bool, space: f32) -> Vec<f32> {
    let mut size = min.to_vec();
    let mut on: Vec<usize> = (0..min.len()).filter(|i| grows(*i)).collect();
    let mut left = space - (0..min.len()).filter(|i| !on.contains(i)).map(|i| min[i]).sum::<f32>();
    while !on.is_empty() && on.iter().any(|i| left / (on.len() as f32) < min[*i]) {
        let k = (1..on.len()).fold(0, |a, b| if min[on[b]] > min[on[a]] { b } else { a });
        left -= min[on.remove(k)];
    }
    let each = (left / on.len().max(1) as f32).floor();
    let extra = (left - each * on.len() as f32) as usize;
    for (n, i) in on.iter().enumerate() {
        size[*i] = each + (n < extra) as i32 as f32;
    }
    size
}
fn sort(o: &Obj) {
    let size = o.n().place.size.get();
    let c = |n| theme::constant(o, n);
    let k = sortable(o);
    let flags = |x: &Obj, v: bool| x.pi(if v { N::size_flags_vertical } else { N::size_flags_horizontal }) & 2 != 0;
    match o.class.name {
        N::HBoxContainer | N::VBoxContainer | N::BoxContainer => {
            let v = o.is(N::VBoxContainer) || o.pb(N::vertical);
            let gap = c(N::separation);
            let size = size.floor();
            let ax = |p: Vector2| if v { p.y } else { p.x };
            let items: Vec<_> =
                k.iter().map(|x| (ax(min_size(x).ceil()), flags(x, v), x.pf(N::size_flags_stretch_ratio))).collect();
            let space = ax(size) - gap * k.len().saturating_sub(1) as f32;
            let f = stretch(&items, space);
            let left = if items.iter().any(|i| i.1) { 0.0 } else { (space - f.iter().sum::<f32>()).max(0.0) };
            let mut at = match o.pi(N::alignment) {
                1 => (left / 2.0).floor(),
                2 => left,
                _ => 0.0,
            };
            for (i, x) in k.iter().enumerate() {
                fit(x, if v { Rect2::new(0.0, at, size.x, f[i]) } else { Rect2::new(at, 0.0, f[i], size.y) });
                at += f[i] + gap;
            }
        }
        N::GridContainer => {
            let cols = o.pi(N::columns).max(1) as usize;
            let (w, h) = grid(o);
            let (gx, gy) = (c(N::h_separation), c(N::v_separation));
            let ex = |v: bool, i: usize| {
                k.iter().enumerate().any(|(n, x)| (if v { n / cols } else { n % cols }) == i && flags(x, v))
            };
            let w = share(&w, &|i| ex(false, i), size.x - gx * w.len().saturating_sub(1) as f32);
            let h = share(&h, &|i| ex(true, i), size.y - gy * h.len().saturating_sub(1) as f32);
            for (i, x) in k.iter().enumerate() {
                let (a, b) = (i % cols, i / cols);
                fit(
                    x,
                    Rect2::new(
                        w[..a].iter().sum::<f32>() + gx * a as f32,
                        h[..b].iter().sum::<f32>() + gy * b as f32,
                        w[a],
                        h[b],
                    ),
                );
            }
        }
        N::MarginContainer => {
            let r = Rect2::new(
                c(N::margin_left),
                c(N::margin_top),
                size.x - c(N::margin_left) - c(N::margin_right),
                size.y - c(N::margin_top) - c(N::margin_bottom),
            );
            for x in &k {
                fit(x, r);
            }
        }
        N::PanelContainer => {
            let m = theme::style(o, N::panel).map_or([0.0; 4], |s| theme::margins(&s));
            for x in &k {
                fit(x, Rect2::new(m[0], m[1], size.x - m[0] - m[2], size.y - m[1] - m[3]));
            }
        }
        N::CenterContainer => {
            for x in &k {
                let m = min_size(x);
                let p = if o.pb(N::use_top_left) { m * -0.5 } else { (size - m) * 0.5 };
                fit(x, Rect2::from(p.floor(), m));
            }
        }
        N::TabContainer => {
            let m = theme::style(o, N::panel).map_or([0.0; 4], |s| theme::margins(&s));
            let t = tab_height(o);
            for x in &k {
                fit(x, Rect2::new(m[0], m[1] + t, size.x - m[0] - m[2], size.y - t - m[1] - m[3]));
            }
        }
        N::SubViewportContainer => {
            if o.pb(N::stretch) {
                for v in o.n().kids() {
                    if v.is(N::SubViewport) {
                        v.put(N::size, (size / o.pf(N::stretch_shrink).max(1.0)).to_i().into());
                    }
                }
            }
        }
        _ => {}
    }
}

// Properties

fn get(o: &Obj, n: Name) -> Option<Variant> {
    let p = &o.n().place;
    Some(match n {
        N::size => p.size.get().into(),
        N::position => p.pos.get().into(),
        N::global_position => global(o).origin.into(),
        N::rotation => p.rot.get().into(),
        N::rotation_degrees => p.rot.get().to_degrees().into(),
        N::scale => p.scale.get().into(),
        _ => return None,
    })
}
fn set(o: &Obj, n: Name, v: &Variant) -> bool {
    let p = &o.n().place;
    match n {
        N::size => {
            let r = Rect2::from(p.pos.get(), v.vec2().max(min_size(o)));
            set_rect(o, r);
        }
        N::position => set_rect(o, Rect2::from(v.vec2(), p.size.get())),
        N::global_position => {
            let up = parent(o).map_or(Transform2D::IDENTITY, |q| global(&q));
            set_rect(o, Rect2::from(up.affine_inverse().xform(v.vec2()), p.size.get()));
        }
        N::rotation => p.rot.set(v.f32()),
        N::rotation_degrees => p.rot.set(v.f32().to_radians()),
        N::scale => p.scale.set(v.vec2()),
        N::anchors_preset | N::layout_mode => {}
        _ => return false,
    }
    true
}
fn changed(o: &Obj, n: Name) {
    if ANCHOR.contains(&n) || OFFSET.contains(&n) || matches!(n, N::grow_horizontal | N::grow_vertical) {
        if o.n().inside.get() {
            size_changed(o);
        }
        return;
    }
    match n {
        N::custom_minimum_size
        | N::text
        | N::texture
        | N::icon
        | N::expand_mode
        | N::stretch
        | N::texture_normal
        | N::ignore_texture_size
        | N::theme
        | N::theme_type_variation
        | N::label_settings => {
            fn all(o: &Obj) {
                min_changed(o);
                for c in kids(o) {
                    all(&c);
                }
            }
            if n == N::theme {
                all(o)
            } else {
                min_changed(o)
            }
        }
        N::size_flags_horizontal | N::size_flags_vertical | N::size_flags_stretch_ratio => {
            if let Some(p) = parent(o) {
                queue_sort(&p);
            }
        }
        _ => {
            if n.as_str().starts_with("theme_override") {
                theme_changed(o);
            }
        }
    }
}
/// Anchors for a layout preset.
fn preset(i: i64) -> [f32; 4] {
    let (x, y) = match i {
        0 | 2 | 4 | 9 => ((0.0, 0.0), i),
        1 | 3 | 6 | 11 => ((1.0, 1.0), i),
        5 | 7 | 8 => ((0.5, 0.5), i),
        10 | 12 | 13 | 14 | 15 => ((0.0, 1.0), i),
        _ => ((0.0, 0.0), i),
    };
    let x = if i == 13 { (0.5, 0.5) } else { x };
    let y = match y {
        0 | 1 | 5 | 10 => (0.0, 0.0),
        2 | 3 | 7 | 12 => (1.0, 1.0),
        4 | 6 | 8 | 14 => (0.5, 0.5),
        _ => (0.0, 1.0),
    };
    [x.0, y.0, x.1, y.1]
}
fn call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    if m.as_str().contains("theme_") {
        if let Some(r) = theme::call(o, m, a) {
            return Some(r);
        }
    }
    let anchors = |i: i64| {
        let r = rect(o);
        let q = preset(i);
        for (k, v) in ANCHOR.iter().zip(q) {
            o.put(*k, Float(v as f64));
        }
        r
    };
    Some(match m {
        N::get_combined_minimum_size | N::get_minimum_size => min_size(o).into(),
        N::update_minimum_size => {
            min_changed(o);
            Nil
        }
        N::reset_size => {
            set(o, N::size, &Vector2::ZERO.into());
            Nil
        }
        N::get_rect => rect(o).into(),
        N::get_global_rect => {
            let t = global(o);
            Rect2::from(t.origin, o.n().place.size.get() * t.scale()).into()
        }
        N::get_screen_position => global(o).origin.into(),
        N::set_anchors_preset => {
            let r = anchors(a[0].int());
            if a.get(1).is_some_and(|k| k.truthy()) {
                size_changed(o);
            } else {
                set_rect(o, r);
            }
            Nil
        }
        N::set_anchors_and_offsets_preset | N::set_offsets_preset => {
            let i = a[0].int();
            if m == N::set_anchors_and_offsets_preset {
                anchors(i);
            }
            let (mode, mg) = (a.get(1).map_or(0, |v| v.int()), a.get(2).map_or(0.0, |v| v.f32()));
            let (ms, z) = (min_size(o), o.n().place.size.get());
            let s = Vector2::new(if mode & 1 == 0 { ms.x } else { z.x }, if mode & 2 == 0 { ms.y } else { z.y });
            let q = preset(i);
            let off = |a0: f32, a1: f32, s: f32| {
                if a0 != a1 {
                    (mg, -mg)
                } else if a0 == 0.0 {
                    (mg, mg + s)
                } else if a0 == 1.0 {
                    (-mg - s, -mg)
                } else {
                    (-s / 2.0, s / 2.0)
                }
            };
            let (x, y) = (off(q[0], q[2], s.x), off(q[1], q[3], s.y));
            for (k, v) in OFFSET.iter().zip([x.0, y.0, x.1, y.1]) {
                o.put(*k, Float(v as f64));
            }
            size_changed(o);
            Nil
        }
        N::set_anchor => {
            o.put(ANCHOR[a[0].int() as usize & 3], a[1].clone());
            size_changed(o);
            Nil
        }
        N::set_offset => {
            o.put(OFFSET[a[0].int() as usize & 3], a[1].clone());
            size_changed(o);
            Nil
        }
        N::set_anchor_and_offset => {
            let i = a[0].int() as usize & 3;
            o.put(ANCHOR[i], a[1].clone());
            o.put(OFFSET[i], a[2].clone());
            size_changed(o);
            Nil
        }
        N::set_size | N::set_position | N::set_global_position => {
            set(o, crate::names::name(&m.as_str()[4..]), &a[0]);
            Nil
        }
        N::get_parent_area_size => parent_size(o).into(),
        N::grab_focus => {
            grab(o, !a.first().is_some_and(|h| h.truthy()));
            Nil
        }
        N::release_focus => {
            if has_focus(o) {
                release_focus();
            }
            Nil
        }
        N::has_focus => Bool(has_focus(o)),
        N::accept_event => {
            ACCEPTED.with(|a| a.set(true));
            input::handled();
            Nil
        }
        N::grab_click_focus => Nil,
        N::find_next_valid_focus => step_focus(o, true).into(),
        N::find_prev_valid_focus => step_focus(o, false).into(),
        N::find_valid_focus_neighbor => neighbor(o, a[0].int()).into(),
        N::is_hovered => Bool(hovered().is_some_and(|h| Rc::ptr_eq(&h, o))),
        N::warp_mouse | N::set_drag_forwarding | N::begin_bulk_theme_override | N::end_bulk_theme_override => Nil,
        N::get_cursor_shape => o.p(N::mouse_default_cursor_shape),
        _ => return None,
    })
}
fn clamp(o: &Obj, v: f64) -> Variant {
    let (lo, hi, st) = (o.p(N::min_value).float(), o.p(N::max_value).float(), o.p(N::step).float());
    let v = if st > 0.0 { ((v - lo) / st + 0.5).floor() * st + lo } else { v };
    Float(if o.pb(N::allow_greater) { v } else { v.min(hi) }.max(lo))
}
pub fn ratio(o: &Obj) -> f64 {
    let (lo, hi) = (o.p(N::min_value).float(), o.p(N::max_value).float());
    if hi > lo {
        ((o.p(N::value).float() - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        1.0
    }
}
fn range_set(o: &Obj, n: Name, v: &Variant) -> bool {
    match n {
        N::value => {
            let v = clamp(o, v.float());
            if v != o.p(n) {
                o.put(n, v.clone());
                emit(o, N::value_changed, &[v]);
            }
        }
        N::ratio => {
            let (lo, hi) = (o.p(N::min_value).float(), o.p(N::max_value).float());
            return range_set(o, N::value, &Float(lo + (hi - lo) * v.float()));
        }
        _ => return false,
    }
    true
}
fn show_tab(o: &Obj) {
    let c = o.pi(N::current_tab).max(0) as usize;
    for (i, k) in kids(o).iter().enumerate() {
        set_native(k, N::visible, Bool(i == c));
    }
}
fn tab_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let k = kids(o);
    Some(match m {
        N::get_tab_count => Int(k.len() as i64),
        N::get_tab_control => k.get(a[0].int() as usize).cloned().into(),
        N::get_current_tab_control => k.get(o.pi(N::current_tab) as usize).cloned().into(),
        N::set_tab_title => {
            if let Some(c) = k.get(a[0].int() as usize) {
                c.put(crate::names::name("metadata/_tab_name"), a[1].clone());
            }
            Nil
        }
        N::get_tab_title => tab_title(k.get(a[0].int() as usize)?).into(),
        N::get_tab_bar => o.into(),
        _ => return None,
    })
}
/// Position and width of every tab along the top of a tab container.
pub fn tab_spans(o: &Obj) -> Vec<(f32, f32)> {
    let mut x = theme::constant(o, N::side_margin);
    kids(o)
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let m = theme::style(o, if i as i64 == o.pi(N::current_tab) { N::tab_selected } else { N::tab_unselected })
                .map_or([0.0; 4], |s| theme::margins(&s));
            let w = crate::text::simple(o, &tab_title(k), 0.0, 0).width().ceil() + m[0] + m[2];
            x += w;
            (x - w, w)
        })
        .collect()
}
fn tab_event(o: &Obj, e: &Obj) -> bool {
    if !e.is(N::InputEventMouse) {
        return false;
    }
    let p = e.p(N::position).vec2();
    let at = if p.y >= 0.0 && p.y < tab_height(o) {
        tab_spans(o).iter().position(|(x, w)| p.x >= *x && p.x < x + w).map_or(-1, |i| i as i64)
    } else {
        -1
    };
    let key = crate::names::name("hovered_tab");
    if o.stored(key).map_or(-1, |v| v.int()) != at {
        o.put(key, Int(at));
        emit(o, N::tab_hovered, &[Int(at)]);
    }
    if at < 0 || !e.is(N::InputEventMouseButton) || !e.pb(N::pressed) || e.pi(N::button_index) != 1 {
        return false;
    }
    emit(o, N::tab_clicked, &[Int(at)]);
    set_native(o, N::current_tab, Int(at));
    true
}
pub fn tab_title(c: &Obj) -> Rc<str> {
    c.stored(crate::names::name("metadata/_tab_name")).map_or_else(|| c.n().name.borrow().clone(), |v| v.str())
}

// Focus

pub fn focus_owner() -> Option<Obj> {
    FOCUS.with(|f| f.borrow().clone()).filter(|o| o.alive())
}
pub fn has_focus(o: &Obj) -> bool {
    focus_owner().is_some_and(|f| Rc::ptr_eq(&f, o))
}
pub fn focus_visible(o: &Obj) -> bool {
    has_focus(o) && FOCUS_SHOWN.with(|s| s.get())
}
pub fn release_focus() {
    if let Some(o) = FOCUS.with(|f| f.take()) {
        if o.alive() {
            emit(&o, N::focus_exited, &[]);
        }
    }
}
pub fn hidden(o: &Obj) {
    if let Some(f) = focus_owner() {
        if Rc::ptr_eq(&f, o) || crate::scene::is_ancestor(o, &f) {
            release_focus();
        }
    }
}
fn grab(o: &Obj, shown: bool) {
    if !o.n().inside.get() || o.pi(N::focus_mode) == 0 {
        return;
    }
    FOCUS_SHOWN.with(|s| s.set(shown));
    if has_focus(o) {
        return;
    }
    release_focus();
    FOCUS.with(|f| *f.borrow_mut() = Some(o.clone()));
    emit(o, N::focus_entered, &[]);
    let v = viewport_of(o);
    emit(&v, N::gui_focus_changed, &[o.into()]);
}
fn focusable(o: &Obj) -> bool {
    o.class.control
        && o.pi(N::focus_mode) == 2
        && visible(o)
        && o.n().inside.get()
        && !(o.is(N::BaseButton) && o.pb(N::disabled))
}
fn step_focus(o: &Obj, next: bool) -> Option<Obj> {
    let p = o.ps(if next { N::focus_next } else { N::focus_previous });
    if !p.is_empty() {
        if let Some(n) = find_node(o, &p) {
            return Some(n);
        }
    }
    let l: Vec<Obj> = tree().nodes().iter().filter(|n| focusable(n)).cloned().collect();
    let i = l.iter().position(|x| Rc::ptr_eq(x, o));
    let n = l.len();
    if n == 0 {
        return None;
    }
    Some(
        l[match (i, next) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, _) => 0,
        }]
        .clone(),
    )
}
/// Focus target in a direction: 0 left, 1 up, 2 right, 3 down.
fn neighbor(o: &Obj, side: i64) -> Option<Obj> {
    let p = o.ps([N::focus_neighbor_left, N::focus_neighbor_top, N::focus_neighbor_right, N::focus_neighbor_bottom]
        [side as usize & 3]);
    if !p.is_empty() {
        return find_node(o, &p).filter(focusable);
    }
    let r = |x: &Obj| {
        let t = to_viewport(x);
        t.xform_rect(Rect2::from(Vector2::ZERO, x.n().place.size.get()))
    };
    let a = r(o);
    let d = [Vector2::new(-1.0, 0.0), Vector2::new(0.0, -1.0), Vector2::new(1.0, 0.0), Vector2::new(0.0, 1.0)]
        [side as usize & 3];
    let v = viewport_of(o);
    tree()
        .nodes()
        .iter()
        .filter(|x| focusable(x) && !Rc::ptr_eq(x, o) && Rc::ptr_eq(&viewport_of(x), &v))
        .filter_map(|x| {
            let b = r(x);
            let along = if d.x != 0.0 {
                if d.x > 0.0 {
                    b.position.x - a.end().x
                } else {
                    a.position.x - b.end().x
                }
            } else if d.y > 0.0 {
                b.position.y - a.end().y
            } else {
                a.position.y - b.end().y
            };
            if along < -2.0 {
                return None;
            }
            let gap = |a0: f32, a1: f32, b0: f32, b1: f32| (b0 - a1).max(a0 - b1).max(0.0);
            let side = if d.x != 0.0 {
                gap(a.position.y, a.end().y, b.position.y, b.end().y)
            } else {
                gap(a.position.x, a.end().x, b.position.x, b.end().x)
            };
            Some((along.max(0.0) + side * 4.0 + (a.center() - b.center()).length() * 0.01, x.clone()))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|x| x.1)
}

// Buttons

#[derive(Default)]
pub struct Button {
    pub down: Cell<bool>,
    pub hover: Cell<bool>,
    pub toggled: Cell<bool>,
    key: Cell<bool>,
}
fn button_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let b = o.ext::<Button>();
    Some(match m {
        N::is_pressed => Bool(b.toggled.get() || b.down.get()),
        N::is_hovered => Bool(b.hover.get()),
        N::set_pressed_no_signal => {
            b.toggled.set(a[0].truthy());
            Nil
        }
        N::set_pressed => {
            set_native(o, N::button_pressed, a[0].clone());
            Nil
        }
        N::get_draw_mode => Int(draw_mode(o)),
        _ => return None,
    })
}
/// 0 normal, 1 pressed, 2 hover, 3 disabled, 4 hover pressed.
pub fn draw_mode(o: &Obj) -> i64 {
    if o.pb(N::disabled) {
        return 3;
    }
    if !o.has_ext() {
        return 0;
    }
    let b = o.ext::<Button>();
    let on = b.toggled.get() != (b.down.get() && (b.hover.get() || b.key.get() || o.pb(N::keep_pressed_outside)));
    match (on, b.hover.get()) {
        (true, true) => 4,
        (true, false) => 1,
        (false, true) => 2,
        _ => 0,
    }
}
fn fire(o: &Obj) {
    if o.pb(N::toggle_mode) {
        let v = !o.ext::<Button>().toggled.get();
        set_native(o, N::button_pressed, Bool(v));
    }
    emit(o, N::pressed, &[]);
    hook(o, N::_pressed, &[]);
}
fn button_event(o: &Obj, e: &Obj) -> bool {
    if o.pb(N::disabled) {
        return false;
    }
    let b = o.ext::<Button>();
    let on_press = o.pi(N::action_mode) == 0;
    let release = |fire_it: bool| {
        if b.down.replace(false) {
            emit(o, N::button_up, &[]);
            if fire_it && !on_press && o.alive() {
                fire(o);
            }
        }
    };
    if e.is(N::InputEventMouseButton) {
        let bit = 1 << (e.pi(N::button_index) - 1).max(0);
        if o.pi(N::button_mask) & bit == 0 {
            return false;
        }
        if e.pb(N::pressed) {
            b.down.set(true);
            emit(o, N::button_down, &[]);
            if on_press && o.alive() {
                fire(o);
            }
        } else {
            release(b.hover.get());
        }
        return true;
    }
    if has_focus(o) && input::matches(e, N::ui_accept) && !e.pb(N::echo) {
        if input::is_down(e) {
            b.key.set(true);
            b.down.set(true);
            emit(o, N::button_down, &[]);
            if on_press && o.alive() {
                fire(o);
            }
        } else if b.key.replace(false) {
            release(true);
        }
        return true;
    }
    false
}

// Pointer routing

pub fn hovered() -> Option<Obj> {
    HOVER.with(|h| h.borrow().first().cloned()).filter(|o| o.alive())
}
fn pointer_off(o: &Obj) -> bool {
    let mut c = Some(o.clone());
    while let Some(x) = c {
        match x.pi(N::mouse_behavior_recursive) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        c = parent(&x);
    }
    false
}
/// Topmost control under a viewport point.
fn pick(o: &Obj, p: Vector2, t: Transform2D) -> Option<Obj> {
    if o.class.canvas && !o.pb(N::visible) {
        return None;
    }
    let t = if o.class.canvas { t.mul(&crate::canvas::local(o)) } else { t };
    let inside = o.class.control && {
        let l = t.affine_inverse().xform(p);
        match hook(o, N::_has_point, &[l.into()]) {
            Some(v) => v.truthy(),
            None => Rect2::from(Vector2::ZERO, o.n().place.size.get()).has_point(l),
        }
    };
    if o.class.control && o.pb(N::clip_contents) && !inside {
        return None;
    }
    if !(o.is(N::Viewport) || o.is(N::CanvasLayer)) {
        let mut k = o.n().kids();
        k.sort_by_key(|c| if c.class.canvas { c.pi(N::z_index) } else { 0 });
        for c in k.iter().rev() {
            if c.is(N::Viewport) || c.is(N::CanvasLayer) {
                continue;
            }
            if let Some(h) = pick(c, p, t) {
                return Some(h);
            }
        }
    }
    (inside && o.pi(N::mouse_filter) != 2 && !pointer_off(o)).then(|| o.clone())
}
fn pick_view(v: &Obj, p: Vector2) -> Option<Obj> {
    let mut layers: Vec<(i64, Obj)> = vec![(0, v.clone())];
    fn scan(o: &Obj, out: &mut Vec<(i64, Obj)>) {
        for c in o.n().children.borrow().iter() {
            if c.is(N::Viewport) || (c.class.canvas && !c.pb(N::visible)) {
                continue;
            }
            if c.is(N::CanvasLayer) && c.pb(N::visible) {
                out.push((c.pi(N::layer), c.clone()));
            }
            scan(c, out);
        }
    }
    scan(v, &mut layers);
    layers.sort_by_key(|l| l.0);
    for (_, l) in layers.iter().rev() {
        let t = if l.is(N::CanvasLayer) { crate::canvas::layer_xf(l) } else { crate::camera::canvas2d(l) };
        fn below(o: &Obj, p: Vector2, t: Transform2D) -> Option<Obj> {
            for c in o.n().kids().iter().rev() {
                if c.is(N::Viewport) || c.is(N::CanvasLayer) {
                    continue;
                }
                let r = if c.class.canvas { pick(c, p, t) } else { below(c, p, t) };
                if r.is_some() {
                    return r;
                }
            }
            None
        }
        if let Some(h) = below(l, p, t) {
            return Some(h);
        }
    }
    None
}
fn set_hover(h: Option<Obj>) {
    let mut now = vec![];
    let mut c = h;
    while let Some(x) = c {
        now.push(x.clone());
        if x.pi(N::mouse_filter) != 1 {
            break;
        }
        c = parent(&x);
    }
    let old = HOVER.with(|h| h.replace(now.clone()));
    for o in &old {
        if o.alive() && !now.iter().any(|n| Rc::ptr_eq(n, o)) {
            if o.is(N::BaseButton) {
                o.ext::<Button>().hover.set(false);
            }
            emit(o, N::mouse_exited, &[]);
        }
    }
    for n in now.iter().rev() {
        if n.alive() && !old.iter().any(|o| Rc::ptr_eq(n, o)) {
            if n.is(N::BaseButton) {
                n.ext::<Button>().hover.set(true);
            }
            emit(n, N::mouse_entered, &[]);
        }
    }
}
fn localize(e: &Obj, o: &Obj) -> Obj {
    let c = crate::scene::duplicate_resource(e);
    if e.is(N::InputEventMouse) || e.is(N::InputEventScreenTouch) || e.is(N::InputEventScreenDrag) {
        c.put(N::position, to_viewport(o).affine_inverse().xform(e.p(N::position).vec2()).into());
    }
    c
}
/// Offers an event to a control and then its ancestors. Returns true if one of them stopped it.
fn send(o: &Obj, e: &Obj, pointer: bool) -> bool {
    ACCEPTED.with(|a| a.set(false));
    let mut c = Some(o.clone());
    while let Some(x) = c {
        if !x.alive() || !x.n().inside.get() {
            return true;
        }
        let f = x.pi(N::mouse_filter);
        if !pointer || f != 2 {
            let l = localize(e, &x);
            emit(&x, N::gui_input, &[(&l).into()]);
            if x.alive() && !ACCEPTED.with(|a| a.get()) {
                hook(&x, N::_gui_input, &[(&l).into()]);
            }
            if x.alive()
                && !ACCEPTED.with(|a| a.get())
                && (x.is(N::BaseButton) && button_event(&x, &l) || x.is(N::TabContainer) && tab_event(&x, &l))
            {
                ACCEPTED.with(|a| a.set(true));
            }
        }
        if ACCEPTED.with(|a| a.get()) {
            return true;
        }
        if pointer && f == 0 {
            return true;
        }
        c = if x.alive() { parent(&x) } else { None };
    }
    false
}
/// GUI stage of event handling. Returns true when the event was consumed.
pub fn gui_event(e: &Obj) -> bool {
    if e.is(N::InputEventMouse) {
        let p = e.p(N::position).vec2();
        let h = pick_view(&root(), p);
        // A script may keep a button's release to itself, so a grab only counts while another event could still end it.
        let mine = if e.is(N::InputEventMouseButton) { 1 << e.pi(N::button_index) } else { 0 };
        if input::buttons() & !mine == 0 && (mine == 0 || e.pb(N::pressed)) {
            GRAB.with(|g| *g.borrow_mut() = None);
        }
        let grab = GRAB.with(|g| g.borrow().clone()).filter(|g| g.alive() && g.n().inside.get());
        set_hover(match &grab {
            Some(g) if !h.as_ref().is_some_and(|h| Rc::ptr_eq(h, g)) => None,
            _ => h.clone(),
        });
        let target = grab.or(h);
        if e.is(N::InputEventMouseButton) {
            let down = e.pb(N::pressed);
            let i = e.pi(N::button_index);
            if down && i <= 3 {
                GRAB.with(|g| *g.borrow_mut() = target.clone());
                let mut f = target.clone();
                while let Some(x) = f {
                    if x.pi(N::focus_mode) > 0 {
                        grab_click(&x);
                        break;
                    }
                    if x.pi(N::mouse_filter) != 1 {
                        break;
                    }
                    f = parent(&x);
                }
            }
            let r = target.is_some_and(|t| send(&t, e, true));
            if !down {
                GRAB.with(|g| *g.borrow_mut() = None);
                set_hover(pick_view(&root(), p));
            }
            return r;
        }
        return target.is_some_and(|t| send(&t, e, true));
    }
    let f = focus_owner();
    if let Some(f) = &f {
        if visible(f) && send(f, e, false) {
            return true;
        }
    }
    if !input::is_down(e) {
        return false;
    }
    let Some(f) = f else { return false };
    let next = if input::matches(e, N::ui_focus_next) {
        step_focus(&f, true)
    } else if input::matches(e, N::ui_focus_prev) {
        step_focus(&f, false)
    } else {
        [N::ui_left, N::ui_up, N::ui_right, N::ui_down]
            .iter()
            .position(|a| input::matches(e, *a))
            .and_then(|s| neighbor(&f, s as i64))
    };
    match next {
        Some(n) => {
            grab(&n, true);
            true
        }
        None => false,
    }
}
fn grab_click(o: &Obj) {
    grab(o, false);
}
/// Cursor shape requested by the hovered control.
pub fn cursor() -> i64 {
    hovered().map_or(0, |h| h.pi(N::mouse_default_cursor_shape))
}
/// Re-evaluates hover after the interface moved under a still pointer.
pub fn refresh_hover(p: Vector2) {
    if input::buttons() == 0 {
        GRAB.with(|g| *g.borrow_mut() = None);
    }
    if GRAB.with(|g| g.borrow().is_none()) {
        set_hover(pick_view(&root(), p));
    }
}

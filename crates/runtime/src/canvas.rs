//! 2D items: transforms, visibility and canvas layers.
use crate::names::{name, Name, N};
use crate::native::{viewport_of, Handler, H};
use crate::object::*;
use crate::scene::root;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::Cell;
#[allow(unused_imports)]
use std::string::String;

/// Placement of a 2D item. `size` is only meaningful for controls.
#[derive(Clone)]
pub struct Place {
    pub pos: Cell<Vector2>,
    pub rot: Cell<f32>,
    pub scale: Cell<Vector2>,
    pub size: Cell<Vector2>,
    pub min: Cell<Option<Vector2>>,
    pub sort: Cell<bool>,
}
impl Default for Place {
    fn default() -> Self {
        Self {
            pos: Default::default(),
            rot: Default::default(),
            scale: Cell::new(Vector2::ONE),
            size: Default::default(),
            min: Default::default(),
            sort: Default::default(),
        }
    }
}

pub fn handler(c: Name) -> Option<&'static Handler> {
    static CI: Handler = Handler {
        call: Some(item_call),
        get: Some(|o, n| (n == N::global_position && o.class.control).then(|| global(o).origin.into())),
        set: Some(|o, n, v| n == N::visible && o.pb(n) == v.truthy()),
        changed: Some(item_changed),
        ..H
    };
    static N2: Handler = Handler { call: Some(call2), get: Some(get2), set: Some(set2), ..H };
    static CL: Handler = Handler {
        call: Some(|o, m, _| {
            match m {
                N::show => set_native(o, N::visible, Bool(true)),
                N::hide => set_native(o, N::visible, Bool(false)),
                N::get_final_transform => return Some(layer_xf(o).into()),
                _ => return None,
            }
            Some(Nil)
        }),
        changed: Some(|o, n| {
            if n == N::visible {
                emit(o, N::visibility_changed, &[]);
                for c in o.n().kids() {
                    if c.class.canvas {
                        notify_visible(&c);
                    }
                }
            }
        }),
        ..H
    };
    Some(match c {
        N::CanvasItem => &CI,
        N::Node2D => &N2,
        N::CanvasLayer => &CL,
        _ => return None,
    })
}

pub fn local(o: &Obj) -> Transform2D {
    place(o, !o.class.control || !o.pb(N::offset_transform_visual_only), false)
}
/// Transform used for drawing. It includes visual-only offsets, and controls sit on whole pixels.
pub fn drawn(o: &Obj) -> Transform2D {
    place(o, true, true)
}
fn place(o: &Obj, offset: bool, snap: bool) -> Transform2D {
    let p = &o.n().place;
    if o.class.control {
        let pos = p.pos.get();
        let mut t = Transform2D::from_rot_scale(p.rot.get(), p.scale.get(), Vector2::ZERO);
        let piv = o.p(N::pivot_offset).vec2() + o.p(N::pivot_offset_ratio).vec2() * p.size.get();
        t.origin = pos + piv - t.basis_xform(piv);
        if snap && (p.rot.get() * 4.0).sin().abs() < 0.00001 {
            t.origin = (t.origin + Vector2::splat(0.5)).floor();
        }
        if offset && o.pb(N::offset_transform_enabled) {
            let s = p.size.get();
            let piv = o.p(N::offset_transform_pivot).vec2() + o.p(N::offset_transform_pivot_ratio).vec2() * s;
            let mut q = Transform2D::from_rot_scale(
                o.pf(N::offset_transform_rotation),
                o.p(N::offset_transform_scale).vec2(),
                Vector2::ZERO,
            );
            q.origin =
                o.p(N::offset_transform_position).vec2() + o.p(N::offset_transform_position_ratio).vec2() * s + piv
                    - q.basis_xform(piv);
            t = t.mul(&q);
        }
        t
    } else if o.class.n2d {
        Transform2D::from_rot_scale(p.rot.get(), p.scale.get(), p.pos.get())
    } else {
        Transform2D::IDENTITY
    }
}
fn parent_item(o: &Obj) -> Option<Obj> {
    if o.pb(N::top_level) {
        return None;
    }
    o.n().parent().filter(|p| p.class.canvas)
}
/// Transform to the canvas the item belongs to.
pub fn global(o: &Obj) -> Transform2D {
    match parent_item(o) {
        Some(p) => global(&p).mul(&local(o)),
        None => local(o),
    }
}
pub fn layer_xf(l: &Obj) -> Transform2D {
    Transform2D::from_rot_scale(l.pf(N::rotation), l.p(N::scale).vec2(), l.p(N::offset).vec2())
}
/// Transform from an item's canvas to its viewport.
pub fn canvas_xf(o: &Obj) -> Transform2D {
    let mut c = o.n().parent();
    while let Some(x) = c {
        if x.is(N::CanvasLayer) {
            return layer_xf(&x);
        }
        if x.is(N::Viewport) {
            return crate::camera::canvas2d(&x);
        }
        c = x.n().parent();
    }
    Transform2D::IDENTITY
}
pub fn to_viewport(o: &Obj) -> Transform2D {
    canvas_xf(o).mul(&global(o))
}
pub fn visible(o: &Obj) -> bool {
    let mut c = Some(o.clone());
    while let Some(x) = c {
        if (x.class.canvas || x.is(N::CanvasLayer)) && !x.pb(N::visible) {
            return false;
        }
        if x.is(N::Viewport) {
            return true;
        }
        c = if x.class.canvas { x.n().parent() } else { None };
    }
    true
}
pub fn notify_visible(o: &Obj) {
    if !o.pb(N::visible) && o.n().parent().is_none() {
        return;
    }
    emit(o, N::visibility_changed, &[]);
    // Hidden containers are not arranged, so catch up when they appear.
    if o.class.control {
        crate::control::queue_sort(o);
        crate::control::space_menu(o);
    }
    for c in o.n().kids() {
        if c.class.canvas && c.pb(N::visible) {
            notify_visible(&c);
        }
    }
}
fn item_changed(o: &Obj, n: Name) {
    if n == N::visible {
        if o.n().inside.get() {
            notify_visible(o);
            if !o.pb(n) {
                crate::control::hidden(o);
                emit(o, N::hidden, &[]);
            }
        }
        if o.class.control {
            crate::control::min_changed_parent(o);
        }
    }
}
fn item_call(o: &Obj, m: Name, _: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::show => {
            set_native(o, N::visible, Bool(true));
            Nil
        }
        N::hide => {
            set_native(o, N::visible, Bool(false));
            Nil
        }
        N::is_visible_in_tree => Bool(o.n().inside.get() && visible(o)),
        N::queue_redraw | N::move_to_front | N::set_notify_transform | N::force_update_transform => Nil,
        N::get_global_transform => global(o).into(),
        N::get_transform => local(o).into(),
        N::get_global_transform_with_canvas | N::get_screen_transform => to_viewport(o).into(),
        N::get_canvas_transform | N::get_viewport_transform => canvas_xf(o).into(),
        N::get_viewport_rect => crate::camera::viewport_rect(&viewport_of(o)).into(),
        N::get_global_mouse_position => {
            canvas_xf(o).affine_inverse().xform(crate::input::mouse_in(&viewport_of(o))).into()
        }
        N::get_local_mouse_position => {
            to_viewport(o).affine_inverse().xform(crate::input::mouse_in(&viewport_of(o))).into()
        }
        N::get_canvas_item => RID(o.id),
        _ => return None,
    })
}

fn get2(o: &Obj, n: Name) -> Option<Variant> {
    let p = &o.n().place;
    Some(match n {
        N::position => p.pos.get().into(),
        N::rotation => p.rot.get().into(),
        N::rotation_degrees => p.rot.get().to_degrees().into(),
        N::scale => p.scale.get().into(),
        N::transform => local(o).into(),
        N::global_position => global(o).origin.into(),
        N::global_rotation => global(o).rotation().into(),
        N::global_rotation_degrees => global(o).rotation().to_degrees().into(),
        N::global_scale => global(o).scale().into(),
        N::global_transform => global(o).into(),
        _ => return None,
    })
}
fn set2(o: &Obj, n: Name, v: &Variant) -> bool {
    let p = &o.n().place;
    let up = || parent_item(o).map_or(Transform2D::IDENTITY, |p| global(&p));
    let put = |t: Transform2D| {
        p.pos.set(t.origin);
        p.rot.set(t.rotation());
        p.scale.set(t.scale());
    };
    match n {
        N::position => p.pos.set(v.vec2()),
        N::rotation => p.rot.set(v.f32()),
        N::rotation_degrees => p.rot.set(v.f32().to_radians()),
        N::scale => p.scale.set(v.vec2()),
        N::transform => put(v.xf2()),
        N::global_position => p.pos.set(up().affine_inverse().xform(v.vec2())),
        N::global_rotation => p.rot.set(v.f32() - up().rotation()),
        N::global_scale => {
            let s = up().scale();
            p.scale.set(v.vec2() / s);
        }
        N::global_transform => put(up().affine_inverse().mul(&v.xf2())),
        _ => return false,
    }
    true
}
fn call2(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let p = &o.n().place;
    Some(match m {
        N::to_local => global(o).affine_inverse().xform(a[0].vec2()).into(),
        N::to_global => global(o).xform(a[0].vec2()).into(),
        N::rotate => {
            p.rot.set(p.rot.get() + a[0].f32());
            Nil
        }
        N::translate => {
            p.pos.set(p.pos.get() + a[0].vec2());
            Nil
        }
        N::look_at => {
            let d = a[0].vec2() - global(o).origin;
            set2(o, N::global_rotation, &d.angle().into());
            Nil
        }
        N::set_position | N::set_rotation | N::set_scale | N::set_global_position => {
            set2(o, name(&m.as_str()[4..]), &a[0]);
            Nil
        }
        N::get_position | N::get_rotation | N::get_scale | N::get_global_position => get2(o, name(&m.as_str()[4..]))?,
        _ => return None,
    })
}
pub fn is_root_viewport(v: &Obj) -> bool {
    std::rc::Rc::ptr_eq(v, &root())
}

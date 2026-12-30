//! Cameras and viewports.
use crate::canvas::global;
use crate::names::{Name, N};
use crate::native::{gx, viewport_of, Handler, H};
use crate::object::*;
use crate::scene::{root, tree};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

thread_local! { static CURRENT: RefCell<FxHashMap<u64, Obj>> = RefCell::default(); static CURRENT2: RefCell<FxHashMap<u64, Obj>> = RefCell::default(); }

pub fn handler(c: Name) -> Option<&'static Handler> {
    static C3: Handler = Handler {
        enter: Some(|o| {
            let v = viewport_of(o);
            if o.pb(N::current) || current(&v).is_none() {
                make_current(o);
            }
        }),
        exit: Some(|o| {
            let v = viewport_of(o);
            if current(&v).is_some_and(|c| Rc::ptr_eq(&c, o)) {
                CURRENT.with(|m| m.borrow_mut().remove(&v.id));
                let next = tree()
                    .nodes()
                    .iter()
                    .find(|n| {
                        n.alive()
                            && n.is(N::Camera3D)
                            && !Rc::ptr_eq(n, o)
                            && n.n().inside.get()
                            && Rc::ptr_eq(&viewport_of(n), &v)
                    })
                    .cloned();
                if let Some(n) = next {
                    make_current(&n);
                }
            }
        }),
        call: Some(cam_call),
        get: Some(|o, n| (n == N::current).then(|| Bool(o.stored(n).is_some_and(|v| v.truthy())))),
        changed: Some(|o, n| {
            if n == N::current && o.n().inside.get() && o.pb(n) {
                make_current(o);
            }
        }),
        ..H
    };
    static C2: Handler = Handler {
        enter: Some(|o| {
            let v = viewport_of(o);
            CURRENT2.with(|m| {
                m.borrow_mut().entry(v.id).or_insert_with(|| o.clone());
            });
        }),
        exit: Some(|o| CURRENT2.with(|m| m.borrow_mut().retain(|_, c| !Rc::ptr_eq(c, o)))),
        call: Some(|o, m, _| {
            match m {
                N::make_current => {
                    let v = viewport_of(o);
                    CURRENT2.with(|m| m.borrow_mut().insert(v.id, o.clone()));
                }
                N::reset_smoothing | N::force_update_scroll | N::align => {}
                N::is_current => return Some(Bool(true)),
                _ => return None,
            }
            Some(Nil)
        }),
        ..H
    };
    static V: Handler = Handler {
        call: Some(view_call),
        get: Some(|o, n| {
            Some(match n {
                N::size if is_root(o) => crate::menu::view().into(),
                N::canvas_transform => canvas2d(o).into(),
                _ => return None,
            })
        }),
        ..H
    };
    Some(match c {
        N::Camera3D => &C3,
        N::Camera2D => &C2,
        N::Viewport => &V,
        _ => return None,
    })
}
fn is_root(o: &Obj) -> bool {
    crate::canvas::is_root_viewport(o)
}
/// The viewport that holds the 3D world this viewport shows.
pub fn world_of(v: &Obj) -> Obj {
    let mut c = v.clone();
    while !is_root(&c) && !c.pb(N::own_world_3d) {
        match c.n().parent() {
            Some(p) => c = viewport_of(&p),
            None => break,
        }
    }
    c
}
pub fn current(v: &Obj) -> Option<Obj> {
    CURRENT.with(|m| m.borrow().get(&v.id).cloned()).filter(|c| c.alive())
}
fn make_current(o: &Obj) {
    let v = viewport_of(o);
    if let Some(c) = current(&v) {
        c.put(N::current, Bool(false));
    }
    o.put(N::current, Bool(true));
    CURRENT.with(|m| m.borrow_mut().insert(v.id, o.clone()));
}
pub fn viewport_size(v: &Obj) -> Vector2 {
    if is_root(v) {
        let v = crate::menu::view();
        Vector2::new(v.x as f32, v.y as f32)
    } else {
        v.p(N::size).vec2()
    }
}
pub fn viewport_rect(v: &Obj) -> Rect2 {
    Rect2::from(Vector2::ZERO, viewport_size(v))
}
pub fn canvas2d(v: &Obj) -> Transform2D {
    let Some(c) = CURRENT2.with(|m| m.borrow().get(&v.id).cloned()).filter(|c| c.alive() && c.pb(N::enabled)) else {
        return Transform2D::IDENTITY;
    };
    let z = c.p(N::zoom).vec2();
    let half = if c.pi(N::anchor_mode) == 1 { viewport_size(v) * 0.5 / z } else { Vector2::ZERO };
    let tl = global(&c).origin + c.p(N::offset).vec2() - half;
    Transform2D { x: Vector2::new(z.x, 0.0), y: Vector2::new(0.0, z.y), origin: -(tl * z) }
}

pub fn projection(o: &Obj, size: Vector2) -> Mat4 {
    let (n, f, a) = (o.pf(N::near), o.pf(N::far), size.x / size.y);
    let keep_h = o.pi(N::keep_aspect) == 1;
    if o.pi(N::projection) == 0 {
        let mut fov = o.pf(N::fov);
        if !keep_h {
            fov = (2.0 * ((fov.to_radians() * 0.5).tan() / a).atan()).to_degrees();
        }
        Mat4::perspective(fov, a, n, f)
    } else {
        let s = o.pf(N::size) * 0.5;
        let (w, h) = if keep_h { (s * a, s) } else { (s, s / a) };
        Mat4::ortho(-w, w, -h, h, n, f)
    }
}
/// Camera placement without scale.
pub fn camera_xf(o: &Obj) -> Transform3D {
    let t = gx(o);
    Transform3D::new(t.basis.orthonormalized(), t.origin)
}
fn cam_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let t = camera_xf(o);
    let size = viewport_size(&viewport_of(o));
    let p = projection(o, size);
    let persp = o.pi(N::projection) == 0;
    let ndc = |v: Vector2| Vector2::new(v.x / size.x * 2.0 - 1.0, 1.0 - v.y / size.y * 2.0);
    Some(match m {
        N::make_current => {
            make_current(o);
            Nil
        }
        N::clear_current => {
            o.put(N::current, Bool(false));
            Nil
        }
        N::is_current => Bool(o.pb(N::current)),
        N::get_camera_transform => t.into(),
        N::project_ray_origin => {
            if persp {
                t.origin.into()
            } else {
                let q = ndc(a[0].vec2());
                t.xform(Vector3::new(q.x / p.0[0], q.y / p.0[5], -o.pf(N::near))).into()
            }
        }
        N::project_ray_normal | N::project_local_ray_normal => {
            let q = ndc(a[0].vec2());
            let d = if persp {
                Vector3::new(q.x / p.0[0], q.y / p.0[5], -1.0).normalized()
            } else {
                Vector3::new(0.0, 0.0, -1.0)
            };
            if m == N::project_ray_normal { t.basis.xform(d) } else { d }.into()
        }
        N::project_position => {
            let q = ndc(a[0].vec2());
            let z = a[1].f32();
            t.xform(if persp {
                Vector3::new(q.x / p.0[0] * z, q.y / p.0[5] * z, -z)
            } else {
                Vector3::new(q.x / p.0[0], q.y / p.0[5], -z)
            })
            .into()
        }
        N::unproject_position => {
            let l = t.affine_inverse().xform(a[0].vec3());
            let c = p.xform4([l.x, l.y, l.z, 1.0]);
            let w = if c[3] == 0.0 { 1.0 } else { c[3] };
            Vector2::new((c[0] / w * 0.5 + 0.5) * size.x, (0.5 - c[1] / w * 0.5) * size.y).into()
        }
        N::is_position_behind => {
            let f = -t.basis.col(2);
            Bool(f.dot(a[0].vec3() - t.origin) < o.pf(N::near))
        }
        N::is_position_in_frustum => {
            let l = t.affine_inverse().xform(a[0].vec3());
            let c = p.xform4([l.x, l.y, l.z, 1.0]);
            Bool(c[3] > 0.0 && c[..3].iter().all(|v| v.abs() <= c[3]))
        }
        _ => return None,
    })
}
fn view_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::get_camera_3d => current(o).into(),
        N::get_visible_rect => viewport_rect(o).into(),
        N::set_input_as_handled => {
            crate::input::handled();
            Nil
        }
        N::is_input_handled => Bool(crate::input::is_handled()),
        N::gui_get_focus_owner => crate::control::focus_owner().into(),
        N::gui_release_focus => {
            crate::control::release_focus();
            Nil
        }
        N::get_mouse_position => crate::input::mouse_in(o).into(),
        N::warp_mouse => Nil,
        N::get_texture => {
            if let Some(t) = o.stored(N::viewport_texture) {
                return Some(t);
            }
            let t = new_object(N::ViewportTexture);
            t.put(N::viewport, o.into());
            o.put(N::viewport_texture, (&t).into());
            t.into()
        }
        N::get_canvas_transform => canvas2d(o).into(),
        N::get_final_transform | N::get_screen_transform => Transform2D::IDENTITY.into(),
        N::push_input => {
            crate::input::dispatch(&a[0]);
            Nil
        }
        N::gui_get_hovered_control => crate::control::hovered().into(),
        N::find_world_3d => singleton(N::World3D),
        _ => return None,
    })
}
pub fn main_camera() -> Option<Obj> {
    current(&root())
}

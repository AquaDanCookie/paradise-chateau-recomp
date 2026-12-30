//! Tile maps and CPU particles.
use crate::names::{name, Name, N};
use crate::native::{gx, Handler, H};
use crate::object::*;
use crate::rand::unit;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[allow(unused_imports)]
use std::string::String;

#[derive(Clone, Copy)]
pub struct Tile {
    pub source: i32,
    pub atlas: Vector2i,
    pub alt: u16,
}
#[derive(Default)]
pub struct Tiles(RefCell<Option<Rc<FxHashMap<(i32, i32), Tile>>>>);

pub fn handler(c: Name) -> Option<&'static Handler> {
    static T: Handler = Handler {
        call: Some(tile_call),
        changed: Some(|o, n| {
            if n == N::tile_map_data {
                *o.ext::<Tiles>().0.borrow_mut() = None;
            }
        }),
        ..H
    };
    static S: Handler = Handler { call: Some(set_call), ..H };
    static A2: Handler = Handler {
        call: Some(|_, m, _| {
            Some(match m {
                N::get_overlapping_bodies | N::get_overlapping_areas => Variant::from(Vec::<Variant>::new()),
                N::has_overlapping_bodies | N::has_overlapping_areas => Bool(false),
                _ => return None,
            })
        }),
        ..H
    };
    static R2: Handler = Handler {
        call: Some(|o, m, _| {
            (m == N::get_rect).then(|| {
                let z = o.p(N::size).vec2();
                Rect2::from(z * -0.5, z).into()
            })
        }),
        ..H
    };
    Some(match c {
        N::TileMapLayer => &T,
        N::TileSet => &S,
        N::Area2D => &A2,
        N::RectangleShape2D => &R2,
        _ => return None,
    })
}
pub fn tiles(o: &Obj) -> Rc<FxHashMap<(i32, i32), Tile>> {
    let t = o.ext::<Tiles>();
    let r =
        t.0.borrow_mut()
            .get_or_insert_with(|| {
                let mut m = FxHashMap::default();
                if let PackedByteArray(b) = o.p(N::tile_map_data) {
                    for c in b.borrow().get(2..).unwrap_or(&[]).chunks_exact(12) {
                        let g = |i: usize| u16::from_le_bytes([c[i], c[i + 1]]);
                        m.insert(
                            (g(0) as i16 as i32, g(2) as i16 as i32),
                            Tile { source: g(4) as i32, atlas: Vector2i::new(g(6) as i32, g(8) as i32), alt: g(10) },
                        );
                    }
                }
                Rc::new(m)
            })
            .clone();
    r
}
pub fn tile_size(o: &Obj) -> Vector2 {
    o.po(N::tile_set).map_or(Vector2::splat(16.0), |t| t.p(N::tile_size).vec2())
}
pub fn atlas(set: &Obj, source: i32) -> Option<Obj> {
    set.stored(name(&format!("sources/{source}"))).and_then(|v| v.obj().cloned())
}
/// Texture region of an atlas tile.
pub fn tile_region(a: &Obj, c: Vector2i) -> Rect2 {
    let z = a.p(N::texture_region_size).vec2();
    let (m, s) = (a.p(N::margins).vec2(), a.p(N::separation).vec2());
    let n = a.stored(name(&format!("{}:{}/size_in_atlas", c.x, c.y))).map_or(Vector2::ONE, |v| v.vec2());
    Rect2::from(m + c.to_f() * (z + s), z * n)
}
fn tile_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let t = tiles(o);
    let at = || {
        let c = a[0].vec2i();
        t.get(&(c.x, c.y)).copied()
    };
    let z = tile_size(o);
    Some(match m {
        N::get_cell_source_id => Int(at().map_or(-1, |t| t.source as i64)),
        N::get_cell_atlas_coords => at().map_or(Vector2i::splat(-1), |t| t.atlas).into(),
        N::get_cell_alternative_tile => Int(at().map_or(-1, |t| t.alt as i64)),
        N::local_to_map => (a[0].vec2() / z).floor().to_i().into(),
        N::map_to_local => ((a[0].vec2() + Vector2::splat(0.5)) * z).into(),
        N::get_used_cells => t.keys().map(|c| Vector2i::new(c.0, c.1).into()).collect::<Vec<Variant>>().into(),
        N::get_used_rect => {
            let b = t
                .keys()
                .map(|c| Rect2::new(c.0 as f32, c.1 as f32, 1.0, 1.0))
                .reduce(|a, b| a.merge(b))
                .unwrap_or_default();
            crate::ops::conv(b.into(), VT::Rect2i)
        }
        N::set_cell | N::erase_cell => {
            let c = a[0].vec2i();
            let mut n = (*t).clone();
            if m == N::erase_cell || a.get(1).is_none_or(|v| v.int() < 0) {
                n.remove(&(c.x, c.y));
            } else {
                n.insert(
                    (c.x, c.y),
                    Tile {
                        source: a[1].int() as i32,
                        atlas: a.get(2).map_or(Vector2i::default(), |v| v.vec2i()),
                        alt: a.get(3).map_or(0, |v| v.int() as u16),
                    },
                );
            }
            *o.ext::<Tiles>().0.borrow_mut() = Some(Rc::new(n));
            o.touch();
            Nil
        }
        N::get_cell_tile_data => {
            let Some(t) = at() else { return Some(Nil) };
            let d = new_object(N::TileData);
            d.put(N::tile_set, o.p(N::tile_set));
            let src = atlas(&o.po(N::tile_set)?, t.source)?;
            let pre = format!("{}:{}/{}/", t.atlas.x, t.atlas.y, t.alt);
            for (k, v) in src.props.borrow().iter() {
                if let Some(r) = k.as_str().strip_prefix(&pre) {
                    d.put(name(r), v.clone());
                }
            }
            d.into()
        }
        N::clear => {
            *o.ext::<Tiles>().0.borrow_mut() = Some(Default::default());
            Nil
        }
        N::update_internals | N::notify_runtime_tile_data_update => Nil,
        _ => return None,
    })
}
fn set_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let layers = || (0..).take_while(|i| o.stored(name(&format!("custom_data_layer_{i}/name"))).is_some()).count();
    let src = || {
        let mut v: Vec<(i64, Variant)> = o
            .props
            .borrow()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().strip_prefix("sources/")?.parse().ok()?, v.clone())))
            .collect();
        v.sort_by_key(|k| k.0);
        v
    };
    Some(match m {
        N::get_custom_data_layers_count => Int(layers() as i64),
        N::get_custom_data_layer_name => {
            o.stored(name(&format!("custom_data_layer_{}/name", a[0].int()))).unwrap_or("".into())
        }
        N::get_custom_data_layer_by_name | N::has_custom_data_layer_by_name => {
            let i = (0..layers()).find(|i| o.p(name(&format!("custom_data_layer_{i}/name"))) == a[0]);
            if m == N::has_custom_data_layer_by_name {
                Bool(i.is_some())
            } else {
                Int(i.map_or(-1, |i| i as i64))
            }
        }
        N::add_custom_data_layer => {
            o.put(name(&format!("custom_data_layer_{}/name", layers())), "".into());
            Nil
        }
        N::set_custom_data_layer_name => {
            o.put(name(&format!("custom_data_layer_{}/name", a[0].int())), a[1].clone());
            Nil
        }
        N::set_custom_data_layer_type => {
            o.put(name(&format!("custom_data_layer_{}/type", a[0].int())), a[1].clone());
            Nil
        }
        N::get_custom_data_layer_type => {
            o.stored(name(&format!("custom_data_layer_{}/type", a[0].int()))).unwrap_or(Int(0))
        }
        N::get_source_count => Int(src().len() as i64),
        N::get_source_id => Int(src().get(a[0].int() as usize)?.0),
        N::has_source => Bool(atlas(o, a[0].int() as i32).is_some()),
        N::get_source => atlas(o, a[0].int() as i32).into(),
        N::get_physics_layers_count | N::get_terrain_sets_count => Int(0),
        _ => return None,
    })
}

// Particles

#[derive(Clone, Default)]
pub struct Particle {
    pub alive: bool,
    pub t: f64,
    pub life: f64,
    pub pos: Vector3,
    pub vel: Vector3,
    pub ang: f32,
    pub spin: f32,
    pub size: f32,
    pub color: Color,
}
#[derive(Default)]
pub struct Emitter {
    pub list: RefCell<Vec<Particle>>,
    time: Cell<f64>,
    on: Cell<bool>,
    active: Cell<bool>,
    cycle: Cell<u32>,
}
pub fn particle_call(o: &Obj, m: Name, _: &[Variant]) -> Option<Variant> {
    if m == N::restart {
        let e = o.ext::<Emitter>();
        e.list.borrow_mut().clear();
        o.put(N::emitting, Bool(true));
        start(o, &e);
        return Some(Nil);
    }
    None
}
fn start(_: &Obj, e: &Emitter) {
    e.on.set(true);
    e.active.set(true);
    e.time.set(0.0);
    e.cycle.set(0);
}
pub fn particle_changed(o: &Obj, n: Name) {
    if n == N::emitting {
        let e = o.ext::<Emitter>();
        if o.pb(n) {
            start(o, &e);
        } else {
            e.on.set(false);
        }
    }
}
pub fn particle_step(o: &Obj, d: f64) {
    let e = o.ext::<Emitter>();
    if !o.has_ext() || (!e.active.get() && !(o.pb(N::emitting) && !e.on.get())) {
        return;
    }
    if o.pb(N::emitting) && !e.active.get() {
        start(o, &e);
    }
    let d = d * o.p(N::speed_scale).float();
    let is3 = o.class.n3d;
    let n = o.pi(N::amount).max(1) as usize;
    let life = o.p(N::lifetime).float().max(0.001);
    let mut l = e.list.borrow_mut();
    if l.len() != n {
        l.resize(n, Particle::default());
    }
    let one = o.pb(N::one_shot);
    let expl = o.p(N::explosiveness).float();
    let (t0, t1) = (e.time.get(), e.time.get() + d);
    e.time.set(t1);
    let range = |a: Name, b: Name| {
        let (x, y) = (o.pf(a), o.pf(b));
        x + (y - x) * unit() as f32
    };
    let dir = if is3 {
        o.p(N::direction).vec3()
    } else {
        let v = o.p(N::direction).vec2();
        Vector3::new(v.x, v.y, 0.0)
    };
    let at = if o.pb(N::local_coords) {
        Transform3D::IDENTITY
    } else if is3 {
        gx(o)
    } else {
        let g = crate::canvas::global(o);
        Transform3D::new(
            Basis::from_columns(
                Vector3::new(g.x.x, g.x.y, 0.0),
                Vector3::new(g.y.x, g.y.y, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ),
            Vector3::new(g.origin.x, g.origin.y, 0.0),
        )
    };
    let g = if is3 {
        o.p(N::gravity).vec3()
    } else {
        let v = o.p(N::gravity).vec2();
        Vector3::new(v.x, v.y, 0.0)
    };
    let base = o.p(N::color).color();
    let ramp = o.po(N::color_ramp);
    let mut any = false;
    for (i, p) in l.iter_mut().enumerate() {
        // Each particle restarts once per lifetime, at a phase compressed by explosiveness.
        let phase = i as f64 / n as f64 * (1.0 - expl) * life;
        let k = ((t1 - phase) / life).floor();
        let due = k >= 0.0 && ((t0 - phase) / life).floor() < k || (t0 == 0.0 && phase == 0.0);
        if due && e.on.get() && !(one && k > 0.0) {
            let sp = o.pf(N::spread).to_radians();
            let v = if is3 {
                let (a, b) =
                    ((unit() as f32 * 2.0 - 1.0) * sp, (unit() as f32 * 2.0 - 1.0) * sp * (1.0 - o.pf(N::flatness)));
                let q = dir.normalized();
                let bi = if q.y.abs() > 0.99 { Vector3::new(1.0, 0.0, 0.0) } else { Vector3::UP.cross(q).normalized() };
                q.rotated(bi, b).rotated(q.cross(bi).normalized(), a)
            } else {
                let a = dir.y.atan2(dir.x) + (unit() as f32 * 2.0 - 1.0) * sp;
                Vector3::new(a.cos(), a.sin(), 0.0)
            };
            *p = Particle {
                alive: true,
                t: 0.0,
                life,
                pos: at.origin,
                vel: at.basis.xform(v).normalized() * range(N::initial_velocity_min, N::initial_velocity_max),
                ang: range(N::angle_min, N::angle_max).to_radians(),
                spin: range(N::angular_velocity_min, N::angular_velocity_max).to_radians(),
                size: range(N::scale_amount_min, N::scale_amount_max),
                color: base,
            };
        } else if p.alive {
            p.t += d;
            if p.t >= p.life {
                p.alive = false;
            } else {
                p.vel += g * d as f32;
                p.pos += p.vel * d as f32;
                p.ang += p.spin * d as f32;
            }
        }
        if p.alive {
            any = true;
            if let Some(r) = &ramp {
                p.color = base.mul(crate::texture::gradient(r, (p.t / p.life) as f32));
            }
        }
    }
    drop(l);
    if one && t1 >= life && e.on.get() {
        e.on.set(false);
        o.put(N::emitting, Bool(false));
    }
    if !e.on.get() && !any {
        e.active.set(false);
        emit(o, N::finished, &[]);
    }
}

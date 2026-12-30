//! 3D pass: instance collection, lights, sorting and materials.
use super::*;
use crate::camera::{camera_xf, projection, world_of};
use crate::mesh::{self, Surf};
use crate::native::gx;
use crate::physics2;

struct Geo {
    vao: glow::VertexArray,
    bufs: Vec<glow::Buffer>,
    count: i32,
    lines: bool,
}
struct GpuMesh {
    version: u32,
    geo: Vec<Geo>,
    used: u64,
}
pub struct Scene {
    meshes: RefCell<FxHashMap<u64, GpuMesh>>,
    insts: RefCell<FxHashMap<u64, (glow::Buffer, u32, u64)>>,
    quad: glow::VertexArray,
    quad_buf: glow::Buffer,
    shadow: (glow::Framebuffer, Texture),
    empty: glow::VertexArray,
    picks: RefCell<FxHashMap<u64, Pick>>,
}
/// The lights an object is drawn with. `near` is every light whose bounds overlap the object's.
struct Pick {
    near: Vec<u64>,
    used: Rc<Vec<u64>>,
    frame: u64,
}
const SHADOW: i32 = 4096;

#[derive(Clone, Copy)]
enum Shape {
    Mesh(glow::VertexArray, i32, bool),
    Many(glow::VertexArray, i32, i32),
    Quad([f32; 8]),
}
struct Draw {
    shape: Shape,
    mat: Option<Obj>,
    sprite: Option<Sprite>,
    xf: Transform3D,
    tint: Color,
    depth: f32,
    bb: Aabb,
    priority: i64,
    shadow: bool,
    lit: Option<Rc<Vec<u64>>>,
}
#[derive(Clone)]
struct Sprite {
    tex: Texture,
    mips: bool,
    node: Obj,
    glyphs: bool,
}
struct Light {
    kind: u8,
    pos: Vector3,
    dir: Vector3,
    col: Vector3,
    range: f32,
    att: f32,
    spec: f32,
    cone: f32,
    cone_att: f32,
    shadow: Option<f32>,
    id: u64,
    bb: Aabb,
    /// Range times energy, the engine's weight for ranking lights.
    weight: f32,
    mask: i64,
    /// False when faded out or on a layer the camera does not draw. Such a light still takes a slot.
    on: bool,
}

impl Scene {
    pub unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        let quad = gl.create_vertex_array()?;
        let quad_buf = gl.create_buffer()?;
        gl.bind_vertex_array(Some(quad));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad_buf));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 20, 0);
        gl.enable_vertex_attrib_array(4);
        gl.vertex_attrib_pointer_f32(4, 2, glow::FLOAT, false, 20, 12);
        let (f, t) = (gl.create_framebuffer()?, gl.create_texture()?);
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::DEPTH_COMPONENT24 as i32,
            SHADOW,
            SHADOW,
            0,
            glow::DEPTH_COMPONENT,
            glow::UNSIGNED_INT,
            glow::PixelUnpackData::Slice(None),
        );
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::TEXTURE_2D, Some(t), 0);
        gl.draw_buffer(glow::NONE);
        Ok(Self {
            meshes: Default::default(),
            insts: Default::default(),
            quad,
            quad_buf,
            shadow: (f, t),
            empty: gl.create_vertex_array()?,
            picks: Default::default(),
        })
    }
    pub unsafe fn purge(&self, gl: &glow::Context, f: u64) {
        self.meshes.borrow_mut().retain(|_, m| {
            let k = m.used + 1800 > f;
            if !k {
                for g in &m.geo {
                    gl.delete_vertex_array(g.vao);
                    for b in &g.bufs {
                        gl.delete_buffer(*b);
                    }
                }
            }
            k
        });
        self.picks.borrow_mut().retain(|_, p| p.frame + 1800 > f);
        self.insts.borrow_mut().retain(|_, m| {
            let k = m.2 + 1800 > f;
            if !k {
                gl.delete_buffer(m.0);
            }
            k
        });
    }
}

impl Renderer {
    unsafe fn geo(&self, s: &Surf) -> Geo {
        let gl = &self.gl;
        let vao = gl.create_vertex_array().unwrap();
        gl.bind_vertex_array(Some(vao));
        let mut bufs = vec![];
        let mut attr = |i: u32, n: i32, d: &[u8]| {
            let b = gl.create_buffer().unwrap();
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(b));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, d, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(i);
            gl.vertex_attrib_pointer_f32(i, n, glow::FLOAT, false, 0, 0);
            bufs.push(b);
        };
        let n = s.pos.len();
        attr(0, 3, bytes(&s.pos));
        if s.nrm.len() == n {
            attr(1, 3, bytes(&s.nrm));
        }
        if s.tan.len() == n {
            attr(2, 4, bytes(&s.tan));
        }
        if s.col.len() == n {
            attr(3, 4, bytes(&s.col));
        }
        if s.uv.len() == n {
            attr(4, 2, bytes(&s.uv));
        }
        if s.uv2.len() == n {
            attr(5, 2, bytes(&s.uv2));
        }
        let b = gl.create_buffer().unwrap();
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(b));
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, bytes(&s.idx), glow::STATIC_DRAW);
        bufs.push(b);
        Geo { vao, bufs, count: s.idx.len() as i32, lines: s.lines }
    }
    unsafe fn gpu(&self, id: u64, version: u32, surfs: &[Surf]) -> Vec<(glow::VertexArray, i32, bool)> {
        let mut m = self.scene.meshes.borrow_mut();
        let e = m.entry(id).or_insert_with(|| GpuMesh { version: version.wrapping_sub(1), geo: vec![], used: 0 });
        if e.version != version {
            for g in e.geo.drain(..) {
                self.gl.delete_vertex_array(g.vao);
                for b in g.bufs {
                    self.gl.delete_buffer(b);
                }
            }
            e.geo = surfs.iter().map(|s| self.geo(s)).collect();
            e.version = version;
        }
        e.used = self.frame.get();
        e.geo.iter().map(|g| (g.vao, g.count, g.lines)).collect()
    }

    unsafe fn gather(
        &self,
        o: &Obj,
        cam: &Transform3D,
        mask: i64,
        out: &mut Vec<Draw>,
        lights: &mut Vec<Light>,
        env: &mut Option<Obj>,
        bounds: &mut Vec<(usize, usize, Obj, Aabb)>,
    ) {
        if o.class.n3d {
            if !o.pb(N::visible) {
                return;
            }
            if o.is(N::Light3D) {
                lights.push(light(o, cam, mask));
            } else if o.is(N::VisualInstance3D) && o.pi(N::layers) & mask != 0 {
                let from = out.len();
                let whole = self.instance(o, cam, out);
                if let Some(bb) = out[from..].iter().map(|d| d.bb).reduce(|a, b| a.merge(b)) {
                    bounds.push((from, out.len(), o.clone(), whole.unwrap_or(bb)));
                }
            }
        } else if o.is(N::WorldEnvironment) {
            if let Some(e) = o.po(N::environment) {
                *env = Some(e);
            }
        } else if o.class.canvas {
            if !o.n().children.borrow().iter().any(|c| !c.class.canvas) {
                return;
            }
        }
        for c in o.n().children.borrow().iter() {
            if c.is(N::Viewport) && c.pb(N::own_world_3d) {
                continue;
            }
            self.gather(c, cam, mask, out, lights, env, bounds);
        }
    }
    /// Queues everything one node draws. Returns its bounds when they differ from what it draws.
    unsafe fn instance(&self, o: &Obj, cam: &Transform3D, out: &mut Vec<Draw>) -> Option<Aabb> {
        let xf = gx(o);
        let (inv, over) = (cam.affine_inverse(), o.po(N::material_override));
        let shadow = o.pi(N::cast_shadow) != 0;
        let mut add =
            |shape: Shape, mat: Option<Obj>, sprite: Option<Sprite>, xf: Transform3D, tint: Color, bb: Aabb| {
                let mut m = mat;
                let mut first = true;
                loop {
                    let p = m.as_ref().map_or(0, |m| m.pi(N::render_priority))
                        + sprite.as_ref().map_or(0, |s| s.node.pi(N::render_priority));
                    out.push(Draw {
                        shape,
                        mat: m.clone(),
                        sprite: sprite.clone(),
                        xf,
                        tint,
                        depth: -inv.xform(bb.center()).z - o.pf(N::sorting_offset),
                        bb,
                        priority: p,
                        shadow: shadow && first,
                        lit: None,
                    });
                    first = false;
                    match m.and_then(|m| m.po(N::next_pass)) {
                        Some(n) => m = Some(n),
                        None => break,
                    }
                }
            };
        let mut whole: Option<Aabb> = None;
        match o.class.name {
            N::MeshInstance3D => {
                let Some(m) = o.po(N::mesh) else { return None };
                let s = mesh::surfaces(&m);
                whole = s.iter().map(|s| s.aabb()).reduce(|a, b| a.merge(b));
                for (i, (g, s)) in self.gpu(m.id, m.version.get(), &s).into_iter().zip(s.iter()).enumerate() {
                    let mat = over
                        .clone()
                        .or_else(|| {
                            o.stored(name(&format!("surface_material_override/{i}"))).and_then(|v| v.obj().cloned())
                        })
                        .or_else(|| s.mat.clone());
                    add(Shape::Mesh(g.0, g.1, g.2), mat, None, xf, Color::WHITE, xf.xform_aabb(s.aabb()));
                }
            }
            N::MultiMeshInstance3D => {
                let Some(mm) = o.po(N::multimesh) else { return None };
                let Some(m) = mm.po(N::mesh) else { return None };
                let d = mm.ext::<mesh::Multi>();
                let vis = mm.pi(N::visible_instance_count);
                let n = d.xf.borrow().len().min(if vis < 0 { usize::MAX } else { vis as usize });
                if n == 0 {
                    return None;
                }
                let gl = &self.gl;
                let mut ib = self.scene.insts.borrow_mut();
                let e = ib
                    .entry(mm.id)
                    .or_insert_with(|| (gl.create_buffer().unwrap(), mm.version.get().wrapping_sub(1), 0));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(e.0));
                if e.1 != mm.version.get() {
                    let (x, c, u) = (d.xf.borrow(), d.col.borrow(), d.data.borrow());
                    let mut v: Vec<f32> = Vec::with_capacity(n * 24);
                    for i in 0..n {
                        v.extend(x[i].to_gl());
                        v.extend(if mm.pb(N::use_colors) { c[i].arr() } else { [1.0; 4] });
                        v.extend(u[i].arr());
                    }
                    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(&v), glow::DYNAMIC_DRAW);
                    e.1 = mm.version.get();
                }
                e.2 = self.frame.get();
                let s = mesh::surfaces(&m);
                let mut bb: Option<Aabb> = None;
                let mb = mesh::aabb(&m);
                for t in &d.xf.borrow()[..n] {
                    let b = xf.mul(t).xform_aabb(mb);
                    bb = Some(bb.map_or(b, |a| a.merge(b)));
                }
                for (g, s) in self.gpu(mm.id | 1 << 62, m.version.get(), &s).into_iter().zip(s.iter()) {
                    gl.bind_vertex_array(Some(g.0));
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(e.0));
                    for i in 0..6 {
                        gl.enable_vertex_attrib_array(6 + i);
                        gl.vertex_attrib_pointer_f32(6 + i, 4, glow::FLOAT, false, 96, i as i32 * 16);
                        gl.vertex_attrib_divisor(6 + i, 1);
                    }
                    add(
                        Shape::Many(g.0, g.1, n as i32),
                        over.clone().or_else(|| s.mat.clone()),
                        None,
                        xf,
                        Color::WHITE,
                        bb.unwrap(),
                    );
                }
            }
            N::Sprite3D | N::AnimatedSprite3D => {
                let Some((t, src, dst)) = texture::sprite_quad(o) else { return None };
                let f = texture::size(&t);
                if f.x <= 0.0 {
                    return None;
                }
                let (tex, mips) = self.texture(&t);
                let (a, e, k) = (src.position / f, src.end() / f, o.pf(N::pixel_size));
                let (mut u0, mut u1, mut v0, mut v1) = (a.x, e.x, a.y, e.y);
                if o.pb(N::flip_h) {
                    (u0, u1) = (u1, u0);
                }
                if o.pb(N::flip_v) {
                    (v0, v1) = (v1, v0);
                }
                // Sprite pixels run downwards, world units up. The offset is applied with y up.
                let off = o.p(N::offset).vec2();
                let (x0, x1) = (dst.position.x * k, dst.end().x * k);
                let base = dst.position.y - off.y;
                let (y1, y0) = ((-base + off.y) * k, (-(base + dst.size.y) + off.y) * k);
                add(
                    Shape::Quad([x0, y0, x1, y1, u0, v0, u1, v1]),
                    over,
                    Some(Sprite { tex, mips, node: o.clone(), glyphs: false }),
                    xf,
                    o.p(N::modulate).color(),
                    xf.xform_aabb(mesh::bounds(o)),
                );
            }
            N::Label3D => {
                let Some(font) = o.po(N::font).or_else(crate::text::fallback_font) else { return None };
                let (size, k) = (o.pi(N::font_size) as u32, o.pf(N::pixel_size));
                let b = crate::text::layout(
                    &[crate::text::Span {
                        text: o.ps(N::text).to_string(),
                        font,
                        size,
                        color: None,
                        underline: false,
                        align: 0,
                        url: None,
                        fx: None,
                    }],
                    o.pf(N::width),
                    o.pi(N::autowrap_mode),
                );
                let h = b.height(o.pf(N::line_spacing));
                let mut y = match o.pi(N::vertical_alignment) {
                    0 => 0.0,
                    2 => -h,
                    _ => -h / 2.0,
                };
                for l in &b.lines {
                    let x = match o.pi(N::horizontal_alignment) {
                        0 => 0.0,
                        2 => -l.w,
                        _ => -l.w / 2.0,
                    };
                    for (outline, col) in [
                        (o.pi(N::outline_size) as u32, o.p(N::outline_modulate).color()),
                        (0, o.p(N::modulate).color()),
                    ] {
                        if outline == 0 && col.a == 0.0 {
                            continue;
                        }
                        for g in l.g.iter().filter(|g| !g.blank) {
                            let Some(f) = font::get(&g.font) else { continue };
                            let Some(r) = font::raster(&g.font, &f, g.gid, g.size, 0, outline) else { continue };
                            let p = font::PAGE as f32;
                            let (x0, y1) = (x + g.x + r.left as f32, -(y + l.asc - r.top as f32));
                            let q = [
                                x0 * k,
                                (y1 - r.h as f32) * k,
                                (x0 + r.w as f32) * k,
                                y1 * k,
                                r.x as f32 / p,
                                r.y as f32 / p,
                                (r.x + r.w) as f32 / p,
                                (r.y + r.h) as f32 / p,
                            ];
                            add(
                                Shape::Quad(q),
                                over.clone(),
                                Some(Sprite {
                                    tex: self.glyph_page(r.page),
                                    mips: false,
                                    node: o.clone(),
                                    glyphs: true,
                                }),
                                xf,
                                col,
                                Aabb { position: xf.origin, size: Vector3::splat(0.01) },
                            );
                        }
                    }
                    y += l.h + o.pf(N::line_spacing);
                }
            }
            N::CPUParticles3D => {
                if !o.has_ext() {
                    return None;
                }
                let Some(m) = o.po(N::mesh) else { return None };
                let s = mesh::surfaces(&m);
                let g = self.gpu(m.id, m.version.get(), &s);
                for p in o.ext::<physics2::Emitter>().list.borrow().iter().filter(|p| p.alive) {
                    let t = Transform3D::new(
                        Basis::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), p.ang).scaled_local(Vector3::splat(p.size)),
                        p.pos,
                    );
                    let t = if o.pb(N::local_coords) { xf.mul(&t) } else { t };
                    for (g, s) in g.iter().zip(s.iter()) {
                        add(
                            Shape::Mesh(g.0, g.1, g.2),
                            over.clone().or_else(|| s.mat.clone()),
                            None,
                            t,
                            p.color,
                            t.xform_aabb(s.aabb()),
                        );
                    }
                }
            }
            _ if o.is(N::CSGShape3D) && mesh::csg_root(o) => {
                let s = mesh::csg(o);
                whole = s.iter().map(|s| s.aabb()).reduce(|a, b| a.merge(b));
                for (g, s) in self.gpu(o.id, o.version.get(), &s).into_iter().zip(s.iter()) {
                    add(
                        Shape::Mesh(g.0, g.1, g.2),
                        over.clone().or_else(|| s.mat.clone()),
                        None,
                        xf,
                        Color::WHITE,
                        xf.xform_aabb(s.aabb()),
                    );
                }
            }
            _ => {}
        }
        let (custom, margin) = (o.p(N::custom_aabb).aabb(), o.pf(N::extra_cull_margin));
        if custom != Aabb::default() {
            whole = Some(custom);
        }
        whole.map(|b| {
            xf.xform_aabb(Aabb {
                position: b.position - Vector3::splat(margin),
                size: b.size + Vector3::splat(margin * 2.0),
            })
        })
    }

    pub(super) unsafe fn world(&self, cam: &Obj, v: &Obj, t: &Target) {
        let gl = &self.gl;
        let cx = camera_xf(cam);
        let (mut draws, mut lights, mut env, mut bounds) = (vec![], vec![], None, vec![]);
        self.gather(&world_of(v), &cx, cam.pi(N::cull_mask), &mut draws, &mut lights, &mut env, &mut bounds);
        for (from, to, o, bb) in bounds {
            let lit = self.pick(&o, bb, &lights);
            draws[from..to].iter_mut().for_each(|d| d.lit = Some(lit.clone()));
        }
        let env = cam.po(N::environment).or(env);
        let view = cx.affine_inverse();
        let mut proj = projection(cam, Vector2::new(t.w as f32, t.h as f32));
        let frustum = proj.mul(&Mat4(view.to_gl()));
        for i in 0..4 {
            proj.0[i * 4 + 1] = -proj.0[i * 4 + 1];
        }
        let inside = |b: &Aabb| {
            let c: Vec<[f32; 4]> = (0..8)
                .map(|i| {
                    let p = b.corner(i);
                    frustum.xform4([p.x, p.y, p.z, 1.0])
                })
                .collect();
            !(0..3).any(|a| c.iter().all(|p| p[a] > p[3]) || c.iter().all(|p| p[a] < -p[3]))
        };

        // Shadowed directional light, if any.
        let sun = lights.iter().position(|l| l.kind == 0 && l.shadow.is_some());
        let mut shadow_mat = Mat4::IDENTITY;
        if let Some(l) = sun.map(|i| &lights[i]) {
            let reach = 60.0f32.min(cam.pf(N::far));
            let center = cx.origin - cx.basis.col(2) * reach * 0.5;
            let r = reach * 0.75;
            let b = Basis::looking_at(
                -l.dir,
                if l.dir.y.abs() > 0.99 { Vector3::new(0.0, 0.0, 1.0) } else { Vector3::UP },
                false,
            );
            // Snap to texels so shadow edges stay put while the camera moves.
            let q = r * 2.0 / SHADOW as f32;
            let c = b.xform_inv(center);
            let center = b.xform(Vector3::new((c.x / q).floor() * q, (c.y / q).floor() * q, c.z));
            let lv = Transform3D::new(b, center + b.col(2) * 100.0).affine_inverse();
            let lp = Mat4::ortho(-r, r, -r, r, 0.1, 250.0);
            shadow_mat = lp.mul(&Mat4(lv.to_gl()));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.scene.shadow.0));
            gl.viewport(0, 0, SHADOW, SHADOW);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_mask(true);
            gl.depth_func(glow::LEQUAL);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(2.0, 4.0);
            let f = Frame {
                view: lv,
                inv: lv.affine_inverse(),
                proj: lp,
                size: (SHADOW as f32, SHADOW as f32),
                shadow: shadow_mat,
                env: None,
                depth_only: true,
            };
            for d in draws.iter().filter(|d| d.shadow) {
                self.draw(d, &f, &lights, 0, None);
            }
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
            gl.viewport(0, 0, t.w, t.h);
        }

        let f = Frame {
            view,
            inv: cx,
            proj,
            size: (t.w as f32, t.h as f32),
            shadow: shadow_mat,
            env: env.clone(),
            depth_only: false,
        };
        if let Some(e) = &env {
            if e.pi(N::background_mode) == 2 {
                self.sky(e, &f);
            } else if e.pi(N::background_mode) == 1 {
                let c = e.p(N::background_color).color();
                gl.clear_color(c.r, c.g, c.b, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
        draws.retain(|d| inside(&d.bb));
        let (mut solid, mut clear): (Vec<Draw>, Vec<Draw>) = draws.into_iter().partition(|d| !self.transparent(d));
        solid.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.depth.total_cmp(&b.depth)));
        clear.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.depth.total_cmp(&a.depth)));
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        for d in &solid {
            self.draw(d, &f, &lights, 0, sun);
        }
        if let Some(s) = sun {
            for d in &solid {
                self.draw(d, &f, &lights, 1, Some(s));
            }
        }
        if clear.iter().any(|d| self.reads_screen(d)) {
            self.copy_screen(t);
        }
        for d in &clear {
            self.draw(d, &f, &lights, 0, sun);
            if sun.is_some() {
                self.draw(d, &f, &lights, 1, sun);
            }
        }
        gl.disable(glow::STENCIL_TEST);
        gl.depth_mask(true);
        gl.enable(glow::BLEND);
    }
    fn shader_of(&self, d: &Draw) -> Option<Rc<Program>> {
        let m = d.mat.as_ref()?;
        if m.is(N::ShaderMaterial) {
            self.program(&m.po(N::shader)?)
        } else {
            None
        }
    }
    fn reads_screen(&self, d: &Draw) -> bool {
        self.shader_of(d).is_some_and(|p| p.modes.screen)
    }
    fn transparent(&self, d: &Draw) -> bool {
        if let Some(p) = self.shader_of(d) {
            let m = p.modes;
            return (m.alpha && !m.scissor) || m.blend != 0 || m.screen || !m.depth_test;
        }
        if let Some(m) = &d.mat {
            return matches!(m.pi(N::transparency), 1 | 4) || m.pi(N::blend_mode) != 0 || m.pb(N::no_depth_test);
        }
        d.sprite.as_ref().is_some_and(|s| s.node.pi(N::alpha_cut) == 0 || s.node.pb(N::no_depth_test))
    }
    unsafe fn sky(&self, e: &Obj, f: &Frame) {
        let gl = &self.gl;
        let Some(m) = e.po(N::sky).and_then(|s| s.po(N::sky_material)).filter(|m| m.is(N::ShaderMaterial)) else {
            return;
        };
        let Some(p) = m.po(N::shader).and_then(|s| self.program(&s)) else { return };
        gl.use_program(Some(p.id));
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::BLEND);
        gl.disable(glow::CULL_FACE);
        gl.uniform_1_f32(p.loc(gl, "TIME").as_ref(), tree().time.get() as f32);
        gl.uniform_2_f32(p.loc(gl, "u_view_size").as_ref(), f.size.0, f.size.1);
        gl.uniform_matrix_4_f32_slice(p.loc(gl, "u_inv_view").as_ref(), false, &f.inv.to_gl());
        gl.uniform_matrix_4_f32_slice(p.loc(gl, "u_inv_proj").as_ref(), false, &f.proj.inverse().0);
        gl.uniform_1_f32(p.loc(gl, "u_energy").as_ref(), e.pf(N::background_energy_multiplier));
        self.tone(&p, Some(e));
        self.params(&p, &m, 0);
        gl.bind_vertex_array(Some(self.scene.empty));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }
    unsafe fn tone(&self, p: &Program, e: Option<&Obj>) {
        let gl = &self.gl;
        gl.uniform_1_i32(p.loc(gl, "u_tonemap").as_ref(), e.map_or(0, |e| e.pi(N::tonemap_mode)) as i32);
        gl.uniform_1_f32(p.loc(gl, "u_white").as_ref(), e.map_or(1.0, |e| e.pf(N::tonemap_white)));
        gl.uniform_1_f32(p.loc(gl, "u_exposure").as_ref(), e.map_or(1.0, |e| e.pf(N::tonemap_exposure)));
    }

    /// `pass` 0 draws the base; 1 adds the shadowed light `sun` on top.
    unsafe fn draw(&self, d: &Draw, f: &Frame, lights: &[Light], pass: i32, sun: Option<usize>) {
        let gl = &self.gl;
        let custom = self.shader_of(d);
        let std = d.mat.as_ref().filter(|m| m.is(N::BaseMaterial3D));
        if d.mat.is_some() && custom.is_none() && std.is_none() {
            return;
        }
        let p = custom.clone().unwrap_or_else(|| self.standard.clone());
        let mut m = p.modes;
        let sp = d.sprite.as_ref().map(|s| &s.node);
        if let Some(s) = std {
            let shading = s.pi(N::shading_mode);
            m = shader::Modes {
                unshaded: shading == 0,
                cull: s.pi(N::cull_mode) as u8,
                blend: s.pi(N::blend_mode) as u8,
                depth_draw: s.pi(N::depth_draw_mode) as u8,
                depth_test: !s.pb(N::no_depth_test),
                diffuse: s.pi(N::diffuse_mode) as i32,
                specular: s.pi(N::specular_mode) as i32,
                shadows: true,
                ..Default::default()
            };
        } else if let (Some(s), None) = (sp, &custom) {
            m = shader::Modes {
                unshaded: !s.pb(N::shaded),
                cull: if s.pb(N::double_sided) { 2 } else { 0 },
                depth_test: !s.pb(N::no_depth_test),
                ..Default::default()
            };
        }
        if f.depth_only && !m.shadows {
            return;
        }
        if pass == 1 && m.unshaded {
            return;
        }
        let clear = self.transparent(d);
        if f.depth_only && clear {
            return;
        }

        gl.use_program(Some(p.id));
        let l = |n| p.loc(gl, n);
        match m.cull {
            2 => gl.disable(glow::CULL_FACE),
            c => {
                gl.enable(glow::CULL_FACE);
                let flip = (d.xf.basis.determinant() < 0.0) != f.depth_only;
                gl.cull_face(if (c == 1) != flip { glow::FRONT } else { glow::BACK });
            }
        }
        if f.depth_only {
            gl.disable(glow::BLEND);
        } else if pass == 1 {
            gl.enable(glow::BLEND);
            gl.blend_func_separate(if clear { glow::SRC_ALPHA } else { glow::ONE }, glow::ONE, glow::ZERO, glow::ONE);
        } else if clear {
            gl.enable(glow::BLEND);
            match m.blend {
                1 => gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE, glow::SRC_ALPHA, glow::ONE),
                3 => gl.blend_func(glow::DST_COLOR, glow::ZERO),
                _ => gl.blend_func_separate(
                    glow::SRC_ALPHA,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                ),
            }
        } else {
            gl.disable(glow::BLEND);
        }
        if m.depth_test {
            gl.enable(glow::DEPTH_TEST);
        } else {
            gl.disable(glow::DEPTH_TEST);
        }
        gl.depth_mask(
            pass == 0
                && match m.depth_draw {
                    1 => true,
                    2 => false,
                    _ => !clear,
                },
        );
        match m.stencil.filter(|_| pass == 0 && !f.depth_only) {
            Some((read, write, ne, r)) => {
                gl.enable(glow::STENCIL_TEST);
                gl.stencil_func(if read && ne { glow::NOTEQUAL } else { glow::ALWAYS }, r, 0xFF);
                gl.stencil_op(glow::KEEP, glow::KEEP, if write { glow::REPLACE } else { glow::KEEP });
                gl.stencil_mask(0xFF);
            }
            None => gl.disable(glow::STENCIL_TEST),
        }
        gl.uniform_1_f32(l("TIME").as_ref(), tree().time.get() as f32);
        gl.uniform_2_f32(l("u_view_size").as_ref(), f.size.0, f.size.1);
        for (n, v) in [
            ("u_model", d.xf.to_gl()),
            ("u_view", f.view.to_gl()),
            ("u_inv_view", f.inv.to_gl()),
            ("u_proj", f.proj.0),
            ("u_shadow", f.shadow.0),
        ] {
            gl.uniform_matrix_4_f32_slice(l(n).as_ref(), false, &v);
        }
        if let Some(u) = l("u_inv_proj") {
            gl.uniform_matrix_4_f32_slice(Some(&u), false, &f.proj.inverse().0);
        }
        gl.uniform_1_i32(l("u_inst").as_ref(), matches!(d.shape, Shape::Many(..)) as i32);
        gl.uniform_1_i32(
            l("u_billboard").as_ref(),
            if custom.is_some() {
                0
            } else {
                std.map(|s| s.pi(N::billboard_mode)).or(sp.map(|s| s.pi(N::billboard))).unwrap_or(0)
            } as i32,
        );
        let per_vertex = std.filter(|s| s.pi(N::shading_mode) == 2);
        gl.uniform_1_i32(l("u_vertex_lit").as_ref(), per_vertex.is_some() as i32);
        gl.uniform_1_f32(l("u_vertex_rough").as_ref(), per_vertex.map_or(1.0, |s| s.pf(N::roughness)));
        gl.uniform_1_f32(l("u_grow").as_ref(), std.filter(|s| s.pb(N::grow)).map_or(0.0, |s| s.pf(N::grow_amount)));
        gl.uniform_4_f32(l("u_tint").as_ref(), d.tint.r, d.tint.g, d.tint.b, d.tint.a);
        for (n, v) in [
            ("u_unshaded", m.unshaded as i32),
            ("u_depth_only", f.depth_only as i32),
            ("u_opaque", !clear as i32),
            ("u_diffuse", m.diffuse),
            ("u_specular", m.specular),
            ("u_pass", pass),
        ] {
            gl.uniform_1_i32(l(n).as_ref(), v);
        }
        self.tone(&p, f.env.as_ref());
        if !m.unshaded && !f.depth_only {
            self.lights(&p, d, f, lights, pass, sun);
        }
        self.fog(&p, f, &custom);
        match (&custom, &d.mat) {
            (Some(p), Some(m)) => self.params(p, m, 0),
            _ => self.standard_params(&p, std, d),
        }

        gl.vertex_attrib_4_f32(3, 1.0, 1.0, 1.0, 1.0);
        gl.vertex_attrib_3_f32(1, 0.0, 0.0, 1.0);
        gl.vertex_attrib_4_f32(2, 1.0, 0.0, 0.0, 1.0);
        gl.vertex_attrib_2_f32(5, 0.0, 0.0);
        match d.shape {
            Shape::Mesh(v, n, lines) => {
                gl.vertex_attrib_2_f32(4, 0.0, 0.0);
                gl.bind_vertex_array(Some(v));
                gl.draw_elements(if lines { glow::LINES } else { glow::TRIANGLES }, n, glow::UNSIGNED_INT, 0);
            }
            Shape::Many(v, n, k) => {
                gl.bind_vertex_array(Some(v));
                gl.draw_elements_instanced(glow::TRIANGLES, n, glow::UNSIGNED_INT, 0, k);
            }
            Shape::Quad([x0, y0, x1, y1, u0, v0, u1, v1]) => {
                let q: [f32; 20] = [x0, y1, 0.0, u0, v0, x1, y1, 0.0, u1, v0, x0, y0, 0.0, u0, v1, x1, y0, 0.0, u1, v1];
                gl.bind_vertex_array(Some(self.scene.quad));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.scene.quad_buf));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(&q), glow::STREAM_DRAW);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
        }
    }
    unsafe fn fog(&self, p: &Program, f: &Frame, custom: &Option<Rc<Program>>) {
        let gl = &self.gl;
        let on = f.env.as_ref().filter(|e| e.pb(N::fog_enabled) && !custom.as_ref().is_some_and(|c| c.modes.unshaded));
        gl.uniform_1_i32(p.loc(gl, "u_fog_on").as_ref(), on.is_some() as i32);
        if let Some(e) = on {
            let c = e.p(N::fog_light_color).color().to_linear();
            let k = e.pf(N::fog_light_energy);
            gl.uniform_4_f32(p.loc(gl, "u_fog").as_ref(), c.r * k, c.g * k, c.b * k, e.pf(N::fog_density));
            gl.uniform_4_f32(
                p.loc(gl, "u_fog_depth").as_ref(),
                e.pf(N::fog_depth_begin),
                e.pf(N::fog_depth_end),
                e.pf(N::fog_depth_curve),
                (e.pi(N::fog_mode) == 1) as i32 as f32,
            );
        }
        let a = f.env.as_ref().map_or([0.0; 3], |e| {
            let src = e.pi(N::ambient_light_source);
            if src == 2 || (src == 0 && e.pi(N::background_mode) == 1) {
                let c =
                    if src == 2 { e.p(N::ambient_light_color) } else { e.p(N::background_color) }.color().to_linear();
                let k = e.pf(N::ambient_light_energy);
                [c.r * k, c.g * k, c.b * k]
            } else {
                [0.0; 3]
            }
        });
        gl.uniform_4_f32(p.loc(gl, "u_ambient").as_ref(), a[0], a[1], a[2], 1.0);
    }
    unsafe fn standard_params(&self, p: &Program, s: Option<&Obj>, d: &Draw) {
        let gl = &self.gl;
        let u = |n: &str| p.uniforms.get(n).map(|u| u.loc);
        let f = |n: &str, v: f32| gl.uniform_1_f32(u(n).as_ref(), v);
        let i = |n: &str, v: bool| gl.uniform_1_i32(u(n).as_ref(), v as i32);
        let sp = d.sprite.as_ref();
        let c = s.map_or(Color::WHITE, |s| s.p(N::albedo_color).color());
        gl.uniform_4_f32(u("m_albedo").as_ref(), c.r, c.g, c.b, c.a);
        let pf = |n, x: f32| s.map_or(x, |s| s.pf(n));
        i("m_vcol", sp.is_some() || s.is_some_and(|s| s.pb(N::vertex_color_use_as_albedo)));
        f("m_metal", pf(N::metallic, 0.0));
        f("m_rough", pf(N::roughness, 1.0));
        f("m_spec", pf(N::metallic_specular, 0.5));
        i("m_emit_on", s.is_some_and(|s| s.pb(N::emission_enabled)));
        i("m_emit_mul", s.is_some_and(|s| s.pi(N::emission_operator) == 1));
        let e = s.map_or(Color::default(), |s| s.p(N::emission).color());
        gl.uniform_3_f32(u("m_emit").as_ref(), e.r, e.g, e.b);
        f("m_emit_energy", pf(N::emission_energy_multiplier, 1.0));
        let nmap = s.filter(|s| s.pb(N::normal_enabled)).and_then(|s| s.po(N::normal_texture));
        i("m_normal_on", nmap.is_some());
        f("m_normal_scale", pf(N::normal_scale, 1.0));
        let v3 = |n, x: f32| s.map_or(Vector3::splat(x), |s| s.p(n).vec3());
        let (a, b) = (v3(N::uv1_scale, 1.0), v3(N::uv1_offset, 0.0));
        gl.uniform_3_f32(u("m_uv_scale").as_ref(), a.x, a.y, a.z);
        gl.uniform_3_f32(u("m_uv_offset").as_ref(), b.x, b.y, b.z);
        i("m_tri", s.is_some_and(|s| s.pb(N::uv1_triplanar)));
        i("m_tri_world", s.is_some_and(|s| s.pb(N::uv1_world_triplanar)));
        f("m_tri_sharp", pf(N::uv1_triplanar_sharpness, 1.0));
        f(
            "m_scissor",
            match (s, sp) {
                (Some(s), _) => {
                    if s.pi(N::transparency) == 2 {
                        s.pf(N::alpha_scissor_threshold)
                    } else {
                        -1.0
                    }
                }
                (None, Some(q)) => match q.node.pi(N::alpha_cut) {
                    0 => -1.0,
                    1 => q.node.pf(N::alpha_scissor_threshold),
                    _ => 0.5,
                },
                _ => -1.0,
            },
        );
        let ch = |n| s.map_or(0, |s| s.pi(n));
        for (n, k, on) in [
            ("m_metal_ch", ch(N::metallic_texture_channel), s.is_some_and(|s| s.po(N::metallic_texture).is_some())),
            ("m_rough_ch", ch(N::roughness_texture_channel), s.is_some_and(|s| s.po(N::roughness_texture).is_some())),
        ] {
            let v = if !on {
                [1.0, 0.0, 0.0, 0.0]
            } else if k == 4 {
                [0.333333; 4]
            } else {
                std::array::from_fn(|j| (j as i64 == k) as i32 as f32)
            };
            gl.uniform_4_f32(u(n).as_ref(), v[0], v[1], v[2], if k == 4 && on { 0.0 } else { v[3] });
        }
        let filt = s.map(|s| s.pi(N::texture_filter)).or(sp.map(|s| s.node.pi(N::texture_filter))).unwrap_or(3);
        let rep = s.map_or(sp.is_none(), |s| s.pb(N::texture_repeat));
        for (k, q) in p.samplers.iter().enumerate() {
            let t = match q.name.as_str() {
                "t_albedo" => N::albedo_texture,
                "t_metal" => N::metallic_texture,
                "t_rough" => N::roughness_texture,
                "t_emit" => N::emission_texture,
                _ => N::normal_texture,
            };
            let r = match (q.name.as_str(), sp) {
                ("t_albedo", Some(x)) if s.is_none() => Some((x.tex, x.mips)),
                _ => s.and_then(|s| s.po(t)).map(|t| self.texture(&t)),
            };
            let (tex, mips) = r.unwrap_or((if t == N::emission_texture { self.black } else { self.white }, false));
            let glyph = sp.is_some_and(|x| x.glyphs);
            self.bind(k as u32, tex, self.sampler(filt & 1 == 1 || glyph, filt >= 2 && mips, rep));
            gl.uniform_1_i32(q.loc.as_ref(), k as i32);
        }
    }
    /// Chooses an object's lights as the engine does: the best few of each kind, ranked by distance over
    /// range times energy. The choice stands until a different set of lights overlaps the object.
    fn pick(&self, o: &Obj, bb: Aabb, lights: &[Light]) -> Rc<Vec<u64>> {
        let layers = o.pi(N::layers);
        let near: Vec<&Light> =
            lights.iter().filter(|l| l.kind != 0 && l.mask & layers != 0 && l.bb.intersects(bb)).collect();
        let mut picks = self.scene.picks.borrow_mut();
        let frame = self.frame.get();
        if let Some(p) = picks.get_mut(&o.id) {
            if p.near.len() == near.len() && p.near.iter().zip(&near).all(|(a, b)| *a == b.id) {
                p.frame = frame;
                return p.used.clone();
            }
        }
        let c = bb.center();
        let mut used = vec![];
        for kind in [1, 2] {
            let score = |l: &Light| c.distance_to(l.bb.center()) / l.weight.max(0.01);
            let mut s: Vec<(f32, u64)> = near.iter().filter(|l| l.kind == kind).map(|l| (score(l), l.id)).collect();
            if s.len() > shader::LIGHTS {
                s.sort_by(|a, b| a.0.total_cmp(&b.0));
                if std::env::var_os("PC_VERBOSE").is_some() {
                    eprintln!("lights {} {} of {}: {:?}", o.n().name.borrow(), kind, s.len(), &s[6..s.len().min(11)]);
                }
                s.truncate(shader::LIGHTS);
            }
            used.extend(s.into_iter().map(|l| l.1));
        }
        let used = Rc::new(used);
        picks.insert(o.id, Pick { near: near.iter().map(|l| l.id).collect(), used: used.clone(), frame });
        used
    }
    unsafe fn lights(&self, p: &Program, d: &Draw, f: &Frame, lights: &[Light], pass: i32, sun: Option<usize>) {
        let gl = &self.gl;
        let l = |n| p.loc(gl, n);
        if pass == 1 {
            let s = &lights[sun.unwrap()];
            let v = f.view.basis.xform(s.dir);
            gl.uniform_4_f32(l("u_dir_dir").as_ref(), v.x, v.y, v.z, 0.0);
            gl.uniform_4_f32(l("u_dir_col").as_ref(), s.col.x, s.col.y, s.col.z, s.spec);
            gl.uniform_1_f32(l("u_shadow_opacity").as_ref(), s.shadow.unwrap_or(1.0));
            self.bind(14, self.scene.shadow.1, self.sampler(false, false, false));
            gl.uniform_1_i32(l("u_shadow_map").as_ref(), 14);
            return;
        }
        gl.uniform_1_i32(l("u_shadow_map").as_ref(), 14);
        let lit = d.lit.as_deref().map_or(&[][..], |l| l);
        for (kind, names) in [
            (1u8, ["u_omni_n", "u_omni_pos", "u_omni_col", "u_omni_ext"]),
            (2, ["u_spot_n", "u_spot_pos", "u_spot_col", "u_spot_ext"]),
        ] {
            let s: Vec<&Light> = lights.iter().filter(|x| x.kind == kind && x.on && lit.contains(&x.id)).collect();
            gl.uniform_1_i32(l(names[0]).as_ref(), s.len() as i32);
            if s.is_empty() {
                continue;
            }
            let (mut a, mut b, mut e, mut g) = (vec![], vec![], vec![], vec![]);
            for x in &s {
                let v = f.view.xform(x.pos);
                a.extend([v.x, v.y, v.z, 1.0 / x.range]);
                b.extend([x.col.x, x.col.y, x.col.z, x.spec]);
                e.extend([x.att, x.cone_att]);
                let q = f.view.basis.xform(x.dir);
                g.extend([q.x, q.y, q.z, x.cone]);
            }
            gl.uniform_4_f32_slice(l(names[1]).as_ref(), &a);
            gl.uniform_4_f32_slice(l(names[2]).as_ref(), &b);
            gl.uniform_2_f32_slice(l(names[3]).as_ref(), &e);
            if kind == 2 {
                gl.uniform_4_f32_slice(l("u_spot_dir").as_ref(), &g);
            }
        }
        let (mut a, mut b) = (vec![], vec![]);
        for (i, x) in lights.iter().enumerate() {
            if x.kind == 0 && Some(i) != sun && a.len() < 16 {
                let v = f.view.basis.xform(x.dir);
                a.extend([v.x, v.y, v.z, 0.0]);
                b.extend([x.col.x, x.col.y, x.col.z, x.spec]);
            }
        }
        gl.uniform_1_i32(l("u_dir_n").as_ref(), a.len() as i32 / 4);
        if !a.is_empty() {
            gl.uniform_4_f32_slice(l("u_dir_dir").as_ref(), &a);
            gl.uniform_4_f32_slice(l("u_dir_col").as_ref(), &b);
        }
    }
}
struct Frame {
    view: Transform3D,
    inv: Transform3D,
    proj: Mat4,
    size: (f32, f32),
    shadow: Mat4,
    env: Option<Obj>,
    depth_only: bool,
}

fn light(o: &Obj, cam: &Transform3D, layers: i64) -> Light {
    let t = gx(o);
    let mut e = o.pf(N::light_energy) * std::f32::consts::PI * if o.pb(N::light_negative) { -1.0 } else { 1.0 };
    let (kind, range, att, cone, cone_att) = match o.class.name {
        N::OmniLight3D => (1, o.pf(N::omni_range), o.pf(N::omni_attenuation), 0.0, 0.0),
        N::SpotLight3D => (
            2,
            o.pf(N::spot_range),
            o.pf(N::spot_attenuation),
            o.pf(N::spot_angle).to_radians().cos(),
            1.0 / o.pf(N::spot_angle_attenuation).max(1e-4),
        ),
        _ => (0, 1.0, 1.0, 0.0, 0.0),
    };
    let mut on = o.pi(N::layers) & layers != 0;
    if kind != 0 && o.pb(N::distance_fade_enabled) {
        let (d, b, l) = (cam.origin.distance_to(t.origin), o.pf(N::distance_fade_begin), o.pf(N::distance_fade_length));
        if d > b {
            on &= d <= b + l;
            let x = 1.0 - (d - b) / l;
            e *= x * x * (3.0 - 2.0 * x);
        }
    }
    let c = o.p(N::light_color).color().to_linear();
    let z = t.basis.col(2).normalized();
    let reach = if kind == 2 && o.pf(N::spot_angle) <= 90.0 {
        let w = o.pf(N::spot_angle).to_radians().sin() * range;
        Aabb { position: Vector3::new(-w, -w, -range), size: Vector3::new(w * 2.0, w * 2.0, range) }
    } else {
        Aabb { position: Vector3::splat(-range), size: Vector3::splat(range * 2.0) }
    };
    Light {
        kind,
        pos: t.origin,
        dir: if kind == 0 { z } else { -z },
        col: Vector3::new(c.r, c.g, c.b) * e,
        range,
        att,
        spec: o.pf(N::light_specular) * if kind == 0 { 1.0 } else { 2.0 },
        cone,
        cone_att,
        shadow: (kind == 0 && o.pb(N::shadow_enabled)).then(|| o.pf(N::shadow_opacity)),
        id: o.id,
        bb: t.xform_aabb(reach),
        weight: range * o.pf(N::light_energy),
        mask: o.pi(N::light_cull_mask),
        on,
    }
}

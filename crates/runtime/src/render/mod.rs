//! OpenGL 3.3 renderer. Everything is drawn into off-screen targets with row 0 at the top.
pub mod draw2d;
mod scene3d;
pub mod shader;

use crate::image::{Fmt, Img, Tex as FileTex};
use crate::names::{name, N};
use crate::object::Obj;
use crate::scene::{root, tree};
use crate::variant::*;
use crate::{err, font, menu, texture};
use draw2d::{Mask, Tex, V2};
use glow::HasContext;
use rustc_hash::FxHashMap;
use shader::{Program, Val};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

type Texture = glow::Texture;
/// Uploads use a unit no shader reads, so they never replace a texture that is already bound for the current draw.
const SPARE: u32 = glow::TEXTURE0 + 15;
struct Target {
    fbo: glow::Framebuffer,
    color: Texture,
    depth: glow::Renderbuffer,
    w: i32,
    h: i32,
    opaque: bool,
}
struct Cached {
    tex: Texture,
    version: u32,
    mips: bool,
    used: u64,
}

pub struct Renderer {
    pub gl: glow::Context,
    targets: RefCell<FxHashMap<u64, Target>>,
    textures: RefCell<FxHashMap<u64, Cached>>,
    glyphs: RefCell<Vec<(Texture, u32)>>,
    videos: RefCell<FxHashMap<u64, (Texture, u32, (usize, usize))>>,
    programs: RefCell<FxHashMap<(u64, u32), Option<Rc<Program>>>>,
    samplers: [glow::Sampler; 8],
    white: Texture,
    black: Texture,
    plain: Rc<Program>,
    standard: Rc<Program>,
    depth: Rc<Program>,
    /// Samples the shadow map: compares, then blends the four nearest results.
    compare: glow::Sampler,
    vao2: glow::VertexArray,
    vbo2: glow::Buffer,
    copy: RefCell<Option<(Texture, i32, i32, bool)>>,
    mask: RefCell<Option<Target>>,
    frame: Cell<u64>,
    scene: scene3d::Scene,
    pub blit: glow::VertexArray,
    blit_prog: glow::Program,
}
thread_local!(static R: OnceCell<Renderer> = const { OnceCell::new() });

pub fn install(gl: glow::Context) -> Result<(), String> {
    // SAFETY: called once with a current context, which stays current on this thread for the program's lifetime.
    let r = unsafe { Renderer::new(gl)? };
    R.with(|c| c.set(r).map_err(|_| "renderer already installed".to_string()))
}
pub fn with<T>(f: impl FnOnce(&Renderer) -> T) -> Option<T> {
    R.with(|r| r.get().map(f))
}

unsafe fn compile(gl: &glow::Context, code: &str) -> Result<Rc<Program>, String> {
    let s = shader::parse(code);
    let src = match s.kind.as_str() {
        "canvas_item" => shader::canvas(&s),
        "sky" => shader::sky(&s),
        _ => shader::spatial(&s),
    };
    shader::build(gl, &s, src).map(Rc::new)
}
unsafe fn solid(gl: &glow::Context, c: [u8; 4]) -> Result<Texture, String> {
    let t = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        1,
        1,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(Some(&c)),
    );
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
    Ok(t)
}
fn bytes<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: used only with repr(C) vertex data and primitive arrays, which have no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn pixels(opaque: bool) -> (u32, u32) {
    if opaque {
        (glow::RGB10_A2, glow::UNSIGNED_INT_2_10_10_10_REV)
    } else {
        (glow::RGBA8, glow::UNSIGNED_BYTE)
    }
}
/// The game's screen effects that the menu can switch off.
#[derive(Clone, Copy, PartialEq)]
enum Effect {
    None,
    Posterize,
    Vignette,
    Tv,
}
fn effect(shader: &Obj) -> Effect {
    let p = shader.ps(N::resource_path);
    match p.rsplit('/').next() {
        Some("posterize.gdshader") => Effect::Posterize,
        Some("fear_vignette.gdshader") => Effect::Vignette,
        Some("tv_crt.gdshader") => Effect::Tv,
        _ => Effect::None,
    }
}
impl Renderer {
    unsafe fn new(gl: glow::Context) -> Result<Self, String> {
        let samplers: Vec<glow::Sampler> = (0..8)
            .map(|i| {
                let s = gl.create_sampler()?;
                let (lin, mip, rep) = (i & 1 != 0, i & 2 != 0, i & 4 != 0);
                gl.sampler_parameter_i32(
                    s,
                    glow::TEXTURE_MAG_FILTER,
                    if lin { glow::LINEAR } else { glow::NEAREST } as i32,
                );
                gl.sampler_parameter_i32(
                    s,
                    glow::TEXTURE_MIN_FILTER,
                    match (lin, mip) {
                        (true, true) => glow::LINEAR_MIPMAP_LINEAR,
                        (true, false) => glow::LINEAR,
                        (false, true) => glow::NEAREST_MIPMAP_LINEAR,
                        _ => glow::NEAREST,
                    } as i32,
                );
                for a in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.sampler_parameter_i32(s, a, if rep { glow::REPEAT } else { glow::CLAMP_TO_EDGE } as i32);
                }
                Ok(s)
            })
            .collect::<Result<_, String>>()?;
        let compare = gl.create_sampler()?;
        for (k, v) in [
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE),
            (glow::TEXTURE_COMPARE_FUNC, glow::GREATER),
        ] {
            gl.sampler_parameter_i32(compare, k, v as i32);
        }
        let vao2 = gl.create_vertex_array()?;
        let (vbo2, ibo2) = (gl.create_buffer()?, gl.create_buffer()?);
        gl.bind_vertex_array(Some(vao2));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo2));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo2));
        for (i, n, o) in [(0, 2, 0), (1, 2, 8), (2, 4, 16)] {
            gl.enable_vertex_attrib_array(i);
            gl.vertex_attrib_pointer_f32(i, n, glow::FLOAT, false, 32, o);
        }
        let blit_prog = gl.create_program()?;
        for (k, s) in [(glow::VERTEX_SHADER, "#version 330 core\nout vec2 uv; uniform vec4 r; void main() { vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1); uv = p; gl_Position = vec4(mix(r.xy, r.zw, p), 0.0, 1.0); }"), (glow::FRAGMENT_SHADER, "#version 330 core\nin vec2 uv; out vec4 c; uniform sampler2D t; uniform vec4 m; void main() { c = vec4(texture(t, uv * m.xy + m.zw).rgb, 1.0); if (texture(t, uv * m.xy + m.zw).a < 0.5 && m.x == 1.0 && m.w < 0.0) discard; }")] {
            let h = gl.create_shader(k)?;
            gl.shader_source(h, s);
            gl.compile_shader(h);
            if !gl.get_shader_compile_status(h) { return Err(gl.get_shader_info_log(h)); }
            gl.attach_shader(blit_prog, h);
        }
        gl.link_program(blit_prog);
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        Ok(Self {
            white: solid(&gl, [255; 4])?,
            black: solid(&gl, [0, 0, 0, 255])?,
            plain: compile(&gl, shader::PLAIN)?,
            standard: compile(&gl, shader::STANDARD)?,
            depth: Rc::new(shader::build(&gl, &shader::parse("shader_type spatial;"), shader::depth())?),
            scene: scene3d::Scene::new(&gl)?,
            blit: gl.create_vertex_array()?,
            blit_prog,
            targets: Default::default(),
            textures: Default::default(),
            glyphs: Default::default(),
            videos: Default::default(),
            programs: Default::default(),
            samplers: samplers.try_into().unwrap(),
            compare,
            vao2,
            vbo2,
            copy: Default::default(),
            mask: Default::default(),
            frame: Cell::new(0),
            gl,
        })
    }
    /// Opaque targets keep 10 bits per colour, as the engine's do. The posterize filter shows the difference.
    unsafe fn make_target(&self, w: i32, h: i32, opaque: bool) -> Target {
        let gl = &self.gl;
        let format = pixels(opaque);
        let (color, depth, fbo) =
            (gl.create_texture().unwrap(), gl.create_renderbuffer().unwrap(), gl.create_framebuffer().unwrap());
        gl.bind_texture(glow::TEXTURE_2D, Some(color));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            format.0 as i32,
            w,
            h,
            0,
            glow::RGBA,
            format.1,
            glow::PixelUnpackData::Slice(None),
        );
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, w, h);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(color), 0);
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_STENCIL_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
        Target { fbo, color, depth, w, h, opaque }
    }
    unsafe fn drop_target(&self, t: Target) {
        self.gl.delete_framebuffer(t.fbo);
        self.gl.delete_texture(t.color);
        self.gl.delete_renderbuffer(t.depth);
    }
    fn sampler(&self, linear: bool, mips: bool, repeat: bool) -> glow::Sampler {
        self.samplers[linear as usize | (mips as usize) << 1 | (repeat as usize) << 2]
    }

    // Textures

    unsafe fn upload(&self, i: &Img) -> (Texture, bool) {
        let gl = &self.gl;
        gl.active_texture(SPARE);
        let t = gl.create_texture().unwrap();
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        let (mut w, mut h) = (i.w as i32, i.h as i32);
        for (n, l) in i.levels.iter().enumerate() {
            match i.fmt {
                Fmt::Rgba8 => gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    n as i32,
                    glow::RGBA8 as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(l)),
                ),
                f => {
                    let k = match f {
                        Fmt::Dxt1 => glow::COMPRESSED_RGBA_S3TC_DXT1_EXT,
                        Fmt::Dxt5 => glow::COMPRESSED_RGBA_S3TC_DXT5_EXT,
                        _ => glow::COMPRESSED_RG_RGTC2,
                    };
                    gl.compressed_tex_image_2d(glow::TEXTURE_2D, n as i32, k as i32, w, h, 0, l.len() as i32, l);
                }
            }
            (w, h) = ((w >> 1).max(1), (h >> 1).max(1));
        }
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, i.levels.len() as i32 - 1);
        (t, i.levels.len() > 1)
    }
    /// GPU texture for a texture resource, and whether it has mipmaps.
    unsafe fn texture(&self, o: &Obj) -> (Texture, bool) {
        if o.class.name == N::ViewportTexture {
            return (
                o.po(N::viewport).and_then(|v| self.targets.borrow().get(&v.id).map(|t| t.color)).unwrap_or(self.black),
                false,
            );
        }
        if o.class.name == N::VideoTexture {
            return (o.po(N::player).map_or(self.black, |v| self.video(&v)), false);
        }
        let img = if o.class.name == N::ImageTexture { o.po(N::image) } else { None };
        let version = o.version.get().wrapping_add(img.as_ref().map_or(0, |i| i.version.get().wrapping_mul(7919)));
        if let Some(c) = self.textures.borrow_mut().get_mut(&o.id) {
            if c.version == version {
                c.used = self.frame.get();
                return (c.tex, c.mips);
            }
        }
        self.gl.active_texture(SPARE);
        let i = match o.class.name {
            N::CompressedTexture2D => o.ext::<FileTex>().image().map(|i| self.upload(&i)),
            _ => texture::pixels(o).map(|i| self.upload(&i)),
        };
        let (tex, mips) = i.unwrap_or_else(|| (solid(&self.gl, [255; 4]).unwrap(), false));
        if let Some(old) =
            self.textures.borrow_mut().insert(o.id, Cached { tex, version, mips, used: self.frame.get() })
        {
            self.gl.delete_texture(old.tex);
        }
        (tex, mips)
    }
    unsafe fn video(&self, o: &Obj) -> Texture {
        let gl = &self.gl;
        let v = o.ext::<crate::video::Video>();
        let mut m = self.videos.borrow_mut();
        let size = v.size.get();
        gl.active_texture(SPARE);
        let e = m.entry(o.id).or_insert_with(|| (solid(gl, [0, 0, 0, 255]).unwrap(), 0, (0, 0)));
        if e.1 != v.version.get() {
            if let Some(f) = &*v.frame.borrow() {
                gl.bind_texture(glow::TEXTURE_2D, Some(e.0));
                let d = glow::PixelUnpackData::Slice(Some(f));
                if e.2 == size {
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        size.0 as i32,
                        size.1 as i32,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        d,
                    );
                } else {
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        size.0 as i32,
                        size.1 as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        d,
                    );
                }
                (e.1, e.2) = (v.version.get(), size);
            }
        }
        e.0
    }
    unsafe fn glyph_page(&self, i: usize) -> Texture {
        let gl = &self.gl;
        let mut g = self.glyphs.borrow_mut();
        gl.active_texture(SPARE);
        while g.len() <= i {
            let t = gl.create_texture().unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::R8 as i32,
                font::PAGE as i32,
                font::PAGE as i32,
                0,
                glow::RED,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            for (k, v) in [
                (glow::TEXTURE_SWIZZLE_R, glow::ONE),
                (glow::TEXTURE_SWIZZLE_G, glow::ONE),
                (glow::TEXTURE_SWIZZLE_B, glow::ONE),
                (glow::TEXTURE_SWIZZLE_A, glow::RED),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
            g.push((t, u32::MAX));
        }
        font::with_page(i, |p| {
            if p.version != g[i].1 {
                gl.bind_texture(glow::TEXTURE_2D, Some(g[i].0));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    font::PAGE as i32,
                    font::PAGE as i32,
                    glow::RED,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&p.px)),
                );
                g[i].1 = p.version;
            }
        });
        g[i].0
    }
    unsafe fn bind(&self, unit: u32, t: Texture, s: glow::Sampler) {
        self.gl.active_texture(glow::TEXTURE0 + unit);
        self.gl.bind_texture(glow::TEXTURE_2D, Some(t));
        self.gl.bind_sampler(unit, Some(s));
    }

    // Shaders

    fn program(&self, sh: &Obj) -> Option<Rc<Program>> {
        let k = (sh.id, sh.version.get());
        if let Some(p) = self.programs.borrow().get(&k) {
            return p.clone();
        }
        // SAFETY: the context is current on this thread.
        let p = unsafe { compile(&self.gl, &sh.ps(N::code)) }
            .map_err(|e| err(&format!("shader {}: {e}", sh.ps(N::resource_path))))
            .ok();
        self.programs.borrow_mut().insert(k, p.clone());
        p
    }
    /// Sends a shader material's parameters. Texture units start at `unit`.
    unsafe fn params(&self, p: &Program, m: &Obj, mut unit: u32) {
        let gl = &self.gl;
        for (n, u) in &p.uniforms {
            let v = m.stored(name(&format!("shader_parameter/{n}"))).filter(|v| !v.is_nil());
            let l = Some(&u.loc);
            match (&u.default, v) {
                (Val::I(d), v) => {
                    let i = v.map_or(*d, |v| v.int() as i32);
                    if u.ty == "uint" {
                        gl.uniform_1_u32(l, i as u32)
                    } else {
                        gl.uniform_1_i32(l, i)
                    }
                }
                (Val::F(d), v) => {
                    let f: Vec<f32> = match v {
                        None => d.clone(),
                        Some(Variant::Vector2(v)) => vec![v.x, v.y],
                        Some(Variant::Vector3(v)) => vec![v.x, v.y, v.z],
                        Some(Variant::Vector4(v)) => vec![v.x, v.y, v.z, v.w],
                        Some(Variant::Color(c)) => c.arr().to_vec(),
                        Some(v) => vec![v.f32()],
                    };
                    match (u.ty.as_str(), f.len()) {
                        ("float", _) => gl.uniform_1_f32(l, f[0]),
                        ("vec2", 2..) => gl.uniform_2_f32(l, f[0], f[1]),
                        ("vec3", 3..) => gl.uniform_3_f32(l, f[0], f[1], f[2]),
                        ("vec4", 4) => gl.uniform_4_f32(l, f[0], f[1], f[2], f[3]),
                        _ => {}
                    }
                }
            }
        }
        let mut bound = vec![];
        for s in &p.samplers {
            let (t, mips) = match s.special {
                1 => (self.copy.borrow().map_or(self.black, |c| c.0), false),
                2 => (self.white, false),
                _ => m
                    .stored(name(&format!("shader_parameter/{}", s.name)))
                    .and_then(|v| v.obj().cloned())
                    .map_or((self.white, false), |t| self.texture(&t)),
            };
            bound.push((t, self.sampler(s.linear, s.mips && mips, s.repeat)));
        }
        for (s, (t, _)) in p.samplers.iter().zip(&bound) {
            // The engine keeps filtering on the texture, so the last sampler of a shared texture decides.
            let last = bound.iter().rev().find(|b| b.0 == *t).unwrap().1;
            self.bind(unit, *t, last);
            gl.uniform_1_i32(s.loc.as_ref(), unit as i32);
            unit += 1;
        }
    }
    unsafe fn copy_screen(&self, t: &Target) {
        let gl = &self.gl;
        let format = pixels(t.opaque);
        gl.active_texture(SPARE);
        let mut c = self.copy.borrow_mut();
        if c.is_none_or(|c| (c.1, c.2, c.3) != (t.w, t.h, t.opaque)) {
            if let Some(c) = c.take() {
                gl.delete_texture(c.0);
            }
            let x = gl.create_texture().unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(x));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                format.0 as i32,
                t.w,
                t.h,
                0,
                glow::RGBA,
                format.1,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
            *c = Some((x, t.w, t.h, t.opaque));
        }
        gl.bind_texture(glow::TEXTURE_2D, c.map(|c| c.0));
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t.fbo));
        gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, t.w, t.h);
    }

    // Frames

    /// Draws every active viewport, children before the viewports that show them.
    pub fn frame(&self) {
        self.frame.set(self.frame.get() + 1);
        let views: Vec<Obj> = tree().nodes().iter().filter(|n| n.alive() && n.is(N::SubViewport)).cloned().collect();
        // SAFETY: the context is current on this thread for the program's lifetime.
        unsafe {
            for v in views.iter().rev() {
                let shown = v.n().parent().is_none_or(|p| !p.class.canvas || crate::canvas::visible(&p));
                let on = match v.pi(N::render_target_update_mode) {
                    0 => false,
                    1 => {
                        v.put(N::render_target_update_mode, Variant::Int(0));
                        true
                    }
                    2 | 3 => shown,
                    _ => true,
                };
                if on {
                    self.viewport(v);
                }
            }
            self.viewport(&root());
            if self.frame.get() % 600 == 0 {
                self.purge();
            }
            let e = self.gl.get_error();
            if e != glow::NO_ERROR {
                err(&format!("OpenGL error 0x{e:x}"));
            }
        }
    }
    unsafe fn purge(&self) {
        let f = self.frame.get();
        self.textures.borrow_mut().retain(|_, c| {
            let k = c.used + 1800 > f;
            if !k {
                self.gl.delete_texture(c.tex);
            }
            k
        });
        let live: rustc_hash::FxHashSet<u64> = tree().nodes().iter().map(|n| n.id).collect();
        let gone: Vec<u64> = self.targets.borrow().keys().filter(|k| !live.contains(k)).copied().collect();
        for g in gone {
            if let Some(t) = self.targets.borrow_mut().remove(&g) {
                self.drop_target(t);
            }
        }
        self.videos.borrow_mut().retain(|k, v| {
            let on = live.contains(k);
            if !on {
                self.gl.delete_texture(v.0);
            }
            on
        });
        self.scene.purge(&self.gl, f);
    }
    unsafe fn viewport(&self, v: &Obj) {
        let gl = &self.gl;
        let s = crate::camera::viewport_size(v);
        let k = menu::scale();
        let (w, h) = ((s.x.max(2.0) * k).round() as i32, (s.y.max(2.0) * k).round() as i32);
        let opaque = !v.pb(N::transparent_bg);
        if self.targets.borrow().get(&v.id).is_none_or(|t| (t.w, t.h, t.opaque) != (w, h, opaque)) {
            let t = self.make_target(w, h, opaque);
            if let Some(o) = self.targets.borrow_mut().insert(v.id, t) {
                self.drop_target(o);
            }
        }
        let m = self.targets.borrow();
        let t = &m[&v.id];
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
        gl.viewport(0, 0, w, h);
        gl.disable(glow::SCISSOR_TEST);
        gl.depth_mask(true);
        gl.stencil_mask(0xFF);
        let a = if v.pb(N::transparent_bg) { 0.0 } else { 1.0 };
        gl.clear_color(0.0, 0.0, 0.0, a);
        gl.clear_depth_f32(0.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        if !v.pb(N::disable_3d) {
            if let Some(c) = crate::camera::current(v) {
                self.world(&c, v, t);
            }
        }
        self.canvas(v, t);
    }
    unsafe fn canvas(&self, v: &Obj, t: &Target) {
        let gl = &self.gl;
        let mut l = draw2d::build(v);
        let (k, opts) = (menu::scale(), menu::opts());
        if k != 1.0 {
            // The picture's size is rounded to whole pixels, so what reaches its edge has to reach the last pixel.
            let (size, full) = (crate::camera::viewport_size(v), [t.w as f32, t.h as f32]);
            for v in &mut l.v {
                for (i, end) in [size.x, size.y].into_iter().enumerate() {
                    v.p[i] = if v.p[i] == end { full[i] } else { v.p[i] * k };
                }
            }
            for r in l.cmds.iter_mut().filter_map(|c| c.clip.as_mut()) {
                *r = Rect2::from(r.position * k, r.size * k);
            }
        }
        if l.cmds.is_empty() {
            return;
        }
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::STENCIL_TEST);
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::FUNC_ADD);
        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.bind_vertex_array(Some(self.vao2));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo2));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes::<V2>(&l.v), glow::STREAM_DRAW);
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, bytes(&l.i), glow::STREAM_DRAW);
        let mut last = Mask::Off;
        for c in &l.cmds {
            let effect = c.mat.as_ref().and_then(|m| m.po(N::shader)).map_or(Effect::None, |s| effect(&s));
            match effect {
                Effect::Posterize if !opts.posterize => continue,
                Effect::Vignette if !opts.vignette => continue,
                Effect::Tv if !opts.crt => continue,
                _ => {}
            }
            let p = c.mat.as_ref().and_then(|m| self.program(&m.po(N::shader)?)).unwrap_or_else(|| self.plain.clone());
            if p.modes.screen {
                self.copy_screen(t);
            }
            if c.mask == Mask::Write {
                if last != Mask::Write {
                    let mut m = self.mask.borrow_mut();
                    if m.as_ref().is_none_or(|m| (m.w, m.h) != (t.w, t.h)) {
                        *m = Some(self.make_target(t.w, t.h, t.opaque));
                    }
                    gl.bind_framebuffer(glow::FRAMEBUFFER, m.as_ref().map(|m| m.fbo));
                    gl.disable(glow::SCISSOR_TEST);
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
            } else if last == Mask::Write {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
            }
            last = c.mask;
            gl.use_program(Some(p.id));
            gl.uniform_1_f32(p.loc(gl, "TIME").as_ref(), tree().time.get() as f32);
            gl.uniform_2_f32(p.loc(gl, "u_view_size").as_ref(), t.w as f32, t.h as f32);
            if let Some(m) = &c.mat {
                self.params(&p, m, 2);
            }
            gl.uniform_1_f32(p.loc(gl, "u_px").as_ref(), if opts.chunky { k } else { 1.0 });
            if effect == Effect::Posterize {
                for (n, u) in &p.uniforms {
                    match n.as_str() {
                        "levels" if opts.levels != menu::Opts::new().levels => {
                            gl.uniform_1_i32(Some(&u.loc), opts.levels)
                        }
                        "dithering" if !opts.dither => gl.uniform_1_i32(Some(&u.loc), 0),
                        _ => {}
                    }
                }
            }
            let tex = match &c.tex {
                Tex::White => self.white,
                Tex::Obj(o) => self.texture(o).0,
                Tex::Glyphs(i) => self.glyph_page(*i),
                Tex::Video(o) => self.video(o),
                Tex::View(o) => self.targets.borrow().get(&o.id).map_or(self.black, |t| t.color),
            };
            self.bind(0, tex, self.sampler(c.linear, false, c.repeat));
            gl.uniform_1_i32(p.loc(gl, "u_tex").as_ref(), 0);
            gl.uniform_1_i32(p.loc(gl, "u_masked").as_ref(), (c.mask == Mask::Test) as i32);
            if c.mask == Mask::Test {
                self.bind(
                    1,
                    self.mask.borrow().as_ref().map_or(self.white, |m| m.color),
                    self.sampler(false, false, false),
                );
                gl.uniform_1_i32(p.loc(gl, "u_mask").as_ref(), 1);
            }
            match c.clip {
                Some(r) => {
                    let (a, b) = (r.position.round(), r.end().round());
                    gl.enable(glow::SCISSOR_TEST);
                    gl.scissor(a.x as i32, a.y as i32, (b.x - a.x).max(0.0) as i32, (b.y - a.y).max(0.0) as i32);
                }
                None => gl.disable(glow::SCISSOR_TEST),
            }
            gl.draw_elements(glow::TRIANGLES, c.count as i32, glow::UNSIGNED_INT, c.first as i32 * 4);
        }
        gl.disable(glow::SCISSOR_TEST);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
    }

    /// A plain progress bar for the first start, before any game data is there to draw with.
    pub fn bar(&self, w: i32, h: i32, done: f32) {
        let gl = &self.gl;
        let (bw, bh) = (w * 6 / 10, (h / 60).max(4));
        let (x, y) = ((w - bw) / 2, (h - bh) / 2);
        // SAFETY: as in `frame`.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            if done <= 0.0 {
                return;
            }
            gl.enable(glow::SCISSOR_TEST);
            for (w, c) in [(bw, 0.15), ((bw as f32 * done) as i32, 0.85)] {
                gl.scissor(x, y, w, bh);
                gl.clear_color(c, c, c, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// The finished window contents, top row first.
    pub fn window_pixels(&self, w: i32, h: i32) -> Vec<u8> {
        let mut px = vec![0; (w * h * 4) as usize];
        // SAFETY: the slice holds exactly w * h RGBA pixels.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gl.read_pixels(0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
        }
        px.chunks_exact((w * 4) as usize).rev().flatten().copied().collect()
    }
    /// Copies the finished frame to the window, with the page's border art around it when it is available.
    pub fn present(&self, w: i32, h: i32, dest: (i32, i32, i32, i32), smooth: bool, border: Option<&(Obj, Obj)>) {
        let gl = &self.gl;
        // SAFETY: as in `frame`.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, w, h);
            gl.disable(glow::BLEND);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.blit_prog));
            gl.bind_vertex_array(Some(self.blit));
            let draw = |t: Texture, s: glow::Sampler, r: (f32, f32, f32, f32), m: [f32; 4]| {
                self.bind(0, t, s);
                let q = |x: f32, y: f32| (x / w as f32 * 2.0 - 1.0, 1.0 - y / h as f32 * 2.0);
                let (a, b) = (q(r.0, r.1), q(r.0 + r.2, r.1 + r.3));
                gl.uniform_1_i32(gl.get_uniform_location(self.blit_prog, "t").as_ref(), 0);
                gl.uniform_4_f32(gl.get_uniform_location(self.blit_prog, "r").as_ref(), a.0, a.1, b.0, b.1);
                gl.uniform_4_f32(gl.get_uniform_location(self.blit_prog, "m").as_ref(), m[0], m[1], m[2], m[3]);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            };
            let d = (dest.0 as f32, dest.1 as f32, dest.2 as f32, dest.3 as f32);
            if let Some((tile, frame)) = border.filter(|_| dest.0 > 0 || dest.1 > 0) {
                let k = (d.3 / 480.0).max(1.0).round();
                let z = 128.0 * k;
                let (t, _) = self.texture(tile);
                draw(
                    t,
                    self.sampler(false, false, true),
                    (0.0, 0.0, w as f32, h as f32),
                    [w as f32 / z, h as f32 / z, 0.5 - w as f32 / 2.0 / z, 0.5 - h as f32 / 2.0 / z],
                );
                // The frame is drawn for the original shape.
                if !smooth && dest.2 * 3 == dest.3 * 4 {
                    let (t, _) = self.texture(frame);
                    let i = 160.0 * d.2 / 640.0;
                    gl.enable(glow::BLEND);
                    draw(
                        t,
                        self.sampler(false, false, false),
                        (d.0 - i, d.1 - i, d.2 + 2.0 * i, d.3 + 2.0 * i),
                        [1.0, 1.0, 0.0, -1e-9],
                    );
                    gl.disable(glow::BLEND);
                }
            }
            if let Some(t) = self.targets.borrow().get(&root().id) {
                draw(t.color, self.sampler(smooth, false, false), d, [1.0, 1.0, 0.0, 0.0]);
            }
        }
    }
    pub fn read(&self, v: &Obj) -> Option<Img> {
        let m = self.targets.borrow();
        let t = m.get(&v.id)?;
        let mut px = vec![0; (t.w * t.h * 4) as usize];
        // SAFETY: the buffer is exactly the size of the framebuffer read into it.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
            self.gl.read_pixels(
                0,
                0,
                t.w,
                t.h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut px)),
            );
        }
        let (w, h) = (t.w as usize, t.h as usize);
        // The game expects its own size back, whatever the picture is rendered at.
        let s = crate::camera::viewport_size(v);
        let (ow, oh) = (s.x.max(2.0) as usize, s.y.max(2.0) as usize);
        if (w, h) != (ow, oh) {
            let at = |x: usize, y: usize| (((y * 2 + 1) * h / (oh * 2)) * w + (x * 2 + 1) * w / (ow * 2)) * 4;
            px = (0..ow * oh).flat_map(|i| at(i % ow, i / ow)..at(i % ow, i / ow) + 4).map(|i| px[i]).collect();
        }
        Some(Img { w: ow, h: oh, fmt: Fmt::Rgba8, levels: vec![px] })
    }
}
pub fn read_viewport(v: &Obj) -> Option<Img> {
    with(|r| r.read(v)).flatten()
}

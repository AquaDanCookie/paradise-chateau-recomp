//! Draws the game with Vulkan. Every viewport is drawn into an off-screen target first.
pub mod draw2d;
pub mod gpu;
mod scene3d;
pub mod shader;

use crate::image::{Fmt, Img, Tex as FileTex};
use crate::names::{name, N};
use crate::object::Obj;
use crate::scene::{root, tree};
use crate::variant::*;
use crate::{err, font, menu, texture};
use draw2d::{Mask, Tex, V2};
use gpu::{Blend, Format, Gpu, Input, Sampler, State, Target, Texture};
use rustc_hash::FxHashMap;
use shader::{Compiled, Program, Val};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

struct Cached {
    tex: Texture,
    version: u32,
    mips: bool,
    used: u64,
}

pub struct Renderer {
    pub gpu: Gpu,
    shaders: Compiled,
    targets: RefCell<FxHashMap<u64, Target>>,
    textures: RefCell<FxHashMap<u64, Cached>>,
    glyphs: RefCell<Vec<(Texture, u32)>>,
    videos: RefCell<FxHashMap<u64, (Texture, u32, (usize, usize))>>,
    programs: RefCell<FxHashMap<(u64, u32), Option<Rc<Program>>>>,
    count: Cell<u32>,
    white: Texture,
    black: Texture,
    plain: Rc<Program>,
    standard: Rc<Program>,
    depth: Rc<Program>,
    blit: Rc<Program>,
    pub menu: Rc<Program>,
    /// What is drawn so far, for the effects that read it, with its size and kind.
    copy: RefCell<Option<(Texture, i32, i32, bool)>>,
    mask: RefCell<Option<Target>>,
    frame: Cell<u64>,
    scene: scene3d::Scene,
    wait: Cell<bool>,
}
thread_local!(static R: OnceCell<Renderer> = const { OnceCell::new() });

pub fn install(gpu: Gpu, shaders: Compiled) -> Result<(), String> {
    let r = Renderer::new(gpu, shaders)?;
    R.with(|c| c.set(r).map_err(|_| "renderer already installed".to_string()))
}
pub fn with<T>(f: impl FnOnce(&Renderer) -> T) -> Option<T> {
    R.with(|r| r.get().map(f))
}

/// Sampler bits, see `gpu::Sampler`.
fn sampler(linear: bool, mips: bool, repeat: bool) -> Sampler {
    linear as u8 | (mips as u8) << 1 | (repeat as u8) << 2
}
fn bytes<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: used only with repr(C) vertex data and primitive arrays, which have no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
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
    fn new(gpu: Gpu, shaders: Compiled) -> Result<Self, String> {
        let made = Cell::new(0);
        let build = |code: &str| {
            made.set(made.get() + 1);
            shader::build(&gpu, code, shaders, made.get()).map(Rc::new)
        };
        let solid = |c: [u8; 4]| gpu.texture(Format::Rgba8, 1, 1, &[&c]);
        Ok(Self {
            white: solid([255; 4]),
            black: solid([0, 0, 0, 255]),
            plain: build(shader::PLAIN)?,
            standard: build(shader::STANDARD)?,
            depth: build("shader_type depth;")?,
            blit: build("shader_type blit;")?,
            menu: build("shader_type menu;")?,
            count: Cell::new(made.get()),
            scene: scene3d::Scene::new(&gpu),
            shaders,
            targets: Default::default(),
            textures: Default::default(),
            glyphs: Default::default(),
            videos: Default::default(),
            programs: Default::default(),
            copy: Default::default(),
            mask: Default::default(),
            frame: Cell::new(0),
            wait: Cell::new(false),
            gpu,
        })
    }

    // Textures

    fn upload(&self, i: &Img) -> (Texture, bool) {
        let f = match i.fmt {
            Fmt::Rgba8 => Format::Rgba8,
            Fmt::Dxt1 => Format::Dxt1,
            Fmt::Dxt5 => Format::Dxt5,
            _ => Format::Rg,
        };
        let l: Vec<&[u8]> = i.levels.iter().map(|l| &l[..]).collect();
        (self.gpu.texture(f, i.w as u32, i.h as u32, &l), i.levels.len() > 1)
    }
    /// GPU texture for a texture resource, and whether it has mipmaps.
    fn texture(&self, o: &Obj) -> (Texture, bool) {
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
        let i = match o.class.name {
            N::CompressedTexture2D => o.ext::<FileTex>().image().map(|i| self.upload(&i)),
            _ => texture::pixels(o).map(|i| self.upload(&i)),
        };
        let (tex, mips) = i.unwrap_or_else(|| (self.gpu.texture(Format::Rgba8, 1, 1, &[&[255; 4]]), false));
        if let Some(old) =
            self.textures.borrow_mut().insert(o.id, Cached { tex, version, mips, used: self.frame.get() })
        {
            self.gpu.drop_texture(old.tex);
        }
        (tex, mips)
    }
    fn video(&self, o: &Obj) -> Texture {
        let v = o.ext::<crate::video::Video>();
        let mut m = self.videos.borrow_mut();
        let size = v.size.get();
        let black = || (self.gpu.texture(Format::Rgba8, 1, 1, &[&[0, 0, 0, 255]]), 0, (0, 0));
        let e = m.entry(o.id).or_insert_with(black);
        if e.1 != v.version.get() {
            if let Some(f) = &*v.frame.borrow() {
                if e.2 == size {
                    self.gpu.update(e.0, f);
                } else {
                    self.gpu.drop_texture(e.0);
                    e.0 = self.gpu.texture(Format::Rgba8, size.0 as u32, size.1 as u32, &[f]);
                }
                (e.1, e.2) = (v.version.get(), size);
            }
        }
        e.0
    }
    fn glyph_page(&self, i: usize) -> Texture {
        let mut g = self.glyphs.borrow_mut();
        let none = vec![0; font::PAGE * font::PAGE];
        while g.len() <= i {
            g.push((self.gpu.texture(Format::Alpha, font::PAGE as u32, font::PAGE as u32, &[&none]), u32::MAX));
        }
        font::with_page(i, |p| {
            if p.version != g[i].1 {
                self.gpu.update(g[i].0, &p.px);
                g[i].1 = p.version;
            }
        });
        g[i].0
    }

    // Shaders

    fn program(&self, sh: &Obj) -> Option<Rc<Program>> {
        let k = (sh.id, sh.version.get());
        if let Some(p) = self.programs.borrow().get(&k) {
            return p.clone();
        }
        self.count.set(self.count.get() + 1);
        let p = shader::build(&self.gpu, &sh.ps(N::code), self.shaders, self.count.get())
            .map(Rc::new)
            .map_err(|e| err(&format!("shader {}: {e}", sh.ps(N::resource_path))))
            .ok();
        self.programs.borrow_mut().insert(k, p.clone());
        p
    }
    /// Sets a shader material's parameters, and adds its textures to `bound`.
    fn params(&self, p: &Program, m: &Obj, bound: &mut Vec<(Texture, Sampler)>) {
        for (n, u) in &p.uniforms {
            let v = m.stored(name(&format!("shader_parameter/{n}"))).filter(|v| !v.is_nil());
            match (&u.default, v) {
                (Val::I(d), v) => p.i(n, v.map_or(*d, |v| v.int() as i32)),
                (Val::F(d), v) => match v {
                    None => p.f(n, d),
                    Some(Variant::Vector2(v)) => p.f(n, &[v.x, v.y]),
                    Some(Variant::Vector3(v)) => p.f(n, &[v.x, v.y, v.z]),
                    Some(Variant::Vector4(v)) => p.f(n, &[v.x, v.y, v.z, v.w]),
                    Some(Variant::Color(c)) => p.f(n, &c.arr()[..d.len()]),
                    Some(v) => p.f(n, &[v.f32()]),
                },
            }
        }
        let first = bound.len();
        for s in &p.samplers {
            let (t, mips) = match s.special {
                1 => (self.copy.borrow().map_or(self.black, |c| c.0), false),
                2 => (self.white, false),
                _ => m
                    .stored(name(&format!("shader_parameter/{}", s.name)))
                    .and_then(|v| v.obj().cloned())
                    .map_or((self.white, false), |t| self.texture(&t)),
            };
            bound.push((t, sampler(s.linear, s.mips && mips, s.repeat)));
        }
        // The engine keeps filtering on the texture, so the last sampler of a shared texture decides.
        let own = &mut bound[first..];
        for i in 0..own.len() {
            own[i].1 = own.iter().rev().find(|b| b.0 == own[i].0).unwrap().1;
        }
    }
    /// Copies what is drawn so far to where a shader can read it.
    fn copy_screen(&self, t: &Target) {
        let mut c = self.copy.borrow_mut();
        let want = (t.w, t.h, t.opaque());
        if c.is_none_or(|c| (c.1, c.2, c.3) != want) {
            if let Some(c) = c.take() {
                self.gpu.drop_texture(c.0);
            }
            *c = Some((self.gpu.copy_space(t.w, t.h, t.opaque()), t.w, t.h, t.opaque()));
        }
        self.gpu.copy(t, c.unwrap().0);
    }

    // Frames

    /// Draws every active viewport, children before the viewports that show them.
    pub fn frame(&self) {
        self.frame.set(self.frame.get() + 1);
        let views: Vec<Obj> = tree().nodes().iter().filter(|n| n.alive() && n.is(N::SubViewport)).cloned().collect();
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
    }
    fn purge(&self) {
        let f = self.frame.get();
        self.textures.borrow_mut().retain(|_, c| {
            let k = c.used + 1800 > f;
            if !k {
                self.gpu.drop_texture(c.tex);
            }
            k
        });
        let live: rustc_hash::FxHashSet<u64> = tree().nodes().iter().map(|n| n.id).collect();
        let gone: Vec<u64> = self.targets.borrow().keys().filter(|k| !live.contains(k)).copied().collect();
        for g in gone {
            if let Some(t) = self.targets.borrow_mut().remove(&g) {
                self.gpu.drop_target(t);
            }
        }
        self.videos.borrow_mut().retain(|k, v| {
            let on = live.contains(k);
            if !on {
                self.gpu.drop_texture(v.0);
            }
            on
        });
        self.scene.purge(&self.gpu, f);
    }
    fn viewport(&self, v: &Obj) {
        let s = crate::camera::viewport_size(v);
        let k = menu::scale();
        let (w, h) = ((s.x.max(2.0) * k).round() as i32, (s.y.max(2.0) * k).round() as i32);
        let opaque = !v.pb(N::transparent_bg);
        if self.targets.borrow().get(&v.id).is_none_or(|t| (t.w, t.h, t.opaque()) != (w, h, opaque)) {
            let t = self.gpu.target(w, h, opaque);
            if let Some(o) = self.targets.borrow_mut().insert(v.id, t) {
                self.gpu.drop_target(o);
            }
        }
        let m = self.targets.borrow();
        let t = &m[&v.id];
        let clear = [0.0, 0.0, 0.0, opaque as i32 as f32];
        match crate::camera::current(v).filter(|_| !v.pb(N::disable_3d)) {
            Some(c) => self.world(&c, v, t, clear),
            None => self.gpu.begin(t, Some(clear)),
        }
        self.canvas(v, t);
        self.gpu.end();
    }
    fn canvas(&self, v: &Obj, t: &Target) {
        let g = &self.gpu;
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
        let (vertices, indices) = (g.stream(&[bytes::<V2>(&l.v)]), g.stream(&[bytes(&l.i)]));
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
                        if let Some(m) = m.take() {
                            g.drop_target(m);
                        }
                        *m = Some(g.target(t.w, t.h, t.opaque()));
                    }
                    g.begin(m.as_ref().unwrap(), Some([0.0; 4]));
                }
            } else if last == Mask::Write {
                g.begin(t, None);
            }
            last = c.mask;
            p.f("TIME", &[tree().time.get() as f32]);
            p.f("u_view_size", &[t.w as f32, t.h as f32]);
            p.f("u_px", &[if opts.chunky { k } else { 1.0 }]);
            let tex = match &c.tex {
                Tex::White => self.white,
                Tex::Obj(o) => self.texture(o).0,
                Tex::Glyphs(i) => self.glyph_page(*i),
                Tex::Video(o) => self.video(o),
                Tex::View(o) => self.targets.borrow().get(&o.id).map_or(self.black, |t| t.color),
            };
            let mask = if c.mask == Mask::Test { self.mask.borrow().as_ref().map(|m| m.color) } else { None };
            let mut bound = vec![
                (tex, sampler(c.linear, false, c.repeat)),
                (mask.unwrap_or(self.white), sampler(false, false, false)),
            ];
            if let Some(m) = &c.mat {
                self.params(&p, m, &mut bound);
            }
            if effect == Effect::Posterize {
                if opts.levels != menu::Opts::new().levels {
                    p.i("levels", opts.levels);
                }
                if !opts.dither {
                    p.i("dithering", 0);
                }
            }
            p.i("u_masked", (c.mask == Mask::Test) as i32);
            g.textures(&bound);
            g.scissor(c.clip.map(|r| {
                let (a, b) = (r.position.round(), r.end().round());
                [a.x as i32, a.y as i32, (b.x - a.x).max(0.0) as i32, (b.y - a.y).max(0.0) as i32]
            }));
            let part = (c.first as u32, c.count as u32, 0);
            g.draw_stream((&p, State::FLAT, &[]), vertices, (indices, false), part);
        }
    }

    /// A plain progress bar for the first start, before any game data is there to draw with.
    pub fn bar(&self, w: i32, h: i32, done: f32) {
        let (bw, bh) = (w * 6 / 10, (h / 60).max(4));
        let (x, y) = ((w - bw) / 2, (h - bh) / 2);
        if self.gpu.begin_window(w, h, self.wait.get()) && done > 0.0 {
            for (w, c) in [(bw, 0.15), ((bw as f32 * done) as i32, 0.85)] {
                self.gpu.fill_color([c, c, c, 1.0], Some([x, y, w, bh]));
            }
        }
    }
    /// Whether to wait for the monitor before showing a picture.
    pub fn set_wait(&self, on: bool) {
        self.wait.set(on);
    }
    /// Draws the finished frame to the window, with the page's border art around it when it is available.
    pub fn present(&self, w: i32, h: i32, dest: (i32, i32, i32, i32), smooth: bool, border: Option<&(Obj, Obj)>) {
        let g = &self.gpu;
        if !g.begin_window(w, h, self.wait.get()) {
            return;
        }
        let draw = |t: Texture, s: Sampler, r: (f32, f32, f32, f32), m: [f32; 4], blend: Blend| {
            let q = |x: f32, y: f32| (x / w as f32 * 2.0 - 1.0, y / h as f32 * 2.0 - 1.0);
            let (a, b) = (q(r.0, r.1), q(r.0 + r.2, r.1 + r.3));
            g.textures(&[(t, s)]);
            let each = [a.0, a.1, b.0, b.1, m[0], m[1], m[2], m[3]];
            g.draw(&self.blit, State { input: Input::None, strip: true, blend, ..State::FLAT }, bytes(&each), 4);
        };
        let d = (dest.0 as f32, dest.1 as f32, dest.2 as f32, dest.3 as f32);
        if let Some((tile, frame)) = border.filter(|_| dest.0 > 0 || dest.1 > 0) {
            let k = (d.3 / 480.0).max(1.0).round();
            let z = 128.0 * k;
            draw(
                self.texture(tile).0,
                sampler(false, false, true),
                (0.0, 0.0, w as f32, h as f32),
                [w as f32 / z, h as f32 / z, 0.5 - w as f32 / 2.0 / z, 0.5 - h as f32 / 2.0 / z],
                Blend::Off,
            );
            // The frame is drawn for the original shape.
            if !smooth && dest.2 * 3 == dest.3 * 4 {
                let i = 160.0 * d.2 / 640.0;
                draw(
                    self.texture(frame).0,
                    sampler(false, false, false),
                    (d.0 - i, d.1 - i, d.2 + 2.0 * i, d.3 + 2.0 * i),
                    [1.0, 1.0, 0.0, -1e-9],
                    Blend::Mix,
                );
            }
        }
        if let Some(t) = self.targets.borrow().get(&root().id) {
            draw(t.color, sampler(smooth, false, false), d, [1.0, 1.0, 0.0, 0.0], Blend::Off);
        }
    }
    pub fn read(&self, v: &Obj) -> Option<Img> {
        let m = self.targets.borrow();
        let t = m.get(&v.id)?;
        let mut px = self.gpu.read(t);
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

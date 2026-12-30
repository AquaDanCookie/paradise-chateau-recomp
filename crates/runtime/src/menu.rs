//! Display settings and the Dear ImGui menu that edits them. Every default matches the original game.
use crate::{err, input, render};
use glow::HasContext;
use imgui::{Condition, DrawCmd, DrawCmdParams, DrawIdx, DrawVert, Key, StyleColor, Ui};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

/// Picture heights on offer. The width follows from the game's 4:3 shape.
const HEIGHTS: [u32; 11] = [240, 480, 600, 768, 960, 1080, 1200, 1440, 1920, 2160, 0];
const CAPS: [u32; 11] = [0, 30, 60, 75, 90, 120, 144, 165, 240, 300, 360];
const WINDOWS: [(u32, u32); 8] =
    [(640, 480), (1280, 720), (1280, 960), (1600, 900), (1600, 1200), (1920, 1080), (1920, 1440), (2560, 1440)];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Opts {
    /// Rendered height in pixels, or 0 to follow the window.
    pub height: u32,
    /// Fill the window instead of scaling in whole steps.
    pub fill: bool,
    pub border: bool,
    pub window: (u32, u32),
    pub vsync: bool,
    /// Frames per second, or 0 for no limit.
    pub cap: u32,
    /// Draw the characters between two game steps when the frame rate is above the game's 60 steps.
    pub smooth: bool,
    pub show_fps: bool,
    pub posterize: bool,
    pub levels: i32,
    pub dither: bool,
    pub vignette: bool,
    pub crt: bool,
    pub shafts: bool,
    pub shadows: bool,
    /// Keep the pattern of the screen effects at its original size when rendering larger.
    pub chunky: bool,
    pub freeze: bool,
    /// The menu has been opened before, so its key needs no more advertising.
    pub known: bool,
}
impl Opts {
    pub const fn new() -> Self {
        Self {
            height: 480,
            fill: false,
            border: true,
            window: (0, 0),
            vsync: true,
            cap: 0,
            smooth: true,
            show_fps: false,
            posterize: true,
            levels: 12,
            dither: true,
            vignette: true,
            crt: true,
            shafts: true,
            shadows: true,
            chunky: true,
            freeze: false,
            known: false,
        }
    }
    /// Changes one setting from its text form. False when there is no such setting or the value makes no sense.
    pub fn set(&mut self, key: &str, v: &str) -> bool {
        let num = |lo: u32, hi: u32| v.parse::<u32>().ok().filter(|n| *n == 0 || (lo..=hi).contains(n));
        let flag = |f: &mut bool| v.parse().map(|b| *f = b).is_ok();
        let put = |to: &mut u32, n: Option<u32>| n.map(|n| *to = n).is_some();
        match key {
            "height" => put(&mut self.height, num(240, 2160)),
            "fill" => flag(&mut self.fill),
            "border" => flag(&mut self.border),
            "window" => v
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .filter(|(w, h)| (320..=16384).contains(w) && (240..=16384).contains(h))
                .map(|s| self.window = s)
                .is_some(),
            "vsync" => flag(&mut self.vsync),
            "fps_cap" => put(&mut self.cap, num(15, 1000)),
            "smooth" => flag(&mut self.smooth),
            "show_fps" => flag(&mut self.show_fps),
            "posterize" => flag(&mut self.posterize),
            "levels" => num(2, 32).filter(|n| *n > 0).map(|n| self.levels = n as i32).is_some(),
            "dither" => flag(&mut self.dither),
            "vignette" => flag(&mut self.vignette),
            "crt" => flag(&mut self.crt),
            "light_shafts" => flag(&mut self.shafts),
            "shadows" => flag(&mut self.shadows),
            "original_pattern_size" => flag(&mut self.chunky),
            "pause_in_menu" => flag(&mut self.freeze),
            "menu_seen" => flag(&mut self.known),
            _ => false,
        }
    }
    fn text(&self) -> String {
        let mut t = String::new();
        let mut put = |k: &str, v: &dyn std::fmt::Display| t += &format!("{k}={v}\n");
        put("height", &self.height);
        put("fill", &self.fill);
        put("border", &self.border);
        if self.window.0 > 0 {
            put("window", &format!("{}x{}", self.window.0, self.window.1));
        }
        put("vsync", &self.vsync);
        put("fps_cap", &self.cap);
        put("smooth", &self.smooth);
        put("show_fps", &self.show_fps);
        put("posterize", &self.posterize);
        put("levels", &self.levels);
        put("dither", &self.dither);
        put("vignette", &self.vignette);
        put("crt", &self.crt);
        put("light_shafts", &self.shafts);
        put("shadows", &self.shadows);
        put("original_pattern_size", &self.chunky);
        put("pause_in_menu", &self.freeze);
        put("menu_seen", &self.known);
        t
    }
}
thread_local! {
    static OPTS: Cell<Opts> = const { Cell::new(Opts::new()) };
    /// Asks an open drop-down list to close.
    static FOLD: Cell<bool> = const { Cell::new(false) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}
pub fn opts() -> Opts {
    OPTS.with(|o| o.get())
}
pub fn set_opts(o: Opts) {
    OPTS.with(|c| c.set(o));
}
/// Rendered pixels per game pixel.
pub fn scale() -> f32 {
    SCALE.with(|s| s.get())
}
/// Works out the render scale. `shown` is the height of the picture in the window.
pub fn rescale(shown: i32) {
    let h = match opts().height {
        0 => shown.clamp(240, 2160) as u32,
        h => h,
    };
    SCALE.with(|s| s.set(h as f32 / 480.0));
}
fn file() -> PathBuf {
    crate::files::user_dir().join("display.cfg")
}
pub fn load() {
    let mut o = Opts::new();
    for l in std::fs::read_to_string(file()).unwrap_or_default().lines() {
        if let Some((k, v)) = l.split_once('=') {
            o.set(k.trim(), v.trim());
        }
    }
    set_opts(o);
}
fn save(to: &Path) {
    let done = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(to, opts().text()));
    if let Err(e) = done {
        err(&format!("cannot save the display settings: {e}"));
    }
}

/// What the main loop has to do after the menu was drawn.
#[derive(Default)]
pub struct Wish {
    pub resize: Option<(u32, u32)>,
}
pub struct Menu {
    ctx: imgui::Context,
    base: imgui::Style,
    zoom: f32,
    gpu: Option<Gpu>,
    open: bool,
    closing: bool,
    saved: Opts,
    since: Instant,
    last: Instant,
}
struct Gpu {
    prog: glow::Program,
    vao: glow::VertexArray,
    bufs: [glow::Buffer; 2],
    font: glow::Texture,
    size: Option<glow::UniformLocation>,
}

impl Menu {
    pub fn new() -> Self {
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.set_log_filename(None);
        ctx.io_mut().config_flags |= imgui::ConfigFlags::NAV_ENABLE_KEYBOARD;
        ctx.io_mut().backend_flags |= imgui::BackendFlags::RENDERER_HAS_VTX_OFFSET;
        ctx.fonts().add_font(&[imgui::FontSource::DefaultFontData { config: None }]);
        let s = ctx.style_mut();
        s.use_dark_colors();
        s.window_border_size = 1.0;
        // The red of the game's icon marks what can be changed; everything else stays dark.
        let red = |k: f32, a: f32| [0.56 * k, 0.235 * k, 0.235 * k, a];
        for (c, v) in [
            (StyleColor::WindowBg, [0.05, 0.045, 0.045, 0.95]),
            (StyleColor::PopupBg, [0.07, 0.06, 0.06, 0.98]),
            (StyleColor::Border, [0.30, 0.25, 0.25, 0.8]),
            (StyleColor::TitleBg, [0.10, 0.08, 0.08, 1.0]),
            (StyleColor::TitleBgActive, red(0.55, 1.0)),
            (StyleColor::FrameBg, [0.16, 0.13, 0.13, 1.0]),
            (StyleColor::FrameBgHovered, [0.24, 0.18, 0.18, 1.0]),
            (StyleColor::FrameBgActive, [0.30, 0.20, 0.20, 1.0]),
            (StyleColor::CheckMark, red(1.6, 1.0)),
            (StyleColor::SliderGrab, red(1.2, 1.0)),
            (StyleColor::SliderGrabActive, red(1.6, 1.0)),
            (StyleColor::Button, red(0.7, 1.0)),
            (StyleColor::ButtonHovered, red(1.0, 1.0)),
            (StyleColor::ButtonActive, red(1.2, 1.0)),
            (StyleColor::Header, red(0.7, 1.0)),
            (StyleColor::HeaderHovered, red(0.9, 1.0)),
            (StyleColor::HeaderActive, red(1.1, 1.0)),
            (StyleColor::NavHighlight, red(1.6, 1.0)),
        ] {
            s[c] = v;
        }
        let base = *ctx.style();
        let now = Instant::now();
        Self { ctx, base, zoom: 0.0, gpu: None, open: false, closing: false, saved: opts(), since: now, last: now }
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    fn list_open(&self) -> bool {
        let any = imgui::sys::ImGuiPopupFlags_AnyPopup as i32;
        // SAFETY: the context lives as long as `self.ctx` and is the only one.
        unsafe { imgui::sys::igIsPopupOpen(std::ptr::null(), any) }
    }
    /// Closes an open drop-down list, or else the menu.
    pub fn escape(&mut self) {
        if self.list_open() {
            FOLD.with(|f| f.set(true));
        } else {
            self.toggle();
        }
    }
    pub fn toggle(&mut self) {
        // A list has to close before its menu does, or it would swallow the first click next time.
        FOLD.with(|f| f.set(self.open && self.list_open()));
        self.closing = self.open;
        self.open = true;
        let mut o = opts();
        o.known = true;
        set_opts(o);
        self.store();
    }
    /// Writes the settings down if they changed since the last time.
    pub fn store(&mut self) {
        if self.saved != opts() && !crate::app::scripted() {
            self.saved = opts();
            save(&file());
        }
    }
    pub fn wants_mouse(&self) -> bool {
        self.open && self.ctx.io().want_capture_mouse
    }
    pub fn wants_keys(&self) -> bool {
        self.open && self.ctx.io().want_capture_keyboard
    }
    pub fn mouse(&mut self, x: f64, y: f64) {
        self.ctx.io_mut().add_mouse_pos_event([x as f32, y as f32]);
    }
    pub fn button(&mut self, i: i64, down: bool) {
        use imgui::MouseButton::*;
        self.ctx.io_mut().add_mouse_button_event(
            match i {
                1 => Left,
                2 => Right,
                _ => Middle,
            },
            down,
        );
    }
    pub fn wheel(&mut self, y: f32) {
        self.ctx.io_mut().add_mouse_wheel_event([0.0, y]);
    }
    pub fn key(&mut self, k: KeyCode, down: bool, text: Option<&str>) {
        let io = self.ctx.io_mut();
        let k = match k {
            KeyCode::Tab => Key::Tab,
            KeyCode::ArrowLeft => Key::LeftArrow,
            KeyCode::ArrowRight => Key::RightArrow,
            KeyCode::ArrowUp => Key::UpArrow,
            KeyCode::ArrowDown => Key::DownArrow,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Home => Key::Home,
            KeyCode::End => Key::End,
            KeyCode::Backspace => Key::Backspace,
            KeyCode::Delete => Key::Delete,
            KeyCode::Space => Key::Space,
            KeyCode::Enter | KeyCode::NumpadEnter => Key::Enter,
            KeyCode::ControlLeft | KeyCode::ControlRight => {
                io.add_key_event(Key::ModCtrl, down);
                Key::LeftCtrl
            }
            KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                io.add_key_event(Key::ModShift, down);
                Key::LeftShift
            }
            _ => {
                for c in text.filter(|_| down).into_iter().flat_map(str::chars).filter(|c| !c.is_control()) {
                    io.add_input_character(c);
                }
                return;
            }
        };
        io.add_key_event(k, down);
    }

    /// Lays out and draws the menu over the finished window contents.
    pub fn draw(&mut self, w: i32, h: i32, fps: f64) -> Wish {
        let mut wish = Wish::default();
        let now = Instant::now();
        let dt = (now - self.last).max(Duration::from_micros(100));
        self.last = now;
        let o = opts();
        let hint = !o.known && !crate::app::scripted() && (now - self.since).as_secs() < 12;
        if !(self.open || o.show_fps || hint) {
            return wish;
        }
        let zoom = (h as f32 / 720.0).round().clamp(1.0, 4.0);
        if zoom != self.zoom {
            self.zoom = zoom;
            *self.ctx.style_mut() = self.base;
            self.ctx.style_mut().scale_all_sizes(zoom);
            self.ctx.io_mut().font_global_scale = zoom;
        }
        self.ctx.io_mut().display_size = [w as f32, h as f32];
        self.ctx.io_mut().update_delta_time(dt);
        if self.gpu.is_none() {
            let t = self.ctx.fonts().build_rgba32_texture();
            self.gpu = render::with(|r| unsafe { Gpu::new(&r.gl, t.width as i32, t.height as i32, t.data) })
                .and_then(|r| r.map_err(|e| err(&format!("menu: {e}"))).ok());
            if self.gpu.is_none() {
                self.open = false;
                return wish;
            }
        }
        let fold = FOLD.with(|f| f.get());
        let mut open = self.open;
        let ui = self.ctx.new_frame();
        if open && !(self.closing && !fold) {
            wish.resize = settings(ui, zoom, (w, h), fps, &mut open);
        }
        if o.show_fps {
            note(ui, [8.0 * zoom, 8.0 * zoom], "fps", &format!("{fps:.0} FPS"));
        }
        if hint && !self.open {
            note(ui, [8.0 * zoom, h as f32 - 36.0 * zoom], "hint", "F1: display settings");
        }
        FOLD.with(|f| f.set(false));
        // The menu goes one frame after its list.
        if self.closing && !fold {
            open = false;
            self.closing = false;
        }
        self.open = open;
        let d = self.ctx.render();
        let g = self.gpu.as_ref().unwrap();
        // SAFETY: the context is current on this thread, and the objects were created in it.
        render::with(|r| unsafe { g.draw(&r.gl, d, w, h) });
        if !ui_busy(&self.ctx) {
            self.store();
        }
        wish
    }
}
/// Dragging a slider changes the value every frame; saving can wait until it is let go.
fn ui_busy(c: &imgui::Context) -> bool {
    c.io().mouse_down[0]
}
fn note(ui: &Ui, at: [f32; 2], id: &str, text: &str) {
    use imgui::WindowFlags as F;
    ui.window(id)
        .position(at, Condition::Always)
        .bg_alpha(0.6)
        .flags(
            F::NO_DECORATION
                | F::NO_INPUTS
                | F::NO_NAV
                | F::NO_SAVED_SETTINGS
                | F::ALWAYS_AUTO_RESIZE
                | F::NO_FOCUS_ON_APPEARING,
        )
        .build(|| ui.text(text));
}
fn size_name(h: u32) -> String {
    match h {
        0 => "Match the window".into(),
        480 => "640 x 480 (original)".into(),
        h => format!("{} x {h}", h * 4 / 3),
    }
}
fn cap_name(c: u32) -> String {
    match c {
        0 => "No limit".into(),
        c => format!("{c} FPS"),
    }
}
fn pick<T: Copy + PartialEq>(ui: &Ui, label: &str, now: &mut T, all: &[T], name: impl Fn(T) -> String) -> bool {
    let mut hit = false;
    if let Some(_c) = ui.begin_combo(label, name(*now)) {
        if FOLD.with(|f| f.get()) {
            ui.close_current_popup();
        }
        for v in all {
            if ui.selectable_config(name(*v)).selected(v == now).build() {
                hit = *v != *now;
                *now = *v;
            }
            if v == now {
                ui.set_item_default_focus();
            }
        }
    }
    hit
}
fn section(ui: &Ui, title: &str) {
    ui.spacing();
    ui.text_colored([0.85, 0.55, 0.52, 1.0], title);
    ui.separator();
}
fn tip(ui: &Ui, text: &str) {
    if ui.is_item_hovered() {
        ui.tooltip_text(text);
    }
}

fn settings(ui: &Ui, zoom: f32, win: (i32, i32), fps: f64, open: &mut bool) -> Option<(u32, u32)> {
    let mut o = opts();
    let mut resize = None;
    let width = (400.0 * zoom).min(win.0 as f32 - 16.0);
    ui.window("Display settings")
        .opened(open)
        .position([16.0 * zoom, 16.0 * zoom], Condition::Appearing)
        .size_constraints([width, 0.0], [width, (win.1 as f32 - 32.0 * zoom).max(120.0)])
        .flags(imgui::WindowFlags::ALWAYS_AUTO_RESIZE | imgui::WindowFlags::NO_COLLAPSE)
        .build(|| {
            let _w = ui.push_item_width(200.0 * zoom);
            section(ui, "Picture");
            pick(ui, "Resolution", &mut o.height, &HEIGHTS, size_name);
            tip(ui, "How many pixels the game renders.\nHigher is sharper and needs a faster graphics card.");
            pick(ui, "Scaling", &mut o.fill, &[false, true], |f| {
                if f { "Fill the window" } else { "Whole steps (original)" }.into()
            });
            tip(
                ui,
                "Whole steps keep every game pixel the same size.\nFilling uses all of the window's height or width.",
            );
            let mut full = input::window_mode() >= 3;
            if !full {
                let mut now = (win.0 as u32, win.1 as u32);
                if pick(ui, "Window size", &mut now, &WINDOWS, |s| format!("{} x {}", s.0, s.1)) {
                    resize = Some(now);
                    o.window = now;
                }
            }
            if ui.checkbox("Fullscreen (F11)", &mut full) {
                input::set_window_mode(if full { 3 } else { 0 });
            }
            ui.checkbox("Border art around the picture", &mut o.border);

            section(ui, "Frame rate");
            ui.checkbox("Vertical sync", &mut o.vsync);
            tip(ui, "Waits for the monitor, which stops tearing.\nTurn it off to go above the monitor's refresh rate.");
            let all: Vec<u32> = CAPS.iter().copied().chain((!CAPS.contains(&o.cap)).then_some(o.cap)).collect();
            pick(ui, "FPS cap", &mut o.cap, &all, cap_name);
            if o.cap > 0 {
                ui.slider_config("Custom cap", 15, 360).flags(imgui::SliderFlags::ALWAYS_CLAMP).build(&mut o.cap);
            }
            ui.checkbox("Smooth characters above 60 FPS", &mut o.smooth);
            tip(
                ui,
                "The game moves its characters 60 times per second.\nThis draws them in between on faster monitors.",
            );
            ui.checkbox("Show FPS", &mut o.show_fps);
            ui.same_line();
            ui.text_disabled(format!("now {fps:.0}"));

            section(ui, "Effects");
            ui.checkbox("Posterize (limited colours)", &mut o.posterize);
            ui.disabled(!o.posterize, || {
                ui.slider_config("Colour steps", 2, 32).flags(imgui::SliderFlags::ALWAYS_CLAMP).build(&mut o.levels);
                tip(ui, "The game uses 12.");
                ui.checkbox("Dithering", &mut o.dither);
            });
            ui.checkbox("Fear vignette", &mut o.vignette);
            ui.checkbox("TV filter in the arcade game", &mut o.crt);
            ui.checkbox("Light shafts at the windows", &mut o.shafts);
            ui.checkbox("Moonlight shadows", &mut o.shadows);
            ui.disabled(o.height == 480, || {
                ui.checkbox("Keep the original pattern size", &mut o.chunky);
            });
            tip(ui, "Dither dots and TV lines stay as large as at 640 x 480\nwhen the resolution is higher.");

            ui.separator();
            ui.checkbox("Pause the game while this is open", &mut o.freeze);
            if ui.button("Restore the original settings") {
                o = Opts { known: true, window: o.window, ..Opts::new() };
            }
            ui.same_line();
            ui.text_disabled("F1 or Esc closes");
        });
    set_opts(o);
    resize
}

const VERT: &str = "#version 330 core
layout(location=0) in vec2 p; layout(location=1) in vec2 t; layout(location=2) in vec4 c;
uniform vec2 size; out vec2 uv; out vec4 col;
void main() { uv = t; col = c; gl_Position = vec4(p.x / size.x * 2.0 - 1.0, 1.0 - p.y / size.y * 2.0, 0.0, 1.0); }";
const FRAG: &str = "#version 330 core
in vec2 uv; in vec4 col; out vec4 o; uniform sampler2D t;
void main() { o = col * texture(t, uv); }";

impl Gpu {
    unsafe fn new(gl: &glow::Context, w: i32, h: i32, px: &[u8]) -> Result<Self, String> {
        let prog = gl.create_program()?;
        for (k, s) in [(glow::VERTEX_SHADER, VERT), (glow::FRAGMENT_SHADER, FRAG)] {
            let sh = gl.create_shader(k)?;
            gl.shader_source(sh, s);
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                return Err(gl.get_shader_info_log(sh));
            }
            gl.attach_shader(prog, sh);
        }
        gl.link_program(prog);
        let (vao, bufs) = (gl.create_vertex_array()?, [gl.create_buffer()?, gl.create_buffer()?]);
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(bufs[0]));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(bufs[1]));
        for i in 0..3 {
            gl.enable_vertex_attrib_array(i);
        }
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 20, 0);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 20, 8);
        gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, 20, 16);
        let font = gl.create_texture()?;
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(font));
        let data = glow::PixelUnpackData::Slice(Some(px));
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, data);
        for (k, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
        }
        Ok(Self { prog, vao, bufs, font, size: gl.get_uniform_location(prog, "size") })
    }
    unsafe fn draw(&self, gl: &glow::Context, d: &imgui::DrawData, w: i32, h: i32) {
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.viewport(0, 0, w, h);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::STENCIL_TEST);
        gl.enable(glow::SCISSOR_TEST);
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::FUNC_ADD);
        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(self.prog));
        gl.uniform_2_f32(self.size.as_ref(), w as f32, h as f32);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.font));
        gl.bind_sampler(0, None);
        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.bufs[0]));
        for l in d.draw_lists() {
            let (v, i) = (l.vtx_buffer(), l.idx_buffer());
            // SAFETY: both are plain repr(C) data without padding.
            let raw = std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val::<[DrawVert]>(v));
            let idx = std::slice::from_raw_parts(i.as_ptr() as *const u8, std::mem::size_of_val::<[DrawIdx]>(i));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, raw, glow::STREAM_DRAW);
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, idx, glow::STREAM_DRAW);
            for c in l.commands() {
                let DrawCmd::Elements { count, cmd_params: DrawCmdParams { clip_rect: r, vtx_offset, idx_offset, .. } } =
                    c
                else {
                    continue;
                };
                gl.scissor(r[0] as i32, h - r[3] as i32, (r[2] - r[0]).max(0.0) as i32, (r[3] - r[1]).max(0.0) as i32);
                gl.draw_elements_base_vertex(
                    glow::TRIANGLES,
                    count as i32,
                    glow::UNSIGNED_SHORT,
                    idx_offset as i32 * 2,
                    vtx_offset as i32,
                );
            }
        }
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_survive_saving() {
        let mut a = Opts::new();
        for (k, v) in [("height", "1440"), ("fps_cap", "144"), ("window", "1920x1080"), ("posterize", "false")] {
            assert!(a.set(k, v), "{k}");
        }
        let mut b = Opts::new();
        for l in a.text().lines() {
            let (k, v) = l.split_once('=').unwrap();
            assert!(b.set(k, v), "{l}");
        }
        assert_eq!(a, b);
    }
    #[test]
    fn nonsense_is_ignored() {
        let mut a = Opts::new();
        for (k, v) in
            [("height", "7"), ("height", "x"), ("fps_cap", "3"), ("levels", "0"), ("window", "1x1"), ("a", "1")]
        {
            assert!(!a.set(k, v), "{k}={v}");
        }
        assert_eq!(a, Opts::new());
    }
}

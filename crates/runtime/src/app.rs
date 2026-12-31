//! Startup, the main loop, the window, and scripted test runs.
use crate::gen::Program;
use crate::names::{name, N};
use crate::native::{self};
use crate::object::*;
use crate::scene::{self, can_process, root, tree};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use crate::{audio, control, err, input, menu, nav, physics3, render, resource, tween};
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, GlProfile, PossiblyCurrentContext, Version};
use glutin::display::GetGlDisplay;
use glutin::prelude::*;
use glutin::surface::{Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use std::num::NonZeroU32;
#[allow(unused_imports)]
use std::string::String;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{CursorIcon, Fullscreen, Icon, Window, WindowId};

/// Game data. The border is the website's tile and frame art, both PNG.
pub struct Files {
    pub pack: pc_format::Pack,
    pub border: Option<(Vec<u8>, Vec<u8>)>,
    pub icon: Option<Vec<u8>>,
}
/// Finds or downloads the data on a worker thread, reporting progress from 0 to 1000.
pub type Load = Box<dyn FnOnce(&AtomicU32) -> Result<Files, String> + Send>;
pub struct Options {
    pub load: Load,
    pub program: Program,
    pub user_dir: std::path::PathBuf,
    pub update: crate::update::Updater,
}
const TITLE: &str = "Paradise Chateau";
const W: i32 = 640;
const H: i32 = 480;
const STEP: f64 = 1.0 / 60.0;

pub fn scripted() -> bool {
    thread_local!(static S: bool = std::env::var_os("PC_SCRIPT").is_some());
    S.with(|s| *s)
}
/// PC_REAL runs a script against the clock like a normal game, to measure speed.
fn real() -> bool {
    thread_local!(static S: bool = !scripted() || std::env::var_os("PC_REAL").is_some());
    S.with(|s| *s)
}
/// Scripted runs skip drawing and timing unless PC_LIVE asks for the real pace.
fn live() -> bool {
    thread_local!(static S: bool = real() || std::env::var_os("PC_LIVE").is_some());
    S.with(|s| *s)
}

/// Loads scripts, autoloads and the main scene.
fn boot(o: &mut Program, pack: pc_format::Pack) -> Result<(), String> {
    resource::install(pack);
    crate::gen::install(o);
    register(std::mem::take(&mut o.scripts));
    tree().init();
    register_singleton(N::SceneTree, tree().obj.get().unwrap());
    input::setup();
    if scripted() {
        crate::rand::seed(1);
        if !real() {
            crate::set_ticks(0);
        }
    }
    (o.init_statics)();
    let mut autos = vec![];
    for (n, p) in o.autoloads {
        let r = resource::load(p).ok_or_else(|| format!("missing autoload {p}"))?;
        let node = if let Some(s) = script_of_res(&r) {
            new_script(s.idx, &[]).obj().cloned()
        } else {
            scene::instantiate(&r)
        }
        .ok_or_else(|| format!("autoload {n} is not a node"))?;
        *node.n().name.borrow_mut() = (*n).into();
        autos.push(node);
    }
    for a in autos {
        scene::add_child(&root(), &a);
    }
    let main = resource::store(|s| pc_format::project::settings(&s.pack))
        .into_iter()
        .find(|s| s.0 == "application/run/main_scene")
        .map(|s| s.1.as_str().to_string())
        .ok_or("the pack has no main scene")?;
    let s = resource::load(&main).and_then(|s| scene::instantiate(&s)).ok_or("cannot load the main scene")?;
    *tree().current.borrow_mut() = Some(s.clone());
    scene::add_child(&root(), &s);
    settle();
    Ok(())
}
fn settle() {
    flush_deferred();
    control::flush_layout();
    flush_deferred();
}

/// Runs one stage of node callbacks in tree order, honouring process priorities.
fn callbacks(physics: bool, delta: f64) {
    let nodes = tree().nodes();
    let key = if physics { N::process_physics_priority } else { N::process_priority };
    let mut run: Vec<(i64, &Obj)> = nodes
        .iter()
        .filter(|n| {
            if physics {
                n.n().physics.get() || n.class.handlers.iter().any(|h| h.physics.is_some())
            } else {
                n.n().process.get() || n.class.handlers.iter().any(|h| h.process.is_some())
            }
        })
        .map(|n| (n.pi(key), n))
        .collect();
    run.sort_by_key(|r| r.0);
    for (_, n) in run {
        if !n.alive() || !n.n().inside.get() || !can_process(n) {
            if n.alive() && n.is(N::AudioStreamPlayer) && !physics {
                for h in &n.class.handlers {
                    if let Some(f) = h.process {
                        f(n, 0.0);
                    }
                }
            }
            continue;
        }
        for h in &n.class.handlers {
            if let Some(f) = if physics { h.physics } else { h.process } {
                f(n, delta);
            }
        }
        if !n.alive() {
            continue;
        }
        if physics {
            if n.n().physics.get() {
                hook(n, N::_physics_process, &[Float(delta)]);
            }
        } else if n.n().process.get() {
            hook(n, N::_process, &[Float(delta)]);
        }
    }
}
fn stage(physics: bool, delta: f64, script: Option<&mut Script>) {
    if let Some(t) = tree().obj.get() {
        emit(t, if physics { N::physics_frame } else { N::process_frame }, &[]);
    }
    settle();
    if let Some(s) = script {
        s.step();
        settle();
    }
    callbacks(physics, delta);
    settle();
    native::step_timers(delta, physics);
    tween::step_all(delta, physics);
    settle();
    tree().flush_deletes();
}
/// Walks with the keyboard, through the same calls the game makes while the mouse is held.
fn walk() {
    thread_local! {
        static LAST: std::cell::Cell<Option<(Vector2, Vector3, Vector3)>> = const { std::cell::Cell::new(None) };
        /// On a diagonal the character keeps facing sideways because it already did.
        static SIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let stick = if menu::opts().keys { input::walk() } else { Vector2::ZERO };
    let last = LAST.with(|l| l.take());
    if stick == Vector2::ZERO && last.is_none() {
        return;
    }
    let go = || {
        let p = player()?;
        let c = try_get(&p, name("input_controller"))?.obj()?.clone();
        let k = try_get(&c, name("camera"))?.obj()?.clone();
        let s = try_get(&c, name("movement_scheme"))?.obj()?.clone();
        // A dialogue keeps input to itself without locking the player.
        let talks = |n: &Obj| {
            n.n().kids().iter().any(|k| try_get(k, name("will_block_other_input")).is_some_and(|v| v.truthy()))
        };
        if tree().paused.get()
            || callv(&c, name("is_input_locked"), &[]).truthy()
            || talks(&root())
            || tree().current.borrow().as_ref().is_some_and(talks)
        {
            callv(&p, name("stop_direct_move"), &[]);
            return None;
        }
        if stick == Vector2::ZERO {
            callv(&p, name("stop_direct_move"), &[]);
            return None;
        }
        let ahead = -gp(&k, N::global_basis).basis().col(2);
        let dir = match last {
            // The game cuts between cameras. Keep walking the same way until the keys change.
            Some((old, dir, was)) if old == stick && was.dot(ahead) < 0.97 => return Some((stick, dir, was)),
            _ => {
                // The game shows the side or the back by which way counts more. Keys make both exactly equal, which
                // would flip on every rounding error, so the one held first gets a hair more.
                let side = match last {
                    _ if stick.x == 0.0 || stick.y == 0.0 => stick.x != 0.0,
                    Some(_) => SIDE.with(|s| s.get()),
                    None => false,
                };
                SIDE.with(|s| s.set(side));
                let lean = if side { Vector2::new(1.03, 1.0) } else { Vector2::new(1.0, 1.03) };
                let stick = Vector2::new(stick.x * lean.x, stick.y * lean.y);
                callv(&s, name("_joystick_direction"), &[(&p).into(), (&k).into(), stick.into()]).vec3()
            }
        };
        Some((stick, dir, ahead))
    };
    let now = go();
    if let (Some((_, dir, _)), Some(p)) = (now, player()) {
        if let Some(c) = try_get(&p, name("input_controller")).and_then(|c| c.obj().cloned()) {
            callv(&c, name("_clear_press_state"), &[]);
            callv(&c, name("_apply_move"), &[dir.into(), 1.0.into()]);
        }
    }
    LAST.with(|l| l.set(now));
}
thread_local! {
    /// Where the characters stood before the last game step.
    static BEFORE: std::cell::RefCell<Vec<(u64, Vector3)>> = const { std::cell::RefCell::new(vec![]) };
    /// How much of the current game step has passed on screen, or 1 to draw everything where it is.
    static PART: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}
fn remember() {
    let nodes = tree().nodes();
    let l = nodes.iter().filter(|n| n.alive() && n.is(N::CharacterBody3D));
    let l = l.map(|n| (n.id, gp(n, N::global_position).vec3())).collect();
    BEFORE.with(|b| *b.borrow_mut() = l);
}
/// How far behind its real place to draw a character. Jumps such as doors are never smoothed.
pub fn lag(o: &Obj) -> Option<Vector3> {
    let part = PART.with(|p| p.get());
    if part >= 1.0 {
        return None;
    }
    let old = BEFORE.with(|b| b.borrow().iter().find(|b| b.0 == o.id).map(|b| b.1))?;
    let d = old - gp(o, N::global_position).vec3();
    (d.length() < 0.5).then(|| d * (1.0 - part))
}
/// Advances the game by `delta` real seconds, running `steps` physics ticks.
fn advance(delta: f64, steps: u32, script: Option<&mut Script>) {
    let t = tree();
    t.frames.set(t.frames.get() + 1);
    input::flush();
    let scale = t.time_scale.get();
    t.physics_delta.set(STEP * scale);
    for _ in 0..steps {
        if real() {
            remember();
        }
        t.in_physics.set(true);
        t.physics_frames.set(t.physics_frames.get() + 1);
        if !t.paused.get() {
            physics3::step_areas();
        }
        settle();
        walk();
        stage(true, STEP * scale, None);
        nav::sync();
        t.in_physics.set(false);
    }
    t.delta.set(delta * scale);
    t.time.set(t.time.get() + delta * scale);
    stage(false, delta * scale, script);
    audio::update(delta);
}

// Scripted runs

thread_local! { static SNAP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; static SIZE: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) }; static MENU: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
thread_local!(static START: Instant = Instant::now());
struct Script {
    cmds: Vec<Vec<String>>,
    at: usize,
    wait: u32,
    sub: u32,
    spot: Vector2,
    /// A picture to take once this frame is drawn. The script goes on right after it.
    shot: Option<String>,
    /// Real time to wait for, for runs against the clock.
    until: Option<Instant>,
}
impl Script {
    fn new() -> Option<Self> {
        Some(Self {
            cmds: std::env::var("PC_SCRIPT")
                .ok()?
                .split(';')
                .map(|c| c.split_whitespace().map(str::to_string).collect::<Vec<_>>())
                .filter(|c| !c.is_empty())
                .collect(),
            at: 0,
            wait: 0,
            sub: 0,
            spot: Vector2::ZERO,
            shot: None,
            until: None,
        })
    }
    /// Runs commands until one needs another frame.
    fn step(&mut self) {
        loop {
            if self.wait > 0 {
                self.wait -= 1;
                return;
            }
            if self.until.is_some_and(|t| t > Instant::now()) {
                return;
            }
            let Some(c) = self.cmds.get(self.at).cloned() else { return };
            let f = |i: usize| c.get(i).map_or(0.0, |s| parse_float(s)) as f32;
            let s = |i: usize| c.get(i).cloned().unwrap_or_default();
            let mut next = true;
            match c[0].as_str() {
                "wait" => self.wait = f(1) as u32,
                "face" => {
                    if let Some(p) = player() {
                        println!(
                            "FACE {} {}",
                            try_get(&p, name("_facing")).map_or(-1, |v| v.int()),
                            callv(&p, name("get_anim_state"), &[]).text()
                        );
                    }
                }
                "down" | "up" => key(input::keycode(&c[1]), input::keycode(&c[1]), c[0] == "down", false, None),
                "sleep" => self.until = Some(Instant::now() + std::time::Duration::from_secs_f32(f(1))),
                "sample" => println!(
                    "SAMPLE {} real {:.3} game {:.3} steps {} frames {} player {}",
                    s(1),
                    START.with(|t| t.elapsed().as_secs_f64()),
                    tree().time.get(),
                    tree().physics_frames.get(),
                    tree().frames.get(),
                    player().map_or(String::new(), |p| gp(&p, N::global_position).text())
                ),
                "shot" => {
                    self.shot = Some(c[1].clone());
                    self.at += 1;
                    return;
                }
                "move" => motion(Vector2::new(f(1), f(2))),
                "click" | "tap" | "at" | "node" => {
                    if self.sub == 0 {
                        let Some(p) = place(&c) else {
                            println!("{} none {}", c[0].to_uppercase(), c[1]);
                            self.at += 1;
                            continue;
                        };
                        self.spot = p;
                    }
                    let p = self.spot;
                    match self.sub {
                        0 => {
                            motion(p);
                            self.wait = 1;
                        }
                        1 => {
                            button(p, 1, true);
                            self.wait = 2;
                        }
                        _ => button(p, 1, false),
                    }
                    self.sub += 1;
                    next = self.sub > 2;
                }
                "press" | "release" => {
                    input::singleton(
                        if c[0] == "press" { N::action_press } else { N::action_release },
                        &[name(&c[1]).into()],
                    );
                }
                "key" => {
                    let k = input::keycode(&c[1]);
                    key(k, k, self.sub == 0, false, None);
                    self.wait = 1;
                    self.sub += 1;
                    next = self.sub > 1;
                }
                "level" => {
                    if let Some(m) = &*tree().current.borrow() {
                        callv(m, name("load_level"), &[c[1].as_str().into(), s(2).into()]);
                    }
                }
                "warp" => {
                    if let Some(p) = player() {
                        sp(&p, N::global_position, Vector3::new(f(1), f(2), f(3)).into());
                    }
                }
                "emit" => {
                    if let Some(b) = seek("EventBus") {
                        emit(&b, name(&c[1]), &c[2..].iter().map(|x| word(x)).collect::<Vec<_>>());
                    }
                }
                "call" => match seek(&c[1]) {
                    Some(o) => {
                        callv(&o, name(&c[2]), &c[3..].iter().map(|x| word(x)).collect::<Vec<_>>());
                    }
                    None => println!("NODE none {}", c[1]),
                },
                "hold" => {
                    if self.sub == 0 {
                        input::singleton(N::action_press, &[name(&c[1]).into()]);
                        self.wait = f(2) as u32;
                        self.sub = 1;
                        next = false;
                    } else {
                        input::singleton(N::action_release, &[name(&c[1]).into()]);
                    }
                }
                "nav" => {
                    let (a, b) = (Vector3::new(f(1), f(2), f(3)), Vector3::new(f(4), f(5), f(6)));
                    println!(
                        "POS nav {} {}",
                        nav::server(N::map_get_closest_point, &[Nil, b.into()]).unwrap_or_default().text(),
                        Variant::from(nav::path(a, b, true, 1)).text()
                    );
                }
                "prop" => {
                    let n = seek(&c[1]);
                    println!(
                        "POS {} {}",
                        c[1],
                        Variant::from(
                            c[2..].iter().map(|k| n.as_ref().map_or(Nil, |o| gp(o, name(k)))).collect::<Vec<_>>()
                        )
                        .text()
                    );
                }
                "texts" => {
                    let mut o = vec![];
                    texts(&root(), &mut o);
                    println!("TEXT {}", Variant::from(o).text());
                }
                "room" => {
                    if let Some(p) = player() {
                        let m = tree().current.borrow().clone().unwrap();
                        let l = try_get(&m, name("_current_level")).and_then(|l| l.obj().cloned());
                        println!(
                            "ROOM {} {} paused {}",
                            l.map_or("none".into(), |l| l.n().name.borrow().to_string()),
                            Variant::from(gp(&p, N::global_position).vec3().snapped(Vector3::splat(0.000001))).text(),
                            gp(singleton(N::SceneTree).obj().unwrap(), N::paused).truthy()
                        );
                    }
                }
                "pos" => {
                    if let Some(p) = player() {
                        println!(
                            "POS {} cam {}",
                            gp(&p, N::global_position).text(),
                            crate::camera::main_camera()
                                .map_or(String::new(), |c| Variant::from(native::gx(&c)).text())
                        );
                    }
                }
                "window" => SNAP.with(|w| *w.borrow_mut() = Some(c[1].clone())),
                "size" => SIZE.with(|w| w.set(Some((f(1) as u32, f(2) as u32)))),
                "mode" => {
                    let mut o = menu::opts();
                    o.full = f(1) >= 3.0;
                    menu::set_opts(o);
                }
                "seed" => crate::rand::seed(f(1) as u64),
                "rand" => println!("RAND {}", crate::rand::next()),
                "clock" => println!("CLOCK {} {}", tree().frames.get(), tree().time.get()),
                "set" => {
                    let mut o = menu::opts();
                    if !o.set(&c[1], &c[2]) {
                        println!("SET none {} {}", c[1], c[2]);
                    }
                    menu::set_opts(o);
                }
                "menu" => MENU.with(|m| m.set(true)),
                "fps" => println!("FPS {}", tree().fps.get()),
                "tree" => {
                    let mut o = String::new();
                    dump(&root(), 0, &mut o);
                    let _ = std::fs::write(&c[1], o);
                }
                "quit" => tree().quit.set(Some(0)),
                x => err(&format!("unknown command {x}")),
            }
            if next {
                self.at += 1;
                self.sub = 0;
            }
        }
    }
}
fn player() -> Option<Obj> {
    let m = tree().current.borrow().clone()?;
    try_get(&m, name("player"))?.obj().cloned()
}
/// What the player is doing, for their Discord profile.
fn whereabouts() -> String {
    let room = tree().current.borrow().clone().and_then(|m| try_get(&m, name("_current_level"))?.obj().cloned());
    let Some(room) = room else { return "In the main menu".into() };
    // Node names look like "BasementLanding". Hidden rooms and puzzle doors keep their secret.
    let n = room.n().name.borrow().to_string();
    let words = n.chars().fold(String::new(), |mut s, c| {
        if c.is_uppercase() && !s.is_empty() {
            s.push(' ');
        }
        s.extend(c.to_lowercase());
        s
    });
    match words.as_str() {
        "exterior front" => "In the front yard".into(),
        "exterior rear" => "Behind the chateau".into(),
        w if w.contains("secret") || w.contains("puzzle") || w.contains(|c: char| c.is_ascii_digit()) => {
            "Exploring the chateau".into()
        }
        w => format!("In the {w}"),
    }
}
/// Screen position a script command refers to.
fn place(c: &[String]) -> Option<Vector2> {
    let f = |i: usize| c.get(i).map_or(0.0, |s| parse_float(s)) as f32;
    let shown = |p: Vector3| crate::camera::main_camera().map(|k| callv(&k, N::unproject_position, &[p.into()]).vec2());
    match c[0].as_str() {
        "tap" => find(&root(), &c[1]).map(|o| callv(&o, N::get_global_rect, &[]).rect().center()),
        "at" => shown(Vector3::new(f(1), f(2), f(3))),
        "node" => {
            let n = callv(&root(), N::find_child, &[c[1].as_str().into(), true.into(), false.into()]).obj()?.clone();
            let n = n.n().kids().into_iter().find(|k| &*k.n().name.borrow() as &str == "CollisionShape3D").unwrap_or(n);
            shown(gp(&n, N::global_position).vec3() + Vector3::new(0.0, f(2), 0.0))
        }
        _ => Some(Vector2::new(f(1), f(2))),
    }
}
fn seek(q: &str) -> Option<Obj> {
    if q.starts_with("res://") {
        return resource::load(q);
    }
    if let Some((a, b)) = q.split_once('/') {
        return callv(&seek(a)?, N::get_node_or_null, &[b.into()]).obj().cloned();
    }
    let r = root();
    let k = r.n().kids().into_iter().find(|k| &*k.n().name.borrow() as &str == q);
    k.or_else(|| callv(&r, N::find_child, &[q.into(), true.into(), false.into()]).obj().cloned())
}
fn word(x: &str) -> Variant {
    if x.starts_with("res://") {
        return crate::resource::load(x).into();
    }
    if let Some(n) = x.strip_prefix('@') {
        return seek(n).into();
    }
    match x {
        "true" => Bool(true),
        "false" => Bool(false),
        "null" => Nil,
        _ => x.parse::<i64>().map(Int).or_else(|_| x.parse::<f64>().map(Float)).unwrap_or_else(|_| x.into()),
    }
}
fn caption(o: &Obj) -> Option<std::rc::Rc<str>> {
    (o.class.control && o.class.props.contains_key(&N::text)).then(|| gp(o, N::text).str())
}
fn find(o: &Obj, q: &str) -> Option<Obj> {
    if o.class.canvas && !crate::canvas::visible(o) {
        return None;
    }
    if o.class.control && (&*o.n().name.borrow() as &str == q || caption(o).is_some_and(|t| *t == *q.replace('_', " ")))
    {
        return Some(o.clone());
    }
    o.n().kids().iter().rev().find_map(|c| find(c, q))
}
fn texts(o: &Obj, out: &mut Vec<Variant>) {
    if (o.class.canvas && !crate::canvas::visible(o)) || (o.is(N::CanvasLayer) && !o.pb(N::visible)) {
        return;
    }
    if let Some(t) = caption(o).filter(|t| !t.is_empty()) {
        out.push(
            format!(
                "{}={}{}",
                o.n().name.borrow(),
                t.replace('\n', "|"),
                if o.p(N::modulate).color().a > 0.01 { "" } else { " (faded)" }
            )
            .as_str()
            .into(),
        );
    }
    for c in o.n().kids() {
        texts(&c, out);
    }
}
fn dump(o: &Obj, d: usize, out: &mut String) {
    let hidden = |o: &Obj| if o.pb(N::visible) { "" } else { " H" };
    *out += &format!("{}{}:{}", "\t".repeat(d), o.n().name.borrow(), o.class.name);
    if o.class.n3d {
        *out += &format!(" {}{}", gp(o, N::global_position).text(), hidden(o));
    }
    if o.class.control {
        *out += &format!(" {}{}", callv(o, N::get_global_rect, &[]).text(), hidden(o));
    }
    *out += "\n";
    for c in o.n().kids() {
        dump(&c, d + 1, out);
    }
}

// Events

fn motion(p: Vector2) {
    let e = new_object(N::InputEventMouseMotion);
    e.put(N::position, p.into());
    e.put(N::global_position, p.into());
    e.put(N::relative, (p - input::mouse()).into());
    input::queue(e);
}
fn button(p: Vector2, i: i64, down: bool) {
    let e = new_object(N::InputEventMouseButton);
    e.put(N::position, p.into());
    e.put(N::global_position, p.into());
    e.put(N::button_index, Int(i));
    e.put(N::pressed, Bool(down));
    e.put(N::button_mask, Int(if down { 1 << (i - 1) } else { 0 }));
    input::queue(e);
}
fn key(k: i64, phys: i64, down: bool, echo: bool, text: Option<char>) {
    let e = new_object(N::InputEventKey);
    e.put(N::keycode, Int(k));
    e.put(N::physical_keycode, Int(phys));
    e.put(N::pressed, Bool(down));
    e.put(N::echo, Bool(echo));
    e.put(N::unicode, Int(text.map_or(0, |c| c as i64)));
    input::queue(e);
}

fn named(k: NamedKey) -> i64 {
    use NamedKey::*;
    input::keycode(match k {
        Escape => "Escape",
        Tab => "Tab",
        Backspace => "Backspace",
        Enter => "Enter",
        Insert => "Insert",
        Delete => "Delete",
        Home => "Home",
        End => "End",
        ArrowLeft => "Left",
        ArrowRight => "Right",
        ArrowUp => "Up",
        ArrowDown => "Down",
        PageUp => "PageUp",
        PageDown => "PageDown",
        Shift => "Shift",
        Control => "Ctrl",
        Alt => "Alt",
        Super => "Meta",
        Space => "Space",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        _ => return 0,
    })
}
fn physical(k: KeyCode) -> i64 {
    let s = format!("{k:?}");
    if let Some(c) = s.strip_prefix("Key").or_else(|| s.strip_prefix("Digit")) {
        return input::keycode(c);
    }
    input::keycode(match k {
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::Space => "Space",
        KeyCode::Enter => "Enter",
        KeyCode::NumpadEnter => "Kp Enter",
        KeyCode::Escape => "Escape",
        KeyCode::Tab => "Tab",
        KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift",
        _ => return 0,
    })
}

// Window

/// Fields drop in this order: the surface has to go before its window.
struct Gfx {
    surface: Surface<WindowSurface>,
    ctx: PossiblyCurrentContext,
    window: Window,
}
struct App {
    program: Program,
    loading: Option<Loading>,
    gfx: Option<Gfx>,
    last: Instant,
    acc: f64,
    script: Option<Script>,
    cursor: Vector2,
    border: Option<(Obj, Obj)>,
    full: bool,
    shape: i64,
    shift: bool,
    fps: (Instant, u32),
    clip: Option<arboard::Clipboard>,
    error: Option<String>,
    touch: Option<u64>,
    menu: Option<menu::Menu>,
    update: crate::update::Updater,
    restart: bool,
    discord: Option<crate::discord::Presence>,
    /// The left button went down on the game rather than on the menu.
    held: bool,
    /// When the next frame is due under the FPS cap.
    due: Option<Instant>,
    vsync: Option<bool>,
    /// The compositor paces frames, so the driver must not wait as well.
    paced: bool,
}

struct Loading {
    progress: Arc<AtomicU32>,
    result: Receiver<Result<Files, String>>,
    shown: u32,
}

impl App {
    /// Draws the download bar, and starts the game once the data is ready.
    fn wait(&mut self) -> Result<(), String> {
        let l = self.loading.as_mut().unwrap();
        let g = self.gfx.as_ref().unwrap();
        match l.result.try_recv() {
            Ok(r) => {
                let f = r?;
                self.loading = None;
                g.window.set_title(TITLE);
                g.window.set_window_icon(
                    f.icon
                        .as_deref()
                        .and_then(|b| crate::image::png(b).ok())
                        .and_then(|i| Icon::from_rgba(i.levels[0].clone(), i.w as u32, i.h as u32).ok()),
                );
                boot(&mut self.program, f.pack)?;
                if let Some(s) = &mut self.script {
                    s.step();
                }
                let t = |b: &[u8]| -> Option<Obj> {
                    let o = new_object(N::ImageTexture);
                    resource::set_image(&o, crate::image::png(b).ok()?);
                    Some(o)
                };
                self.border = f.border.and_then(|(a, b)| t(&a).zip(t(&b)));
                self.menu = Some(menu::Menu::new());
                if !scripted() {
                    self.discord = Some(crate::discord::Presence::new());
                    if menu::opts().update {
                        (self.update.run)(true);
                    }
                }
                self.last = Instant::now();
                return Ok(());
            }
            Err(TryRecvError::Disconnected) => return Err("the loader stopped".into()),
            Err(TryRecvError::Empty) => {}
        }
        let n = l.progress.load(Ordering::Relaxed);
        if n > 0 && n / 10 != l.shown {
            l.shown = n / 10;
            g.window.set_title(&format!("{TITLE} - downloading game data, {}%", n / 10));
        }
        let s = g.window.inner_size();
        render::with(|r| r.bar(s.width as i32, s.height as i32, n as f32 / 1000.0));
        std::thread::sleep(std::time::Duration::from_millis(5));
        if !scripted() {
            g.window.pre_present_notify();
        }
        g.surface.swap_buffers(&g.ctx).map_err(|e| e.to_string())
    }
    /// Where the picture sits in the window: whole-number scaling when it fits, unless the player wants it to fill
    /// the window.
    fn layout(&self) -> (i32, i32, (i32, i32, i32, i32), bool) {
        let o = menu::opts();
        let s = self.gfx.as_ref().map_or((W as u32, H as u32).into(), |g| g.window.inner_size());
        let (w, h) = (s.width.max(1) as i32, s.height.max(1) as i32);
        let shape = o.shape.ratio(w as f32 / h as f32);
        let view = Vector2i::new((H as f32 * shape).round() as i32, H);
        let fit = (w as f32 / view.x as f32).min(h as f32 / H as f32);
        let k = if fit >= 1.0 && !o.fill && o.shape != menu::Shape::Window { fit.floor() } else { fit };
        // Rounding may leave a pixel over, which would show as a line at the edge.
        let near = |a: f32, b: i32| if (a - b as f32).abs() < 2.0 { b } else { a as i32 };
        let (dw, dh) = (near(view.x as f32 * k, w), near(H as f32 * k, h));
        if menu::set_view(view) {
            control::view_changed();
        }
        menu::rescale(dh);
        let rendered = (view.x as f32 * menu::scale()).round() as i32;
        let smooth = dw % rendered != 0;
        (w, h, ((w - dw) / 2, (h - dh) / 2, dw, dh), smooth)
    }
    fn to_game(&self, x: f64, y: f64) -> Vector2 {
        let (_, _, d, _) = self.layout();
        let v = menu::view();
        Vector2::new(
            (x as f32 - d.0 as f32) * v.x as f32 / d.2 as f32,
            (y as f32 - d.1 as f32) * v.y as f32 / d.3 as f32,
        )
    }
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let e = |e: &dyn std::fmt::Display| e.to_string();
        let mut size = winit::dpi::LogicalSize::new(W as f64 * 2.0, H as f64 * 2.0);
        if let Some(m) = el.primary_monitor().or_else(|| el.available_monitors().next()) {
            let s = m.size().to_logical::<f64>(m.scale_factor());
            if s.height < 1050.0 || s.width < 1300.0 {
                size = winit::dpi::LogicalSize::new(W as f64, H as f64);
            }
        }
        if scripted() {
            size = winit::dpi::LogicalSize::new(W as f64, H as f64);
        }
        let size = match menu::opts().window {
            (0, _) => winit::dpi::Size::from(size),
            (w, h) => winit::dpi::LogicalSize::new(w, h).into(),
        };
        let attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(size)
            .with_maximized(menu::opts().max)
            .with_fullscreen(menu::opts().full.then_some(Fullscreen::Borderless(None)))
            .with_min_inner_size(winit::dpi::LogicalSize::new(320.0, 240.0));
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            WindowAttributesExtWayland::with_name(attrs, "paradise-chateau", "paradise-chateau")
        };
        let (win, cfg) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, ConfigTemplateBuilder::new().with_alpha_size(0), |c| {
                c.reduce(|a, b| if b.num_samples() < a.num_samples() { b } else { a }).expect("no OpenGL configuration")
            })
            .map_err(|x| format!("cannot create a window: {x}"))?;
        let window = win.ok_or("no window")?;
        let raw = window.window_handle().map_err(|x| e(&x))?.as_raw();
        let d = cfg.display();
        // SAFETY: the raw handle belongs to `window`, which is stored with the surface and context and outlives neither.
        let (ctx, surface) = unsafe {
            let a = ContextAttributesBuilder::new()
                .with_profile(GlProfile::Core)
                .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
                .build(Some(raw));
            let c = d.create_context(&cfg, &a).map_err(|x| format!("OpenGL 3.3 is required: {x}"))?;
            let sa = window.build_surface_attributes(Default::default()).map_err(|x| e(&x))?;
            (c, d.create_window_surface(&cfg, &sa).map_err(|x| e(&x))?)
        };
        let ctx = ctx.make_current(&surface).map_err(|x| e(&x))?;
        // A hidden Wayland window never finishes a vsynced swap, so there winit's frame callbacks set the pace instead.
        self.paced = matches!(raw, winit::raw_window_handle::RawWindowHandle::Wayland(_));
        self.vsync = None;
        // SAFETY: function pointers come from the context made current above.
        let gl = unsafe { glow::Context::from_loader_function_cstr(|s| d.get_proc_address(s)) };
        render::install(gl)?;
        self.full = menu::opts().full;
        self.gfx = Some(Gfx { window, surface, ctx });
        self.sync();
        self.last = Instant::now();
        Ok(())
    }
    /// Remembers the window's size for the next start, in units that do not depend on the monitor's scaling.
    fn keep_size(&mut self) {
        let Some(g) = self.gfx.as_ref().filter(|g| !scripted() && !self.full && g.window.fullscreen().is_none()) else {
            return;
        };
        if crate::verbose() {
            eprintln!("window {:?}, scale {}", g.window.inner_size(), g.window.scale_factor());
        }
        let mut o = menu::opts();
        o.max = g.window.is_maximized();
        if !o.max {
            let s = g.window.inner_size().to_logical::<f64>(g.window.scale_factor());
            o.window = (s.width.round() as u32, s.height.round() as u32);
        }
        menu::set_opts(o);
    }
    /// Applies the vertical sync setting when it changed.
    fn sync(&mut self) {
        let on = menu::opts().vsync && !scripted();
        if let Some(g) = self.gfx.as_ref().filter(|_| self.vsync != Some(on)) {
            let wait = on && !self.paced;
            let every = if wait { SwapInterval::Wait(NonZeroU32::MIN) } else { SwapInterval::DontWait };
            let _ = g.surface.set_swap_interval(&g.ctx, every);
            self.vsync = Some(on);
        }
    }
    /// Lets the menu see an event first. True when the game must not get it.
    fn offer(&mut self, ev: &WindowEvent) -> bool {
        let Some(m) = &mut self.menu else { return false };
        if let WindowEvent::KeyboardInput { event, .. } = ev {
            let down = event.state == ElementState::Pressed;
            let is = |k: NamedKey| event.logical_key == Key::Named(k);
            if is(NamedKey::F1) || (is(NamedKey::Escape) && m.is_open()) {
                if down && !event.repeat {
                    if is(NamedKey::Escape) {
                        m.escape();
                    } else {
                        m.toggle();
                    }
                    // The game must not keep a key held that is let go over the menu.
                    input::release_all();
                    if std::mem::take(&mut self.held) {
                        button(self.cursor, 1, false);
                    }
                }
                return true;
            }
        }
        if !m.is_open() {
            return false;
        }
        match ev {
            WindowEvent::CursorMoved { position, .. } => {
                m.mouse(position.x, position.y);
                if m.wants_mouse() && !self.held {
                    self.cursor = Vector2::splat(-1e9);
                    return true;
                }
            }
            WindowEvent::MouseInput { state, button: b, .. } => {
                let i = match b {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    _ => 3,
                };
                m.button(i, *state == ElementState::Pressed);
                return m.wants_mouse() && !self.held;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                m.wheel(match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                });
                return m.wants_mouse();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(k) = event.physical_key {
                    m.key(k, down, event.text.as_deref());
                }
                return down && m.wants_keys() && event.logical_key != Key::Named(NamedKey::F11);
            }
            _ => {}
        }
        false
    }
    fn tick(&mut self, el: &ActiveEventLoop) {
        if self.loading.is_some() {
            if let Err(e) = self.wait() {
                self.error = Some(e);
                el.exit();
            }
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;
        self.fps.1 += 1;
        if (now - self.fps.0).as_secs_f64() >= 1.0 {
            tree().fps.set((self.fps.1 as f64 / (now - self.fps.0).as_secs_f64()).round());
            self.fps = (now, 0);
            if let Some(d) = &mut self.discord {
                d.show(menu::opts().discord.then(whereabouts));
            }
        }
        if let Some(s) = self.script.as_mut().filter(|_| !real()) {
            crate::set_ticks(tree().frames.get() as i64 * 16667);
            if live() {
                std::thread::sleep(std::time::Duration::from_secs_f64((STEP - dt).clamp(0.0, STEP)));
                self.last = Instant::now();
            }
            advance(STEP, 1, Some(s));
        } else if menu::opts().freeze && self.menu.as_ref().is_some_and(|m| m.is_open()) {
            audio::update(dt);
        } else {
            let dt = dt.min(0.25);
            self.acc += dt;
            let n = ((self.acc / STEP) as i64).min(tree().max_steps.get().max(1));
            self.acc = (self.acc - n as f64 * STEP).min(STEP);
            advance(dt, n as u32, self.script.as_mut());
            let fast = menu::opts().smooth && tree().fps.get() > 63.0;
            PART.with(|p| p.set(if fast { (self.acc / STEP) as f32 } else { 1.0 }));
        }
        let (w, h, d, smooth) = self.layout();
        if self.cursor.x > -1e8 {
            control::refresh_hover(self.cursor);
        }
        if live() {
            render::with(|r| r.frame());
        }
        native::frame_post_draw();
        while let Some((s, file)) = self.script.as_mut().and_then(|s| s.shot.take().map(|f| (s, f))) {
            render::with(|r| r.frame());
            if let Some(i) = render::read_viewport(&root()) {
                if let Err(e) = crate::image::save_png(std::path::Path::new(&file), i.w, i.h, &i.levels[0]) {
                    err(&e);
                }
            }
            s.step();
        }
        settle();
        let border = self.border.as_ref().filter(|_| menu::opts().border);
        render::with(|r| r.present(w, h, d, smooth, border));
        if let Some(m) = &mut self.menu {
            if MENU.with(|m| m.take()) {
                m.toggle();
            }
            let wish = m.draw(w, h, tree().fps.get(), &self.update);
            if let Some(s) = wish.resize {
                SIZE.with(|c| c.set(Some(s)));
            }
            if wish.restart {
                self.restart = true;
                el.exit();
            }
        }
        self.sync();
        if let Some(f) = SNAP.with(|s| s.borrow_mut().take()) {
            let _ = crate::image::save_png(
                std::path::Path::new(&f),
                w as usize,
                h as usize,
                &render::with(|r| r.window_pixels(w, h)).unwrap_or_default(),
            );
        }
        let Some(g) = &self.gfx else { return };
        if let Some((w, h)) = SIZE.with(|s| s.take()) {
            if let Some(s) = g.window.request_inner_size(winit::dpi::PhysicalSize::new(w, h)) {
                if let (Some(w), Some(h)) = (NonZeroU32::new(s.width), NonZeroU32::new(s.height)) {
                    g.surface.resize(&g.ctx, w, h);
                }
            }
        }
        if !scripted() && menu::opts().vsync {
            g.window.pre_present_notify();
        }
        if let Err(e) = g.surface.swap_buffers(&g.ctx) {
            err(&format!("swap: {e}"));
        }
        let full = menu::opts().full;
        input::set_window_mode(if full { 3 } else { 0 });
        if full != self.full {
            self.full = full;
            g.window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
        }
        let c = control::cursor();
        if c != self.shape {
            self.shape = c;
            g.window.set_cursor(match c {
                1 => CursorIcon::Text,
                2 => CursorIcon::Pointer,
                3 => CursorIcon::Crosshair,
                4 => CursorIcon::Wait,
                6 => CursorIcon::Grab,
                8 => CursorIcon::NotAllowed,
                13 => CursorIcon::Move,
                _ => CursorIcon::Default,
            });
        }
        if let Some(t) = input::take_clipboard() {
            if self.clip.is_none() {
                self.clip = arboard::Clipboard::new().ok();
            }
            if let Some(c) = &mut self.clip {
                let _ = c.set_text(t);
            }
        }
        if tree().quit.get().is_some() {
            el.exit();
        }
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none() {
            if let Err(e) = self.open(el) {
                self.error = Some(e);
                el.exit();
            }
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(m) = &mut self.menu {
            m.store();
        }
        audio::close();
        self.gfx = None;
        self.clip = None;
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(due) = self.due.filter(|d| *d > Instant::now()) {
            el.set_control_flow(ControlFlow::WaitUntil(due));
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        if self.error.is_some() {
            return;
        }
        match ev {
            WindowEvent::CloseRequested => {
                self.loading = None;
                el.exit();
            }
            WindowEvent::RedrawRequested => {
                self.tick(el);
                let cap = menu::opts().cap;
                self.due = (cap > 0 && real()).then(|| {
                    let (now, each) = (Instant::now(), std::time::Duration::from_secs_f64(1.0 / cap as f64));
                    // Counting from the last due time keeps the average exact when a wake-up comes late.
                    self.due.map_or(now, |d| d + each).max(now.checked_sub(each).unwrap_or(now))
                });
            }
            WindowEvent::Resized(s) => {
                if let (Some(g), Some(w), Some(h)) = (&self.gfx, NonZeroU32::new(s.width), NonZeroU32::new(s.height)) {
                    g.surface.resize(&g.ctx, w, h);
                    self.keep_size();
                }
            }
            _ if self.script.is_some() || self.loading.is_some() => {}
            ref e if self.offer(e) => {}
            WindowEvent::Focused(false) => input::release_all(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = self.to_game(position.x, position.y);
                motion(self.cursor);
            }
            WindowEvent::MouseInput { state, button: b, .. } => {
                let i = match b {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 3,
                    _ => return,
                };
                if i == 1 {
                    self.held = state == ElementState::Pressed;
                }
                button(self.cursor, i, state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if y != 0.0 {
                    let i = if y > 0.0 { 4 } else { 5 };
                    button(self.cursor, i, true);
                    button(self.cursor, i, false);
                }
            }
            WindowEvent::Touch(t) => {
                let p = self.to_game(t.location.x, t.location.y);
                match t.phase {
                    TouchPhase::Started if self.touch.is_none() => {
                        self.touch = Some(t.id);
                        motion(p);
                        button(p, 1, true);
                    }
                    TouchPhase::Moved if self.touch == Some(t.id) => motion(p),
                    TouchPhase::Ended | TouchPhase::Cancelled if self.touch == Some(t.id) => {
                        self.touch = None;
                        button(p, 1, false);
                    }
                    _ => return,
                }
                self.cursor = p;
            }
            WindowEvent::ModifiersChanged(m) => self.shift = m.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                // F11 toggles fullscreen outside the game's own settings.
                if down && !event.repeat && event.logical_key == Key::Named(NamedKey::F11) {
                    let mut o = menu::opts();
                    o.full = !o.full;
                    menu::set_opts(o);
                    if let Some(m) = &mut self.menu {
                        m.store();
                    }
                    return;
                }
                let k = match &event.logical_key {
                    Key::Named(n) => named(*n),
                    Key::Character(c) => c.chars().next().map_or(0, |c| c.to_ascii_uppercase() as i64),
                    _ => 0,
                };
                let p = match event.physical_key {
                    PhysicalKey::Code(c) => physical(c),
                    _ => 0,
                };
                key(k, p, down, event.repeat, event.text.as_ref().and_then(|t| t.chars().next()));
            }
            _ => {}
        }
    }
}

/// Runs the game until it is closed. True when it should start again.
pub fn run(opts: Options) -> Result<bool, String> {
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    el.set_control_flow(ControlFlow::Wait);
    crate::files::set_user_dir(opts.user_dir);
    if !scripted() {
        menu::load();
    }
    let progress = Arc::new(AtomicU32::new(0));
    let (tx, result) = channel();
    let (p, load) = (progress.clone(), opts.load);
    std::thread::spawn(move || {
        let _ = tx.send(load(&p));
    });
    let mut a = App {
        program: opts.program,
        loading: Some(Loading { progress, result, shown: 0 }),
        gfx: None,
        last: Instant::now(),
        acc: 0.0,
        script: Script::new(),
        cursor: Vector2::splat(-1e9),
        border: None,
        full: false,
        shape: 0,
        shift: false,
        fps: (Instant::now(), 0),
        clip: None,
        error: None,
        touch: None,
        menu: None,
        update: opts.update,
        restart: false,
        discord: None,
        held: false,
        due: None,
        vsync: None,
        paced: false,
    };
    el.run_app(&mut a).map_err(|e| e.to_string())?;
    match a.error.take() {
        Some(e) => Err(e),
        None => Ok(a.restart),
    }
}

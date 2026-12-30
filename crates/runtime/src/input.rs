//! Input events, the action map, and event delivery.
use crate::control;
use crate::names::{name, Name, N};
use crate::native::{Handler, H};
use crate::object::*;
use crate::scene::{can_process, root, tree};
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use pc_format::Value;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
#[allow(unused_imports)]
use std::string::String;

#[derive(Clone, Copy, PartialEq)]
enum Bind {
    Key(i64, bool),
    Phys(i64),
    Mouse(i64),
}
#[derive(Default)]
struct Act {
    binds: Vec<Bind>,
    down: bool,
    on: (u64, u64),
    off: (u64, u64),
    strength: f32,
}
#[derive(Default)]
struct State {
    acts: RefCell<FxHashMap<Name, Act>>,
    keys: RefCell<FxHashSet<i64>>,
    phys: RefCell<FxHashSet<i64>>,
    buttons: Cell<i64>,
    /// Walking keys held down that no menu or text field wanted.
    walk: Cell<u8>,
    mouse: Cell<Vector2>,
    handled: Cell<bool>,
    queue: RefCell<Vec<Obj>>,
    mode: Cell<i64>,
    window: Cell<i64>,
    clip: RefCell<Option<String>>,
}
thread_local!(static S: State = State::default());

const K: i64 = 4194304;
const NAMED: &[(&str, i64)] = &[
    ("Escape", 1),
    ("Tab", 2),
    ("Backtab", 3),
    ("Backspace", 4),
    ("Enter", 5),
    ("Kp Enter", 6),
    ("Insert", 7),
    ("Delete", 8),
    ("Pause", 9),
    ("Print", 10),
    ("Home", 13),
    ("End", 14),
    ("Left", 15),
    ("Up", 16),
    ("Right", 17),
    ("Down", 18),
    ("PageUp", 19),
    ("PageDown", 20),
    ("Shift", 21),
    ("Ctrl", 22),
    ("Meta", 23),
    ("Alt", 24),
    ("CapsLock", 25),
    ("NumLock", 26),
    ("ScrollLock", 27),
];
pub fn keycode(s: &str) -> i64 {
    if let Some(k) = NAMED.iter().find(|k| k.0.eq_ignore_ascii_case(s)) {
        return K + k.1;
    }
    if let Some(n) = s.strip_prefix(['F', 'f']).and_then(|n| n.parse::<i64>().ok()) {
        return K + 27 + n;
    }
    if s.eq_ignore_ascii_case("space") {
        return 32;
    }
    s.chars().next().map_or(0, |c| c.to_ascii_uppercase() as i64)
}
pub fn key_name(k: i64) -> String {
    if let Some(n) = NAMED.iter().find(|n| K + n.1 == k) {
        return n.0.into();
    }
    if (K + 28..K + 63).contains(&k) {
        return format!("F{}", k - K - 27);
    }
    if k == 32 {
        return "Space".into();
    }
    char::from_u32(k as u32).map_or(String::new(), |c| c.to_string())
}

/// Loads the built-in UI actions and the project's own from its settings.
pub fn setup() {
    S.with(|s| {
        let mut m = s.acts.borrow_mut();
        let k = |v: &[i64]| v.iter().map(|k| Bind::Key(*k, false)).collect::<Vec<_>>();
        for (n, b) in [
            (N::ui_accept, k(&[K + 5, K + 6, 32])),
            (N::ui_select, k(&[32])),
            (N::ui_cancel, k(&[K + 1])),
            (N::ui_focus_next, k(&[K + 2])),
            (N::ui_focus_prev, vec![Bind::Key(K + 2, true), Bind::Key(K + 3, false)]),
            (N::ui_left, k(&[K + 15])),
            (N::ui_right, k(&[K + 17])),
            (N::ui_up, k(&[K + 16])),
            (N::ui_down, k(&[K + 18])),
            (N::ui_page_up, k(&[K + 19])),
            (N::ui_page_down, k(&[K + 20])),
            (N::ui_home, k(&[K + 13])),
            (N::ui_end, k(&[K + 14])),
        ] {
            m.insert(n, Act { binds: b, ..Default::default() });
        }
        for (key, v) in crate::resource::store(|s| pc_format::project::settings(&s.pack)) {
            let (Some(n), Value::Dictionary(d)) = (key.strip_prefix("input/"), v) else { continue };
            let mut binds = vec![];
            for (k, v) in d {
                if k.as_str() == "events" {
                    if let Value::Array(ev) = v {
                        for e in ev {
                            if let Value::Dictionary(p) = e {
                                let g = |n: &str| p.iter().find(|x| x.0.as_str() == n).map(|x| &x.1);
                                let i = |n: &str| match g(n) {
                                    Some(Value::Int(i)) => *i,
                                    _ => 0,
                                };
                                match g("class").map(|c| c.as_str()) {
                                    Some("InputEventKey") => {
                                        if i("keycode") != 0 {
                                            binds.push(Bind::Key(i("keycode"), false));
                                        }
                                        if i("physical_keycode") != 0 {
                                            binds.push(Bind::Phys(i("physical_keycode")));
                                        }
                                    }
                                    Some("InputEventMouseButton") => binds.push(Bind::Mouse(i("button_index"))),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            m.insert(name(n), Act { binds, ..Default::default() });
        }
    });
}

pub fn is_down(e: &Obj) -> bool {
    e.pb(N::pressed)
}
pub fn matches(e: &Obj, a: Name) -> bool {
    if e.is(N::InputEventAction) {
        return e.p(N::action).name() == a;
    }
    S.with(|s| {
        s.acts.borrow().get(&a).is_some_and(|x| {
            x.binds.iter().any(|b| match b {
                Bind::Key(k, sh) => {
                    e.is(N::InputEventKey) && e.pi(N::keycode) == *k && (e.pb(N::shift_pressed) == *sh || *k != K + 2)
                }
                Bind::Phys(k) => e.is(N::InputEventKey) && e.pi(N::physical_keycode) == *k,
                Bind::Mouse(b) => e.is(N::InputEventMouseButton) && e.pi(N::button_index) == *b,
            })
        })
    })
}
/// Presses count for the next physics tick, so none are missed when frames and ticks do not line up.
fn stamp() -> (u64, u64) {
    (tree().frames.get(), tree().physics_frames.get() + 1)
}
fn press(a: Name, down: bool) {
    S.with(|s| {
        if let Some(x) = s.acts.borrow_mut().get_mut(&a) {
            if x.down != down {
                x.down = down;
                x.strength = down as i32 as f32;
                if down {
                    x.on = stamp();
                } else {
                    x.off = stamp();
                }
            }
        }
    });
}
fn just(t: (u64, u64)) -> bool {
    if tree().in_physics.get() {
        t.1 == tree().physics_frames.get()
    } else {
        t.0 == tree().frames.get()
    }
}

pub fn handler(c: Name) -> Option<&'static Handler> {
    static E: Handler = Handler { call: Some(event_call), ..H };
    (c == N::InputEvent).then_some(&E)
}
fn event_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let echo = o.is(N::InputEventKey) && o.pb(N::echo);
    Some(match m {
        N::is_action_pressed => {
            Bool(is_down(o) && (!echo || a.get(1).is_some_and(|v| v.truthy())) && matches(o, a[0].name()))
        }
        N::is_action_released => Bool(!is_down(o) && matches(o, a[0].name())),
        N::is_action => Bool(matches(o, a[0].name())),
        N::is_pressed => Bool(is_down(o)),
        N::is_released => Bool(!is_down(o)),
        N::is_echo => Bool(echo),
        N::as_text | N::as_text_keycode | N::as_text_physical_keycode => {
            key_name(if o.pi(N::keycode) != 0 { o.pi(N::keycode) } else { o.pi(N::physical_keycode) }).into()
        }
        N::get_action_strength => Float(if is_down(o) && matches(o, a[0].name()) { 1.0 } else { 0.0 }),
        N::get_keycode_with_modifiers => o.p(N::keycode),
        N::is_action_type => Bool(true),
        N::xformed_by => o.into(),
        _ => return None,
    })
}

// Delivery

/// Mouse buttons held down, one bit each.
pub fn buttons() -> i64 {
    S.with(|s| s.buttons.get())
}
pub fn queue(e: Obj) {
    S.with(|s| s.queue.borrow_mut().push(e));
}
pub fn flush() {
    for e in S.with(|s| s.queue.take()) {
        deliver(&e);
        crate::object::flush_deferred();
        crate::control::flush_layout();
    }
}
pub fn dispatch(e: &Variant) {
    if let Some(e) = e.obj() {
        deliver(e);
    }
}
pub fn handled() {
    S.with(|s| s.handled.set(true));
}
pub fn is_handled() -> bool {
    S.with(|s| s.handled.get())
}
/// Left, right, up and down as bits, from the arrow keys or the WASD position on any keyboard layout.
fn walk_bit(k: i64) -> u8 {
    thread_local!(static KEYS: [i64; 8] = ["A", "Left", "D", "Right", "W", "Up", "S", "Down"].map(keycode));
    KEYS.with(|c| c.iter().position(|c| *c == k)).map_or(0, |i| 1 << i)
}
/// Direction asked for with the keyboard: x to the right, y down.
pub fn walk() -> Vector2 {
    let b = S.with(|s| s.walk.get());
    let on = |i: u8| (b >> i & 3 != 0) as i32 as f32;
    Vector2::new(on(2) - on(0), on(6) - on(4))
}
fn deliver(e: &Obj) {
    let down = is_down(e);
    if e.is(N::InputEventKey) {
        S.with(|s| {
            for (set, k) in [(&s.keys, e.pi(N::keycode)), (&s.phys, e.pi(N::physical_keycode))] {
                if down {
                    set.borrow_mut().insert(k);
                } else {
                    set.borrow_mut().remove(&k);
                }
            }
            if !down {
                s.walk.set(s.walk.get() & !walk_bit(e.pi(N::physical_keycode)));
            }
        });
    }
    if e.is(N::InputEventMouse) {
        S.with(|s| s.mouse.set(e.p(N::position).vec2()));
    }
    if e.is(N::InputEventMouseButton) {
        S.with(|s| {
            let b = 1 << e.pi(N::button_index);
            s.buttons.set(if down { s.buttons.get() | b } else { s.buttons.get() & !b });
        });
    }
    if !e.is(N::InputEventMouseMotion) && !e.pb(N::echo) {
        let hit: Vec<Name> = S
            .with(|s| s.acts.borrow().keys().copied().collect::<Vec<_>>())
            .into_iter()
            .filter(|a| matches(e, *a))
            .collect();
        for a in hit {
            press(a, down);
        }
    }
    S.with(|s| s.handled.set(false));
    let nodes = tree().nodes();
    let stage = |flag: &dyn Fn(&Obj) -> bool, m: Name| {
        for n in nodes.iter().rev() {
            if is_handled() {
                return;
            }
            if n.alive() && flag(n) && n.n().inside.get() && can_process(n) {
                hook(n, m, &[e.into()]);
            }
        }
    };
    stage(&|n| n.n().input.get(), N::_input);
    if is_handled() {
        return;
    }
    if control::gui_event(e) {
        handled();
        return;
    }
    if e.is(N::InputEventKey) {
        stage(&|n| n.n().unhandled_key.get(), N::_unhandled_key_input);
    }
    stage(&|n| n.n().unhandled.get(), N::_unhandled_input);
    if down && e.is(N::InputEventKey) && !is_handled() {
        let k = e.pi(N::physical_keycode);
        S.with(|s| s.walk.set(s.walk.get() | walk_bit(k)));
    }
}
/// Mouse position in a viewport's own coordinates.
pub fn mouse_in(v: &Obj) -> Vector2 {
    let m = S.with(|s| s.mouse.get());
    if std::rc::Rc::ptr_eq(v, &root()) {
        return m;
    }
    match v.n().parent() {
        Some(c) if c.is(N::SubViewportContainer) => {
            let l = crate::canvas::to_viewport(&c).affine_inverse().xform(m);
            if c.pb(N::stretch) {
                l / c.pf(N::stretch_shrink).max(1.0)
            } else {
                l
            }
        }
        _ => m,
    }
}
pub fn mouse() -> Vector2 {
    S.with(|s| s.mouse.get())
}
/// Releases everything, for when the window loses focus.
pub fn release_all() {
    let k: Vec<i64> = S.with(|s| s.keys.borrow().iter().copied().collect());
    for k in k {
        let e = new_object(N::InputEventKey);
        e.put(N::keycode, Int(k));
        e.put(N::physical_keycode, Int(k));
        queue(e);
    }
    let a: Vec<Name> = S.with(|s| s.acts.borrow().iter().filter(|a| a.1.down).map(|a| *a.0).collect());
    for a in a {
        press(a, false);
    }
}

// Singletons

pub fn singleton(m: Name, a: &[Variant]) -> Option<Variant> {
    let act = |i: usize, f: &dyn Fn(&Act) -> f64| S.with(|s| s.acts.borrow().get(&a[i].name()).map_or(0.0, f));
    Some(match m {
        N::is_action_pressed => Bool(act(0, &|x| x.down as i32 as f64) > 0.0),
        N::is_action_just_pressed => Bool(act(0, &|x| (x.down && just(x.on)) as i32 as f64) > 0.0),
        N::is_action_just_released => {
            Bool(act(0, &|x| (!x.down && x.off != (0, 0) && just(x.off)) as i32 as f64) > 0.0)
        }
        N::get_action_strength | N::get_action_raw_strength => Float(act(0, &|x| x.strength as f64)),
        N::get_axis => Float(act(1, &|x| x.strength as f64) - act(0, &|x| x.strength as f64)),
        N::get_vector => {
            let g = |i| act(i, &|x| x.strength as f64) as f32;
            Vector2::new(g(1) - g(0), g(3) - g(2)).limit_length(1.0).into()
        }
        N::action_press => {
            press(a[0].name(), true);
            Nil
        }
        N::action_release => {
            press(a[0].name(), false);
            Nil
        }
        N::is_mouse_button_pressed => Bool(S.with(|s| s.buttons.get() & (1 << a[0].int())) != 0),
        N::get_mouse_button_mask => Int(S.with(|s| s.buttons.get() >> 1)),
        N::is_key_pressed | N::is_key_label_pressed => Bool(S.with(|s| s.keys.borrow().contains(&a[0].int()))),
        N::is_physical_key_pressed => Bool(S.with(|s| s.phys.borrow().contains(&a[0].int()))),
        N::is_anything_pressed => Bool(S.with(|s| !s.keys.borrow().is_empty() || s.buttons.get() != 0)),
        N::parse_input_event => {
            queue(a[0].obj()?.clone());
            Nil
        }
        N::set_default_cursor_shape
        | N::set_custom_mouse_cursor
        | N::warp_mouse
        | N::flush_buffered_events
        | N::set_use_accumulated_input => Nil,
        N::set_mouse_mode => {
            set_mouse_mode(a[0].int());
            Nil
        }
        N::get_mouse_mode => mouse_mode(),
        N::get_connected_joypads => Variant::from(Vec::<Variant>::new()),
        N::get_last_mouse_velocity => Vector2::ZERO.into(),
        N::vibrate_handheld | N::start_joy_vibration => Nil,
        _ => return None,
    })
}
pub fn map_call(m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::has_action => Bool(S.with(|s| s.acts.borrow().contains_key(&a[0].name()))),
        N::add_action => {
            S.with(|s| {
                s.acts.borrow_mut().entry(a[0].name()).or_default();
            });
            Nil
        }
        N::get_actions => S.with(|s| s.acts.borrow().keys().map(|k| (*k).into()).collect::<Vec<Variant>>()).into(),
        N::event_is_action => Bool(matches(a[0].obj()?, a[1].name())),
        N::action_add_event => {
            let e = a[1].obj()?;
            let b = if e.is(N::InputEventKey) {
                if e.pi(N::physical_keycode) != 0 {
                    Bind::Phys(e.pi(N::physical_keycode))
                } else {
                    Bind::Key(e.pi(N::keycode), false)
                }
            } else {
                Bind::Mouse(e.pi(N::button_index))
            };
            S.with(|s| s.acts.borrow_mut().entry(a[0].name()).or_default().binds.push(b));
            Nil
        }
        N::action_get_events => Variant::from(Vec::<Variant>::new()),
        N::erase_action | N::action_erase_events => Nil,
        _ => return None,
    })
}
pub fn mouse_mode() -> Variant {
    Int(S.with(|s| s.mode.get()))
}
pub fn set_mouse_mode(m: i64) {
    S.with(|s| s.mode.set(m));
}
/// Requested window mode: 0 windowed, 3 or 4 fullscreen.
pub fn window_mode() -> i64 {
    S.with(|s| s.window.get())
}
pub fn set_window_mode(m: i64) {
    S.with(|s| s.window.set(m));
}
pub fn take_clipboard() -> Option<String> {
    S.with(|s| s.clip.take())
}
pub fn display(m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::window_set_mode => {
            // The display settings menu decides about fullscreen, so the game's own saved choice is ignored.
            Nil
        }
        N::window_get_mode => Int(window_mode()),
        N::clipboard_set => {
            S.with(|s| *s.clip.borrow_mut() = Some(a[0].str().to_string()));
            Nil
        }
        N::clipboard_get => "".into(),
        N::window_get_size | N::screen_get_size => crate::menu::view().into(),
        N::screen_get_position | N::window_get_position => Vector2i::new(0, 0).into(),
        N::get_primary_screen | N::window_get_current_screen => Int(0),
        N::screen_get_count => Int(1),
        N::is_touchscreen_available | N::has_feature => Bool(false),
        N::get_name => "native".into(),
        N::mouse_set_mode => {
            set_mouse_mode(a[0].int());
            Nil
        }
        N::window_set_title
        | N::cursor_set_shape
        | N::window_set_vsync_mode
        | N::window_set_size
        | N::window_set_position
        | N::virtual_keyboard_show
        | N::virtual_keyboard_hide
        | N::window_set_flag
        | N::screen_set_keep_on => Nil,
        N::screen_get_scale => Float(1.0),
        N::screen_get_dpi => Int(96),
        N::window_is_focused => Bool(true),
        _ => return None,
    })
}

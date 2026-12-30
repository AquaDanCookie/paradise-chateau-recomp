//! Native runtime for the recompiled game: object model, scene tree, rendering, physics, UI and audio.
#![allow(clippy::too_many_arguments, clippy::type_complexity, non_snake_case)]
#[macro_use]
pub mod variant;
pub mod anim;
pub mod app;
pub mod audio;
pub mod builtin;
pub mod camera;
pub mod canvas;
pub mod classdb;
pub mod control;
pub mod coroutine;
pub mod discord;
pub mod files;
pub mod font;
pub mod gen;
pub mod gray;
pub mod image;
pub mod input;
pub mod menu;
pub mod mesh;
pub mod names;
pub mod native;
pub mod nav;
pub mod object;
pub mod ops;
pub mod physics2;
pub mod physics3;
pub mod rand;
pub mod render;
pub mod resource;
pub mod scene;
#[cfg(target_os = "linux")]
pub mod shortcut;
pub mod text;
pub mod texture;
pub mod theme;
pub mod tween;
pub mod update;
pub mod video;

use std::cell::{Cell, RefCell};
use std::time::Instant;

thread_local! {
    static STACK: RefCell<Vec<&'static str>> = const { RefCell::new(vec![]) };
    static SEEN: RefCell<std::collections::HashMap<String, u32>> = RefCell::default();
    static VERBOSE: Cell<bool> = Cell::new(std::env::var_os("PC_VERBOSE").is_some());
    static START: Instant = Instant::now();
    static FIXED: Cell<Option<i64>> = const { Cell::new(None) };
}
pub fn verbose() -> bool {
    VERBOSE.with(|v| v.get())
}
/// The original ships a room-jump menu in its debug builds. Set PC_DEBUG to enable it here.
pub fn debug_menu() -> bool {
    std::env::var_os("PC_DEBUG").is_some_and(|v| !v.is_empty())
}
pub fn game_version() -> &'static str {
    "0.3.5"
}
/// Microseconds since start. Scripted test runs use simulated time so they are repeatable.
pub fn ticks_us() -> i64 {
    FIXED.with(|f| f.get()).unwrap_or_else(|| START.with(|s| s.elapsed().as_micros() as i64))
}
pub fn set_ticks(us: i64) {
    FIXED.with(|f| f.set(Some(us)));
}

pub struct Trace;
/// Records the running script function for error messages.
#[inline]
pub fn trace(s: &'static str) -> Trace {
    STACK.with(|t| t.borrow_mut().push(s));
    Trace
}
impl Drop for Trace {
    #[inline]
    fn drop(&mut self) {
        STACK.with(|t| t.borrow_mut().pop());
    }
}

/// Reports a script or engine error. Repeats of the same message are suppressed.
pub fn err(m: &str) {
    let at = STACK.with(|t| t.borrow().iter().rev().take(3).copied().collect::<Vec<_>>().join(" < "));
    let k = format!("{m} [{at}]");
    let n = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        let n = s.entry(k.clone()).or_default();
        *n += 1;
        *n
    });
    if n <= 2 {
        eprintln!("ERROR: {k}");
    }
}

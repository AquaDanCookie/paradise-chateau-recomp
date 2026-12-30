//! Theora video playback. A worker thread decodes a few frames ahead.
use crate::names::{Name, N};
use crate::native::{Handler, H};
use crate::object::*;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use std::cell::{Cell, RefCell};
#[allow(unused_imports)]
use std::string::String;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::Arc;
use theora_nrp::{ColorMatrix, OgvReader};

struct Pic {
    time: f64,
    px: Vec<u8>,
}
struct Job {
    rx: Receiver<Pic>,
    looped: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub struct Video {
    job: RefCell<Option<Job>>,
    next: RefCell<Option<Pic>>,
    pub frame: RefCell<Option<Vec<u8>>>,
    pub size: Cell<(usize, usize)>,
    pub version: Cell<u32>,
    time: Cell<f64>,
    on: Cell<bool>,
}

pub fn handler(c: Name) -> Option<&'static Handler> {
    static V: Handler = Handler {
        call: Some(call),
        get: Some(|o, n| (n == N::stream_position).then(|| Float(o.ext::<Video>().time.get()))),
        ready: Some(|o| {
            if o.pb(N::autoplay) {
                play(o);
            }
        }),
        exit: Some(|o| {
            *o.ext::<Video>().job.borrow_mut() = None;
        }),
        process: Some(step),
        changed: Some(|o, n| match n {
            N::stream => {
                let v = o.ext::<Video>();
                v.on.set(false);
                *v.job.borrow_mut() = None;
                *v.next.borrow_mut() = None;
                *v.frame.borrow_mut() = None;
            }
            N::loop_ => {
                if let Some(j) = &*o.ext::<Video>().job.borrow() {
                    j.looped.store(o.pb(n), Ordering::Relaxed);
                }
            }
            _ => {}
        }),
        ..H
    };
    (c == N::VideoStreamPlayer).then_some(&V)
}
fn data(o: &Obj) -> Option<Vec<u8>> {
    crate::resource::bytes(&o.po(N::stream)?.ps(N::file))
}
fn play(o: &Obj) {
    let v = o.ext::<Video>();
    let Some(b) = data(o) else { return };
    let Ok(r) = OgvReader::open(std::io::Cursor::new(b.clone())) else {
        crate::err("cannot decode video");
        return;
    };
    let (w, h) = r.picture_dimensions();
    v.size.set((w as usize, h as usize));
    let (looped, stop) = (Arc::new(AtomicBool::new(o.pb(N::loop_))), Arc::new(AtomicBool::new(false)));
    let (tx, rx) = sync_channel(4);
    let (l, s) = (looped.clone(), stop.clone());
    std::thread::spawn(move || {
        let mut base = 0.0;
        let mut r = r;
        loop {
            let i = r.info();
            let (matrix, dt) = (ColorMatrix::for_info(i), i.fps_denominator as f64 / i.fps_numerator.max(1) as f64);
            let mut n = 0u32;
            while let Ok(Some(f)) = r.next_video_frame() {
                let mut px = vec![255; (w * h * 4) as usize];
                if f.picture_rgba_with_matrix(&mut px, w as usize * 4, matrix).is_err() {
                    return;
                }
                if s.load(Ordering::Relaxed) || tx.send(Pic { time: base + n as f64 * dt, px }).is_err() {
                    return;
                }
                n += 1;
            }
            base += n as f64 * dt;
            if n == 0 || !l.load(Ordering::Relaxed) {
                return;
            }
            match OgvReader::open(std::io::Cursor::new(b.clone())) {
                Ok(x) => r = x,
                Err(_) => return,
            }
        }
    });
    *v.job.borrow_mut() = Some(Job { rx, looped, stop });
    *v.next.borrow_mut() = None;
    v.time.set(0.0);
    v.on.set(true);
}
fn step(o: &Obj, d: f64) {
    if !o.has_ext() {
        return;
    }
    let v = o.ext::<Video>();
    if !v.on.get() || o.pb(N::paused) {
        return;
    }
    let t = v.time.get() + d * o.p(N::speed_scale).float();
    v.time.set(t);
    let mut ended = false;
    {
        let job = v.job.borrow();
        let Some(j) = &*job else { return };
        let mut next = v.next.borrow_mut();
        loop {
            if next.is_none() {
                *next = match j.rx.try_recv() {
                    Ok(p) => Some(p),
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        None
                    }
                    Err(TryRecvError::Empty) => {
                        if v.frame.borrow().is_none() || crate::app::scripted() {
                            match j.rx.recv() {
                                Ok(p) => Some(p),
                                Err(_) => {
                                    ended = true;
                                    None
                                }
                            }
                        } else {
                            None
                        }
                    }
                };
            }
            match next.take() {
                Some(p) if p.time <= t => {
                    *v.frame.borrow_mut() = Some(p.px);
                    v.version.set(v.version.get() + 1);
                }
                p => {
                    *next = p;
                    break;
                }
            }
        }
    }
    if ended {
        v.on.set(false);
        *v.job.borrow_mut() = None;
        emit(o, N::finished, &[]);
    }
}
pub fn size(o: &Obj) -> Vector2 {
    let v = o.ext::<Video>();
    let (w, h) = v.size.get();
    Vector2::new(w as f32, h as f32)
}
pub fn texture_size(t: &Obj) -> Vector2 {
    t.po(N::player).map_or(Vector2::ZERO, |p| size(&p))
}
fn call(o: &Obj, m: Name, _: &[Variant]) -> Option<Variant> {
    let v = o.ext::<Video>();
    Some(match m {
        N::play => {
            play(o);
            Nil
        }
        N::stop => {
            v.on.set(false);
            *v.job.borrow_mut() = None;
            v.time.set(0.0);
            Nil
        }
        N::is_playing => Bool(v.on.get()),
        N::get_stream_name => "".into(),
        N::get_stream_length => {
            let b = data(o)?;
            let l = OgvReader::open(std::io::Cursor::new(b)).ok()?.duration_seconds().ok()??;
            Float(l)
        }
        N::get_video_texture => {
            if let Some(t) = o.stored(N::video_texture) {
                return Some(t);
            }
            let t = new_object(N::VideoTexture);
            t.put(N::player, o.into());
            o.put(N::video_texture, (&t).into());
            t.into()
        }
        _ => return None,
    })
}

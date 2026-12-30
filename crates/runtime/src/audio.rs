//! Audio players and the mixer. Voices are mixed on the device thread; players only post changes.
use crate::err;
use crate::names::{Name, N};
use crate::native::{gx, Handler, H};
use crate::object::*;
use crate::scene::can_process;
#[allow(unused_imports)]
use crate::variant::{
    Aabb, Basis, Color, Plane, Quaternion, Rect2, Rect2i, Transform2D, Transform3D, Vector2, Vector2i, Vector3,
    Vector3i, Vector4,
};
use crate::variant::{Variant::*, *};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use nanomp3_core as mp3;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
#[allow(unused_imports)]
use std::string::String;
use std::sync::{Arc, Mutex};

type Frame = [f32; 2];
enum Src {
    Mp3 { data: Arc<[u8]>, dec: Box<mp3::Decoder>, at: usize, start: usize, buf: VecDeque<Frame>, looped: bool },
    Pcm { data: Arc<[Frame]>, at: usize, lp: Option<(usize, usize)> },
    Gen(VecDeque<Frame>),
}
struct Voice {
    src: Src,
    rate: f64,
    frac: f64,
    hist: [Frame; 4],
    gain: Frame,
    now: Frame,
    shelf: f32,
    lp: Frame,
    pitch: f64,
    paused: bool,
    done: bool,
    fade: Option<f32>,
    played: u64,
    bus: usize,
}
struct Bus {
    name: Name,
    db: f32,
    mute: bool,
}
#[derive(Default)]
struct Mixer {
    voices: FxHashMap<u64, Voice>,
    rate: f64,
    bus: Vec<f32>,
}

const MAX: usize = 1152;
impl Src {
    fn next(&mut self) -> Option<Frame> {
        match self {
            Src::Gen(q) => Some(q.pop_front().unwrap_or([0.0; 2])),
            Src::Pcm { data, at, lp } => {
                if let Some((b, e)) = lp {
                    if *at >= *e {
                        *at = *b;
                    }
                }
                let f = data.get(*at).copied()?;
                *at += 1;
                Some(f)
            }
            Src::Mp3 { data, dec, at, start, buf, looped } => {
                let mut wraps = 0;
                while buf.is_empty() {
                    let mut pcm = [0f32; MAX * 2];
                    let (n, r) = dec.decode(&data[(*at).min(data.len())..], &mut pcm);
                    *at += n;
                    match r {
                        Ok(i) => {
                            let c = i.channels.num() as usize;
                            for k in 0..i.samples_produced {
                                buf.push_back([pcm[k * c], pcm[k * c + c - 1]]);
                            }
                        }
                        Err(_) if n > 0 => {}
                        Err(_) => {
                            if !*looped || wraps > 0 {
                                return None;
                            }
                            wraps += 1;
                            *at = *start;
                            **dec = mp3::Decoder::new();
                        }
                    }
                }
                buf.pop_front()
            }
        }
    }
}
impl Mixer {
    fn mix(&mut self, out: &mut [Frame]) {
        let k = 1.0 - (-1.0 / (0.005 * self.rate as f32)).exp();
        for v in self.voices.values_mut() {
            if v.paused || v.done {
                continue;
            }
            let bus = self.bus.get(v.bus).copied().unwrap_or(1.0);
            let step = v.rate * v.pitch / self.rate;
            for o in out.iter_mut() {
                while v.frac >= 1.0 {
                    v.frac -= 1.0;
                    match v.src.next() {
                        Some(f) => {
                            v.hist = [v.hist[1], v.hist[2], v.hist[3], f];
                            v.played += 1;
                        }
                        None => {
                            v.done = true;
                            break;
                        }
                    }
                }
                if v.done {
                    break;
                }
                let t = v.frac as f32;
                for c in 0..2 {
                    v.now[c] += (v.gain[c] * bus - v.now[c]) * k;
                    let [a, b, d, e] = v.hist.map(|h| h[c]);
                    let s = b + 0.5 * t * (d - a + t * (2.0 * a - 5.0 * b + 4.0 * d - e + t * (3.0 * (b - d) + e - a)));
                    // One-pole split: distant sounds lose their highs.
                    v.lp[c] += (s - v.lp[c]) * 0.45;
                    o[c] += (v.lp[c] + (s - v.lp[c]) * v.shelf) * v.now[c] * v.fade.unwrap_or(1.0);
                }
                if let Some(f) = &mut v.fade {
                    *f -= 1.0 / (0.01 * self.rate as f32);
                    if *f <= 0.0 {
                        v.done = true;
                        break;
                    }
                }
                v.frac += step;
            }
        }
        for o in out {
            for s in o {
                *s = s.clamp(-1.0, 1.0);
            }
        }
    }
}

struct Out {
    mix: Arc<Mutex<Mixer>>,
    stream: RefCell<Option<cpal::Stream>>,
    buses: RefCell<Vec<Bus>>,
    idle: Cell<f64>,
}
thread_local! { static OUT: Out = open(); static NEXT: Cell<u64> = const { Cell::new(1) }; static PCM: RefCell<FxHashMap<u64, Arc<[Frame]>>> = RefCell::default(); static MP3: RefCell<FxHashMap<u64, Arc<[u8]>>> = RefCell::default(); }
fn open() -> Out {
    let mix = Arc::new(Mutex::new(Mixer { rate: 44100.0, bus: vec![1.0; 4], ..Default::default() }));
    let stream = if std::env::var_os("PC_MUTE").is_some() {
        None
    } else {
        let m = mix.clone();
        (|| -> Result<cpal::Stream, String> {
            let e = |e: &dyn std::fmt::Display| e.to_string();
            let d = cpal::default_host().default_output_device().ok_or("no output device")?;
            let c = d.default_output_config().map_err(|x| e(&x))?;
            let ch = c.channels() as usize;
            m.lock().unwrap().rate = c.sample_rate().0 as f64;
            let mut buf: Vec<Frame> = vec![];
            let s = d
                .build_output_stream(
                    &cpal::StreamConfig {
                        channels: c.channels(),
                        sample_rate: c.sample_rate(),
                        buffer_size: cpal::BufferSize::Default,
                    },
                    move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                        let n = out.len() / ch;
                        buf.clear();
                        buf.resize(n, [0.0; 2]);
                        if let Ok(mut m) = m.lock() {
                            m.mix(&mut buf);
                        }
                        for (o, f) in out.chunks_exact_mut(ch).zip(&buf) {
                            if ch == 1 {
                                o[0] = (f[0] + f[1]) * 0.5;
                            } else {
                                o[0] = f[0];
                                o[1] = f[1];
                                o[2..].fill(0.0);
                            }
                        }
                    },
                    |e| eprintln!("audio: {e}"),
                    None,
                )
                .map_err(|x| e(&x))?;
            s.play().map_err(|x| e(&x))?;
            Ok(s)
        })()
        .map_err(|e| eprintln!("audio disabled: {e}"))
        .ok()
    };
    let buses = ["Master", "Music", "Ambience", "SFX"]
        .map(|n| Bus { name: crate::names::name(n), db: 0.0, mute: false })
        .into();
    Out { mix, stream: RefCell::new(stream), buses: RefCell::new(buses), idle: Cell::new(0.0) }
}
/// Closes the device. Leaving that to thread-local cleanup aborts on Windows.
pub fn close() {
    OUT.with(|o| o.stream.take());
}
fn with<R>(f: impl FnOnce(&mut Mixer) -> R) -> R {
    OUT.with(|o| f(&mut o.mix.lock().unwrap()))
}
fn lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

// Streams

fn pcm(o: &Obj) -> Arc<[Frame]> {
    if let Some(p) = PCM.with(|p| p.borrow().get(&o.id).cloned()) {
        return p;
    }
    let b = match o.p(N::data) {
        PackedByteArray(b) => b.borrow().clone(),
        _ => vec![],
    };
    let st = o.pb(N::stereo);
    let mono: Vec<f32> = match o.pi(N::format) {
        0 => b.iter().map(|s| *s as i8 as f32 / 128.0).collect(),
        1 => b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
        3 => qoa(&b),
        f => {
            err(&format!("wav format {f} is not supported"));
            vec![]
        }
    };
    let v: Arc<[Frame]> = if st || (o.pi(N::format) == 3 && b.get(8) == Some(&2)) {
        mono.chunks_exact(2).map(|c| [c[0], c[1]]).collect()
    } else {
        mono.iter().map(|s| [*s, *s]).collect()
    };
    PCM.with(|p| p.borrow_mut().insert(o.id, v.clone()));
    v
}
/// Quite OK Audio decoder, producing interleaved samples.
fn qoa(b: &[u8]) -> Vec<f32> {
    const Q: [i32; 16] = [1, 7, 21, 45, 84, 138, 211, 304, 421, 562, 731, 928, 1157, 1419, 1715, 2048];
    const D: [f32; 8] = [0.75, -0.75, 2.5, -2.5, 4.5, -4.5, 7.0, -7.0];
    let be = |o: usize, n: usize| b.get(o..o + n).map_or(0u64, |s| s.iter().fold(0, |v, x| v << 8 | *x as u64));
    let mut out = vec![];
    if b.get(..4) != Some(b"qoaf") {
        return out;
    }
    let mut p = 8;
    while p + 8 <= b.len() {
        let (ch, len, size) = (b[p] as usize, be(p + 4, 2) as usize, be(p + 6, 2) as usize);
        if ch == 0 || size == 0 {
            break;
        }
        let mut q = p + 8;
        let mut lms: Vec<([i32; 4], [i32; 4])> = (0..ch)
            .map(|_| {
                let h = std::array::from_fn(|i| be(q + i * 2, 2) as i16 as i32);
                let w = std::array::from_fn(|i| be(q + 8 + i * 2, 2) as i16 as i32);
                q += 16;
                (h, w)
            })
            .collect();
        let base = out.len();
        out.resize(base + len * ch, 0.0);
        for s in (0..len).step_by(20) {
            for c in 0..ch {
                let mut v = be(q, 8);
                q += 8;
                let sf = Q[(v >> 60) as usize];
                v <<= 4;
                let (h, w) = &mut lms[c];
                for i in s..(s + 20).min(len) {
                    let pred = (0..4).map(|k| h[k].wrapping_mul(w[k])).fold(0i32, |a, b| a.wrapping_add(b)) >> 13;
                    let d = D[(v >> 61) as usize] * sf as f32;
                    let d = d.round() as i32;
                    v <<= 3;
                    let r = (pred + d).clamp(-32768, 32767);
                    out[base + i * ch + c] = r as f32 / 32768.0;
                    let e = d >> 4;
                    for k in 0..4 {
                        w[k] += if h[k] < 0 { -e } else { e };
                    }
                    *h = [h[1], h[2], h[3], r];
                }
            }
        }
        p += size;
    }
    out
}
fn source(s: &Obj, from: f64) -> Option<(Src, f64)> {
    match s.class.name {
        N::AudioStreamMP3 => {
            let data = MP3.with(|m| {
                m.borrow_mut()
                    .entry(s.id)
                    .or_insert_with(|| match s.p(N::data) {
                        PackedByteArray(b) => b.borrow().as_slice().into(),
                        _ => Arc::from(&[][..]),
                    })
                    .clone()
            });
            let mut dec = Box::new(mp3::Decoder::new());
            let mut pcm = [0f32; MAX * 2];
            let (mut at, mut rate, mut skip) = (0, 44100.0, 0u64);
            // The first frame gives the sample rate. Seeking decodes forward from the start.
            loop {
                let (n, r) = dec.decode(&data[at..], &mut pcm);
                match r {
                    Ok(i) => {
                        rate = i.sample_rate as f64;
                        if (skip + i.samples_produced as u64) as f64 > from * rate {
                            break;
                        }
                        skip += i.samples_produced as u64;
                        at += n;
                    }
                    Err(_) if n > 0 => at += n,
                    Err(_) => break,
                }
            }
            if at == 0 {
                *dec = mp3::Decoder::new();
            }
            Some((Src::Mp3 { data, dec, at, start: 0, buf: VecDeque::new(), looped: s.pb(N::loop_) }, rate))
        }
        N::AudioStreamWAV => {
            let d = pcm(s);
            let r = s.p(N::mix_rate).float();
            let e = s.pi(N::loop_end) as usize;
            let lp = (s.pi(N::loop_mode) != 0)
                .then(|| (s.pi(N::loop_begin) as usize, if e == 0 { d.len() } else { e.min(d.len()) }))
                .filter(|l| l.1 > l.0);
            Some((Src::Pcm { at: (from * r) as usize, data: d, lp }, r))
        }
        N::AudioStreamGenerator => Some((Src::Gen(VecDeque::new()), s.p(N::mix_rate).float())),
        n => {
            err(&format!("audio stream {n} is not supported"));
            None
        }
    }
}
fn length(s: &Obj) -> f64 {
    match s.class.name {
        N::AudioStreamWAV => pcm(s).len() as f64 / s.p(N::mix_rate).float(),
        N::AudioStreamMP3 => {
            let PackedByteArray(b) = s.p(N::data) else { return 0.0 };
            let b = b.borrow();
            let mut d = mp3::Decoder::new();
            let mut pcm = [0f32; MAX * 2];
            let (mut at, mut t) = (0, 0.0);
            loop {
                let (n, r) = d.decode(&b[at..], &mut pcm);
                at += n;
                match r {
                    Ok(i) => t += i.samples_produced as f64 / i.sample_rate as f64,
                    Err(_) if n > 0 => {}
                    Err(_) => return t,
                }
            }
        }
        _ => 0.0,
    }
}

// Players

#[derive(Default)]
struct Player {
    voices: RefCell<Vec<u64>>,
    start: Cell<f64>,
    rate: Cell<f64>,
}
pub fn handler(c: Name) -> Option<&'static Handler> {
    static P: Handler = Handler {
        call: Some(player_call),
        get: Some(player_get),
        set: Some(player_set),
        changed: Some(|o, _| push(o)),
        ready: Some(|o| {
            if o.pb(N::autoplay) {
                play(o, 0.0);
            }
        }),
        exit: Some(stop),
        process: Some(step),
        ..H
    };
    static S: Handler = Handler { call: Some(|o, m, _| (m == N::get_length).then(|| Float(length(o)))), ..H };
    static G: Handler = Handler { call: Some(gen_call), ..H };
    Some(match c {
        N::AudioStreamPlayer | N::AudioStreamPlayer3D | N::AudioStreamPlayer2D => &P,
        N::AudioStream => &S,
        N::AudioStreamGeneratorPlayback => &G,
        _ => return None,
    })
}
fn gains(o: &Obj) -> (Frame, f32) {
    let db = o.pf(N::volume_db);
    if !o.is(N::AudioStreamPlayer3D) {
        let g = lin(db);
        return ([g, g], 1.0);
    }
    let Some(cam) = crate::camera::main_camera() else { return ([0.0; 2], 1.0) };
    let rel = crate::camera::camera_xf(&cam).affine_inverse().xform(gx(o).origin);
    let (dist, max) = (rel.length(), o.pf(N::max_distance));
    if max > 0.0 && dist > max {
        return ([0.0; 2], 1.0);
    }
    let att = match o.pi(N::attenuation_model) {
        0 => -20.0 * (dist / o.pf(N::unit_size) + 1e-5).log10(),
        1 => -20.0 * ((dist / o.pf(N::unit_size)).powi(2) + 1e-5).log10(),
        2 => -20.0 * (dist / o.pf(N::unit_size) + 1e-5).ln(),
        _ => 0.0,
    };
    let mut m = lin((att + db).min(o.pf(N::max_db)));
    if max > 0.0 {
        m *= (1.0 - dist / max).max(0.0);
    }
    let g = (1.0 - o.pf(N::panning_strength) * 0.5).powi(2).clamp(0.0, 1.0);
    let f = (1.0 - g) / (1.0 + g);
    let flat = (rel.x * rel.x + rel.z * rel.z).sqrt();
    let c = (rel.x / if flat == 0.0 { 1.0 } else { flat }).clamp(-1.0, 1.0) * f;
    (
        [m * ((1.0 - c) / 2.0).sqrt(), m * ((1.0 + c) / 2.0).sqrt()],
        lin((1.0 - m.min(1.0)) * o.pf(N::attenuation_filter_db)),
    )
}
fn bus(o: &Obj) -> usize {
    let n = o.p(N::bus).name();
    OUT.with(|x| x.buses.borrow().iter().position(|b| b.name == n).unwrap_or(0))
}
fn play(o: &Obj, from: f64) {
    let Some(s) = o.po(N::stream) else { return };
    let Some((src, rate)) = source(&s, from) else { return };
    let p = o.ext::<Player>();
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let (gain, shelf) = gains(o);
    let b = bus(o);
    p.start.set(from);
    p.rate.set(rate);
    let poly = o.pi(N::max_polyphony).max(1) as usize;
    let mut v = p.voices.borrow_mut();
    with(|m| {
        while v.len() >= poly {
            if let Some(x) = m.voices.get_mut(&v.remove(0)) {
                x.fade = Some(1.0);
            }
        }
        let now = m.bus.get(b).map_or(gain, |g| gain.map(|x| x * g));
        m.voices.insert(
            id,
            Voice {
                src,
                rate,
                frac: 4.0,
                hist: [[0.0; 2]; 4],
                gain,
                now,
                shelf,
                lp: [0.0; 2],
                pitch: o.p(N::pitch_scale).float(),
                paused: o.pb(N::stream_paused) || !can_process(o),
                done: false,
                fade: None,
                played: 0,
                bus: b,
            },
        );
    });
    v.push(id);
}
fn stop(o: &Obj) {
    if !o.has_ext() {
        return;
    }
    let v = o.ext::<Player>().voices.take();
    with(|m| {
        for i in v {
            if let Some(x) = m.voices.get_mut(&i) {
                x.fade = Some(1.0);
                x.paused = false;
            }
        }
    });
}
fn push(o: &Obj) {
    if !o.has_ext() {
        return;
    }
    let p = o.ext::<Player>();
    let v = p.voices.borrow();
    if v.is_empty() {
        return;
    }
    let (gain, shelf) = gains(o);
    let (b, pitch, paused) = (bus(o), o.p(N::pitch_scale).float(), o.pb(N::stream_paused) || !can_process(o));
    with(|m| {
        for i in v.iter() {
            if let Some(x) = m.voices.get_mut(i) {
                (x.gain, x.shelf, x.bus, x.pitch, x.paused) = (gain, shelf, b, pitch, paused);
            }
        }
    });
}
fn step(o: &Obj, _: f64) {
    if !o.has_ext() {
        return;
    }
    let p = o.ext::<Player>();
    if p.voices.borrow().is_empty() {
        return;
    }
    push(o);
    let gone = with(|m| {
        let mut v = p.voices.borrow_mut();
        let n = v.len();
        v.retain(|i| m.voices.get(i).is_some_and(|x| !x.done));
        n > 0 && v.is_empty()
    });
    if gone {
        emit(o, N::finished, &[]);
    }
}
/// Drops finished voices, and keeps time moving when there is no audio device.
pub fn update(delta: f64) {
    OUT.with(|o| {
        let mut m = o.mix.lock().unwrap();
        if o.stream.borrow().is_none() {
            let t = o.idle.get() + delta * m.rate;
            let n = t.floor();
            o.idle.set(t - n);
            let mut b = vec![[0.0; 2]; n as usize];
            m.mix(&mut b);
        }
        m.voices.retain(|_, v| !(v.done && v.fade.is_some()));
    });
}
fn position(o: &Obj) -> f64 {
    let p = o.ext::<Player>();
    let v = p.voices.borrow();
    let n = v.last().map_or(0, |i| with(|m| m.voices.get(i).map_or(0, |x| x.played)));
    if v.is_empty() {
        0.0
    } else {
        p.start.get() + n as f64 / p.rate.get().max(1.0)
    }
}
fn player_get(o: &Obj, n: Name) -> Option<Variant> {
    Some(match n {
        N::playing => Bool(!o.ext::<Player>().voices.borrow().is_empty()),
        N::volume_linear => lin(o.pf(N::volume_db)).into(),
        _ => return None,
    })
}
fn player_set(o: &Obj, n: Name, v: &Variant) -> bool {
    match n {
        N::playing => {
            if v.truthy() {
                if o.n().inside.get() {
                    play(o, 0.0);
                } else {
                    o.put(N::autoplay, Bool(true));
                }
            } else {
                stop(o)
            }
        }
        N::volume_linear => {
            o.put(N::volume_db, Float(v.float().max(1e-10).log10() * 20.0));
            push(o);
        }
        N::stream => {
            stop(o);
            return false;
        }
        _ => return false,
    }
    true
}
fn player_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    Some(match m {
        N::play => {
            play(o, a.first().map_or(0.0, |v| v.float()));
            Nil
        }
        N::stop => {
            stop(o);
            Nil
        }
        N::seek => {
            let on = !o.ext::<Player>().voices.borrow().is_empty();
            if on {
                stop(o);
                play(o, a[0].float());
            }
            Nil
        }
        N::is_playing => player_get(o, N::playing)?,
        N::get_playback_position => Float(position(o)),
        N::has_stream_playback => player_get(o, N::playing)?,
        N::get_stream_playback => {
            let v = *o.ext::<Player>().voices.borrow().last()?;
            let p = new_object(N::AudioStreamGeneratorPlayback);
            p.put(N::voice, Int(v as i64));
            p.put(
                N::capacity,
                Int((o.po(N::stream)?.p(N::buffer_length).float() * o.po(N::stream)?.p(N::mix_rate).float()) as i64),
            );
            p.into()
        }
        _ => return None,
    })
}
fn gen_call(o: &Obj, m: Name, a: &[Variant]) -> Option<Variant> {
    let (id, cap) = (o.pi(N::voice) as u64, o.pi(N::capacity) as usize);
    with(|x| {
        let Some(Voice { src: Src::Gen(q), .. }) = x.voices.get_mut(&id) else { return Some(Int(0)) };
        Some(match m {
            N::get_frames_available => Int(cap.saturating_sub(q.len()) as i64),
            N::push_frame => {
                let v = a[0].vec2();
                if q.len() < cap {
                    q.push_back([v.x, v.y]);
                }
                Bool(true)
            }
            N::can_push_buffer => Bool(q.len() + a[0].int() as usize <= cap),
            N::push_buffer => {
                if let PackedVector2Array(b) = &a[0] {
                    q.extend(b.borrow().iter().map(|v| [v.x, v.y]));
                }
                Bool(true)
            }
            N::clear_buffer => {
                q.clear();
                Nil
            }
            N::get_skips => Int(0),
            _ => return None,
        })
    })
}
pub fn server(m: Name, a: &[Variant]) -> Option<Variant> {
    OUT.with(|o| {
        let mut b = o.buses.borrow_mut();
        let i = a.first().map_or(0, |v| v.int()) as usize;
        let r = match m {
            N::get_bus_index => {
                let n = a[0].name();
                return Some(Int(b.iter().position(|x| x.name == n).map_or(-1, |i| i as i64)));
            }
            N::get_bus_count => return Some(Int(b.len() as i64)),
            N::get_bus_name => return Some(b.get(i)?.name.as_str().into()),
            N::get_bus_volume_db => return Some(b.get(i)?.db.into()),
            N::get_bus_volume_linear => return Some(lin(b.get(i)?.db).into()),
            N::is_bus_mute => return Some(Bool(b.get(i)?.mute)),
            N::set_bus_volume_db => {
                b.get_mut(i)?.db = a[1].f32();
                Nil
            }
            N::set_bus_volume_linear => {
                b.get_mut(i)?.db = a[1].f32().max(1e-10).log10() * 20.0;
                Nil
            }
            N::set_bus_mute => {
                b.get_mut(i)?.mute = a[1].truthy();
                Nil
            }
            N::get_mix_rate => return Some(Float(o.mix.lock().unwrap().rate)),
            N::get_output_latency | N::get_time_since_last_mix | N::get_time_to_next_mix => return Some(Float(0.0)),
            _ => return None,
        };
        let g = |x: &Bus| if x.mute { 0.0 } else { lin(x.db) };
        let master = g(&b[0]);
        o.mix.lock().unwrap().bus =
            b.iter().enumerate().map(|(i, x)| if i == 0 { master } else { g(x) * master }).collect();
        Some(r)
    })
}

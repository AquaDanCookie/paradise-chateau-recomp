//! PCG32 random numbers, bit for bit the engine's, so seeded layouts come out the same.
use crate::names::N;
use crate::native::{Handler, H};
use crate::variant::{Variant, Variant::*};
use std::cell::Cell;

const INC: u64 = 1442695040888963407;

pub struct Pcg {
    state: Cell<u64>,
    seed: Cell<u64>,
}
impl Default for Pcg {
    fn default() -> Self {
        let p = Self { state: Cell::new(0), seed: Cell::new(0) };
        p.seed(clock());
        p
    }
}
impl Pcg {
    pub fn seed(&self, s: u64) {
        self.seed.set(s);
        self.state.set(0);
        self.next();
        self.state.set(self.state.get().wrapping_add(s));
        self.next();
    }
    pub fn next(&self) -> u32 {
        let s = self.state.get();
        self.state.set(s.wrapping_mul(6364136223846793005).wrapping_add(INC << 1 | 1));
        ((((s >> 18) ^ s) >> 27) as u32).rotate_right((s >> 59) as u32)
    }
    fn below(&self, n: u32) -> u32 {
        let least = n.wrapping_neg() % n;
        loop {
            let r = self.next();
            if r >= least {
                return r % n;
            }
        }
    }
    pub fn single(&self) -> f64 {
        let e = self.next();
        if e == 0 {
            return 0.0;
        }
        ((self.next() | 0x8000_0001) as f32 as f64) * 2f64.powi(-32 - e.leading_zeros() as i32)
    }
    pub fn double(&self) -> f64 {
        let e = self.next();
        if e == 0 {
            return 0.0;
        }
        let m = (self.next() as u64) << 32 | self.next() as u64 | 0x8000_0000_0000_0001;
        m as f64 * 2f64.powi(-64 - e.leading_zeros() as i32)
    }
    pub fn range(&self, a: i64, b: i64) -> i64 {
        let (lo, hi) = (a.min(b), a.max(b));
        if lo == hi {
            return lo;
        }
        let d = (hi - lo) as u32;
        lo + if d == u32::MAX { self.next() } else { self.below(d + 1) } as i64
    }
}
fn clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

thread_local!(static SHARED: Pcg = Pcg::default());
pub fn with<T>(f: impl FnOnce(&Pcg) -> T) -> T {
    SHARED.with(f)
}
pub fn seed(s: u64) {
    with(|p| p.seed(s))
}
pub fn next() -> u32 {
    with(Pcg::next)
}
/// The global `randf()`. Unlike the generator class it uses a single draw.
pub fn unit() -> f64 {
    (next() as f32 / u32::MAX as f32) as f64
}

/// The `RandomNumberGenerator` class.
pub static GENERATOR: Handler = Handler {
    call: Some(|o, m, a| {
        let p = o.ext::<Pcg>();
        Some(match m {
            N::randi => Int(p.next() as i64),
            N::randf => Float(p.single()),
            N::randf_range => {
                let (x, y) = (a[0].f32(), a[1].f32());
                Float((p.single() as f32 * (y - x) + x) as f64)
            }
            N::randi_range => Int(p.range(a[0].int(), a[1].int())),
            N::randomize => {
                p.seed(clock());
                Nil
            }
            _ => return None,
        })
    }),
    get: Some(|o, n| {
        let p = o.ext::<Pcg>();
        Some(match n {
            N::seed => Int(p.seed.get() as i64),
            N::state => Int(p.state.get() as i64),
            _ => return None,
        })
    }),
    set: Some(|o, n, v: &Variant| {
        let p = o.ext::<Pcg>();
        match n {
            N::seed => p.seed(v.int() as u64),
            N::state => p.state.set(v.int() as u64),
            _ => return false,
        }
        true
    }),
    ..H
};

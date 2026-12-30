//! Glyph coverage, ported from FreeType's smooth rasterizer so letters come out with the same pixels.
//! Copyright 2000-2025 by David Turner, Robert Wilhelm, and Werner Lemberg (The FreeType Project).
use std::collections::BTreeMap;

const ONE: i64 = 256;
type Point = (i64, i64);

/// 8-bit coverage, top row first. `top` counts rows above the baseline.
pub struct Bitmap {
    pub px: Vec<u8>,
    pub w: usize,
    pub h: usize,
    pub left: i32,
    pub top: i32,
}
#[derive(Default)]
struct Cell {
    area: i64,
    cover: i64,
}
/// Collects an outline given in 26.6 fixed point, y up.
#[derive(Default)]
pub struct Raster {
    at: Point,
    start: Point,
    cells: BTreeMap<(i64, i64), Cell>,
}

fn up(p: Point) -> Point {
    (p.0 * 4, p.1 * 4)
}
impl Raster {
    fn add(&mut self, ex: i64, ey: i64, d: i64, f: i64) {
        let c = self.cells.entry((ey, ex)).or_default();
        c.cover += d;
        c.area += d * f;
    }
    pub fn move_to(&mut self, p: Point) {
        self.close();
        self.at = up(p);
        self.start = self.at;
    }
    pub fn line_to(&mut self, p: Point) {
        self.line(up(p));
    }
    pub fn close(&mut self) {
        self.line(self.start);
    }
    fn line(&mut self, to: Point) {
        let (from, _) = (self.at, self.at = to);
        let (mut ex, mut ey) = (from.0 >> 8, from.1 >> 8);
        let (ex2, ey2) = (to.0 >> 8, to.1 >> 8);
        let (mut fx, mut fy) = (from.0 & 255, from.1 & 255);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        if dy == 0 {
            return;
        }
        if dx == 0 {
            while ey != ey2 {
                let (end, next) = if dy > 0 { (ONE, 0) } else { (0, ONE) };
                self.add(ex, ey, end - fy, fx * 2);
                fy = next;
                ey += dy.signum();
            }
        } else if ex != ex2 || ey != ey2 {
            // The engine divides by multiplying with a truncated reciprocal; keep its rounding.
            let rx = if ex != ex2 { 0xFFFF_FFFFi64 / dx } else { 0 };
            let ry = if ey != ey2 { 0xFFFF_FFFFi64 / dy } else { 0 };
            let div = |a: i64, r: i64| ((a as u64).wrapping_mul(r as u64) >> 32) as i32 as i64;
            let mut prod = dx * fy - dy * fx;
            while ex != ex2 || ey != ey2 {
                if prod - dx * ONE > 0 && prod <= 0 {
                    let y = div(-prod, -rx);
                    prod -= dy * ONE;
                    self.add(ex, ey, y - fy, fx);
                    (fx, fy) = (ONE, y);
                    ex -= 1;
                } else if prod - dx * ONE + dy * ONE > 0 && prod - dx * ONE <= 0 {
                    prod -= dx * ONE;
                    let x = div(-prod, ry);
                    self.add(ex, ey, ONE - fy, fx + x);
                    (fx, fy) = (x, 0);
                    ey += 1;
                } else if prod + dy * ONE >= 0 && prod - dx * ONE + dy * ONE <= 0 {
                    prod += dy * ONE;
                    let y = div(prod, rx);
                    self.add(ex, ey, y - fy, fx + ONE);
                    (fx, fy) = (0, y);
                    ex += 1;
                } else {
                    let x = div(prod, -ry);
                    prod += dx * ONE;
                    self.add(ex, ey, -fy, fx + x);
                    (fx, fy) = (x, ONE);
                    ey -= 1;
                }
            }
        }
        self.add(ex, ey, (to.1 & 255) - fy, fx + (to.0 & 255));
    }
    pub fn quad_to(&mut self, c: Point, p: Point) {
        let (p0, p1, p2) = (self.at, up(c), up(p));
        let b = (p1.0 - p0.0, p1.1 - p0.1);
        let a = (p2.0 - p1.0 - b.0, p2.1 - p1.1 - b.1);
        let mut d = a.0.abs().max(a.1.abs());
        if d <= ONE / 4 {
            return self.line(p2);
        }
        let mut shift = 16;
        while d > ONE / 4 {
            d >>= 2;
            shift -= 1;
        }
        let (mut rx, mut ry) = (a.0 << (shift * 2), a.1 << (shift * 2));
        let (mut qx, mut qy) = ((b.0 << (shift + 17)) + rx, (b.1 << (shift + 17)) + ry);
        rx *= 2;
        ry *= 2;
        let (mut x, mut y) = (p0.0 << 32, p0.1 << 32);
        for _ in 0..0x10000 >> shift {
            x += qx;
            y += qy;
            qx += rx;
            qy += ry;
            self.line((x >> 32, y >> 32));
        }
    }
    pub fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) {
        self.cubic([self.at, up(c1), up(c2), up(p)]);
    }
    fn cubic(&mut self, [a, b, c, d]: [Point; 4]) {
        let far =
            |a: i64, b: i64, c: i64, d: i64| (2 * d - 3 * c + a).abs() > ONE / 2 || (d - 3 * b + 2 * a).abs() > ONE / 2;
        if !far(a.0, b.0, c.0, d.0) && !far(a.1, b.1, c.1, d.1) {
            return self.line(d);
        }
        let split = |a: i64, b: i64, c: i64, d: i64| {
            let (ab, bc, cd) = (a + b, b + c, c + d);
            [ab >> 1, (ab + bc) >> 2, (ab + bc + bc + cd) >> 3, (bc + cd) >> 2, cd >> 1]
        };
        let (x, y) = (split(a.0, b.0, c.0, d.0), split(a.1, b.1, c.1, d.1));
        let m = |i: usize| (x[i], y[i]);
        self.cubic([a, m(0), m(1), m(2)]);
        self.cubic([m(2), m(3), m(4), d]);
    }
    pub fn finish(mut self) -> Option<Bitmap> {
        self.close();
        self.cells.retain(|_, c| c.area != 0 || c.cover != 0);
        let (y0, y1) = (self.cells.keys().next()?.0, self.cells.keys().next_back()?.0);
        let (x0, x1) = (self.cells.keys().map(|k| k.1).min()?, self.cells.keys().map(|k| k.1).max()?);
        let (w, h) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
        let level = |area: i64| {
            let c = area >> 9;
            (if c < 0 { !c } else { c }).min(255) as u8
        };
        let mut px = vec![0; w * h];
        for (r, row) in px.chunks_exact_mut(w).enumerate() {
            let y = y1 - r as i64;
            let (mut x, mut cover) = (x0, 0);
            for ((_, cx), c) in self.cells.range((y, i64::MIN)..=(y, i64::MAX)) {
                row[(x - x0) as usize..(cx - x0) as usize].fill(level(cover));
                cover += c.cover * ONE * 2;
                row[(cx - x0) as usize] = level(cover - c.area);
                x = cx + 1;
            }
        }
        Some(Bitmap { px, w, h, left: x0 as i32, top: y1 as i32 + 1 })
    }
}

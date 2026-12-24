//! Turning triangles, rectangles and lines into pixels, with the
//! hardware's fill rules, dithering and blending.

use crate::gpu::{Gpu, VRAM_W};

#[derive(Clone, Copy, Default, Debug)]
pub struct Vertex {
    pub x: i32,
    pub y: i32,
    pub r: u32,
    pub g: u32,
    pub b: u32,
    pub u: u32,
    pub v: u32,
}

#[derive(Clone, Copy)]
pub struct Shade {
    pub textured: bool,
    /// The texture's own colours.
    pub raw: bool,
    pub gouraud: bool,
    pub blend: bool,
    pub dither: bool,
}

/// A row of pixels, [x0, x1), and what's interpolated along it: 8.24 fixed point.
pub struct Span {
    pub y: i32,
    pub x0: i32,
    pub x1: i32,
    pub u: u32,
    pub v: u32,
    pub r: u32,
    pub g: u32,
    pub b: u32,
    pub du: u32,
    pub dv: u32,
    pub dr: u32,
    pub dg: u32,
    pub db: u32,
}

const DITHER: [[i32; 4]; 4] = [[-4, 0, -3, 1], [2, -2, 3, -1], [-3, 1, -4, 0], [3, -1, 2, -2]];

/// Mixes a new pixel with what's there, a channel at a time.
#[inline(always)]
fn blend(mode: u32, back: u16, front: u16) -> u16 {
    let mut out = 0;
    for s in [0, 5, 10] {
        let b = (back >> s & 31) as i32;
        let f = (front >> s & 31) as i32;
        let v = match mode {
            0 => (b + f) >> 1,
            1 => (b + f).min(31),
            2 => (b - f).max(0),
            _ => (b + (f >> 2)).min(31),
        };
        out |= (v as u16) << s;
    }
    out
}

impl Gpu {
    /// Reads the CLUT if it isn't the one read last.
    pub fn load_clut(&mut self) {
        let depth = self.draw.mode >> 7 & 3;
        if depth > 1 {
            return;
        }
        let key = self.draw.clut & 0x7FFF | depth << 16;
        // (An 8-bit one has any 4-bit one at the same place in it.)
        if self.clut_key == key || self.clut_key == key | 1 << 16 {
            return;
        }
        self.clut_key = key;
        let (line, x) = ((key as usize >> 6 & 511) * 1024, (key as usize & 63) * 16);
        for i in 0..if depth == 0 { 16 } else { 256 } {
            self.clut[i] = self.vram[line + (x + i & 1023)];
        }
    }

    /// Draws a row, clipped already.
    #[inline(always)]
    pub fn span(&mut self, s: &Span, shade: Shade) {
        // One version for each depth of texture, with and without the
        // modulation and blending, so the inner loop has nothing to decide.
        let depth = if shade.textured { 1 + (self.draw.mode >> 7 & 3).min(2) } else { 0 };
        macro_rules! pick {
            ($d:literal) => {
                match (shade.raw, shade.blend) {
                    (false, false) => self.span_of::<$d, false, false>(s, shade.dither),
                    (false, true) => self.span_of::<$d, false, true>(s, shade.dither),
                    (true, false) => self.span_of::<$d, true, false>(s, shade.dither),
                    (true, true) => self.span_of::<$d, true, true>(s, shade.dither),
                }
            };
        }
        match depth {
            0 => pick!(0),
            1 => pick!(1),
            2 => pick!(2),
            _ => pick!(3),
        }
    }

    fn span_of<const TEX: u32, const RAW: bool, const BLEND: bool>(&mut self, s: &Span, dither: bool) {
        let d = &self.draw;
        let row = (s.y as usize & 511) * VRAM_W;
        let page_x = (d.mode & 15) * 64;
        let page_y = (d.mode >> 4 & 1) * 256;
        let mode = d.mode >> 5 & 3;
        let (mask_u, mask_v) = ((d.window & 31) * 8, (d.window >> 5 & 31) * 8);
        let (or_u, or_v) = ((d.window >> 10 & 31) * 8 & mask_u, (d.window >> 15 & 31) * 8 & mask_v);
        let set_mask = ((d.mask & 1) << 15) as u16;
        let check_mask = d.mask & 2 != 0;
        let dither_row = if dither { DITHER[(s.y & 3) as usize] } else { [0; 4] };
        let (mut u, mut v, mut r, mut g, mut b) = (s.u, s.v, s.r, s.g, s.b);
        for x in s.x0..s.x1 {
            let at = row + (x as usize & 1023);
            'pixel: {
                let back = self.vram[at];
                if check_mask && back & 0x8000 != 0 {
                    break 'pixel;
                }
                let mut texel = 0u16;
                if TEX != 0 {
                    let tu = (u >> 24) & !mask_u | or_u;
                    let tv = (v >> 24) & !mask_v | or_v;
                    let line = ((page_y + tv & 511) * 1024) as usize;
                    texel = match TEX {
                        1 => {
                            let w = self.vram[line + (page_x + tu / 4 & 1023) as usize];
                            let i = w >> (tu % 4 * 4) & 15;
                            self.clut[i as usize & 255]
                        }
                        2 => {
                            let w = self.vram[line + (page_x + tu / 2 & 1023) as usize];
                            let i = w >> (tu % 2 * 8) & 255;
                            self.clut[i as usize & 255]
                        }
                        _ => self.vram[line + (page_x + tu & 1023) as usize],
                    };
                    if texel == 0 {
                        break 'pixel;
                    }
                }
                let mut colour = if TEX != 0 && RAW {
                    texel & 0x7FFF
                } else {
                    let o = dither_row[(x & 3) as usize];
                    let channel = |c: u32, shift: u32| -> u16 {
                        let c = (c >> 24) as i32;
                        let c = if TEX != 0 { (texel >> shift & 31) as i32 * c >> 4 } else { c };
                        (((c + o).clamp(0, 255) >> 3) as u16) << shift
                    };
                    channel(r, 0) | channel(g, 5) | channel(b, 10)
                };
                if BLEND && (TEX == 0 || texel & 0x8000 != 0) {
                    colour = blend(mode, back, colour);
                }
                self.vram[at] = colour | texel & 0x8000 | set_mask;
            }
            u = u.wrapping_add(s.du);
            v = v.wrapping_add(s.dv);
            r = r.wrapping_add(s.dr);
            g = g.wrapping_add(s.dg);
            b = b.wrapping_add(s.db);
        }
    }

    /// Fills a triangle, and returns about how many pixels it took.
    pub fn triangle(&mut self, a: &Vertex, b: &Vertex, c: &Vertex, shade: Shade) -> u32 {
        // The drawing offset is added after sign extension, and wraps again.
        let mut v = [*a, *b, *c];
        for p in &mut v {
            p.x = p.x << 21 >> 21;
            p.y = p.y << 21 >> 21;
        }
        let (min_x, max_x) = (v.iter().map(|p| p.x).min().unwrap(), v.iter().map(|p| p.x).max().unwrap());
        let (min_y, max_y) = (v.iter().map(|p| p.y).min().unwrap(), v.iter().map(|p| p.y).max().unwrap());
        if max_x - min_x >= 1024 || max_y - min_y >= 512 || min_y == max_y || min_x == max_x {
            return 0;
        }
        let cross = |f: fn(&Vertex) -> i32, g: fn(&Vertex) -> i32| -> i64 {
            (f(&v[1]) - f(&v[0])) as i64 * (g(&v[2]) - g(&v[1])) as i64
                - (f(&v[2]) - f(&v[1])) as i64 * (g(&v[1]) - g(&v[0])) as i64
        };
        let area = cross(|p| p.x, |p| p.y);
        if area == 0 {
            return 0;
        }
        // Steps along x and y, 12 bits of fraction then 12 of padding.
        let steps = |f: fn(&Vertex) -> i32| -> (u32, u32) {
            let dx = (cross(f, |p| p.y) * 4096 / area) as i32 as u32;
            let dy = (cross(|p| p.x, f) * 4096 / area) as i32 as u32;
            (dx << 12, dy << 12)
        };
        let zero = (0, 0);
        let (dr, dg, db) = if shade.gouraud {
            (steps(|p| p.r as i32), steps(|p| p.g as i32), steps(|p| p.b as i32))
        } else {
            (zero, zero, zero)
        };
        let (du, dv) = if shade.textured { (steps(|p| p.u as i32), steps(|p| p.v as i32)) } else { (zero, zero) };

        // Interpolation starts from the leftmost corner.
        let core = {
            let mut i = 0;
            for k in 1..3 {
                if v[k].x < v[i].x || v[k].x == v[i].x && v[k].y < v[i].y {
                    i = k;
                }
            }
            v[i]
        };
        let start = |c: u32| ((c << 12) + (1 << 11)) << 12;
        let at = |base: u32, d: (u32, u32), x: i32, y: i32| {
            start(base)
                .wrapping_add(d.0.wrapping_mul((x - core.x) as u32))
                .wrapping_add(d.1.wrapping_mul((y - core.y) as u32))
        };

        let mut o = v;
        o.sort_by_key(|p| p.y);
        let edge = |x: i32| ((x as i64) << 32) + (1i64 << 32) - (1 << 11);
        let slope = |p: &Vertex, q: &Vertex| -> i64 {
            let dy = (q.y - p.y) as i64;
            let dx = ((q.x - p.x) as i64) << 32;
            if dy == 0 {
                return 0;
            }
            match dx {
                d if d < 0 => (d - (dy - 1)) / dy,
                d if d > 0 => (d + (dy - 1)) / dy,
                _ => 0,
            }
        };
        let long = slope(&o[0], &o[2]);
        let upper = slope(&o[0], &o[1]);
        let lower = slope(&o[1], &o[2]);
        // Whether the middle corner is to the right of the long edge.
        let right = if o[0].y == o[1].y { o[1].x > o[0].x } else { upper > long };

        let (left, right_edge, top, bottom) = (self.draw.left, self.draw.right, self.draw.top, self.draw.bottom);
        let mut pixels = 0;
        for y in o[0].y.max(top)..o[2].y.min(bottom + 1) {
            if y as u32 & 1 == self.draw.skip_field {
                continue;
            }
            let long_x = edge(o[0].x) + long * (y - o[0].y) as i64;
            let short_x = if y < o[1].y {
                edge(o[0].x) + upper * (y - o[0].y) as i64
            } else {
                edge(o[1].x) + lower * (y - o[1].y) as i64
            };
            let (l, r) = if right { (long_x, short_x) } else { (short_x, long_x) };
            let x0 = ((l >> 32) as i32).max(left);
            let x1 = ((r >> 32) as i32).min(right_edge + 1);
            if x0 >= x1 {
                continue;
            }
            pixels += (x1 - x0) as u32;
            let span = Span {
                y, x0, x1,
                u: at(core.u, du, x0, y), v: at(core.v, dv, x0, y),
                r: at(core.r, dr, x0, y), g: at(core.g, dg, x0, y), b: at(core.b, db, x0, y),
                du: du.0, dv: dv.0, dr: dr.0, dg: dg.0, db: db.0,
            };
            self.span(&span, shade);
        }
        pixels
    }

    pub fn draw_line(&mut self, a: &Vertex, b: &Vertex, shade: Shade) -> u32 {
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        if dx >= 1024 || dy >= 512 {
            return 0;
        }
        let k = dx.max(dy);
        // (Lines are drawn left to right.)
        let (a, b) = if a.x >= b.x && k > 0 { (b, a) } else { (a, b) };
        let n = k.max(1) as i64;
        let step = |p: i32, q: i32| {
            let d = ((q - p) as i64) << 32;
            match d {
                d if d < 0 => (d - (n - 1)) / n,
                d if d > 0 => (d + (n - 1)) / n,
                _ => 0,
            }
        };
        let colour = |p: u32, q: u32| (((q as i64 - p as i64) << 12) / n) as i32 as u32;
        let (sx, sy) = (step(a.x, b.x), step(a.y, b.y));
        let (sr, sg, sb) = (colour(a.r, b.r), colour(a.g, b.g), colour(a.b, b.b));
        let mut x = ((a.x as i64) << 32 | 1 << 31) - 1024;
        let mut y = (a.y as i64) << 32 | 1 << 31;
        if sy < 0 {
            y -= 1024;
        }
        let start = |c: u32| (c << 12) + (1 << 11);
        let (mut r, mut g, mut bl) = (start(a.r), start(a.g), start(a.b));
        for _ in 0..=k {
            let (px, py) = ((x >> 32) as i32, (y >> 32) as i32);
            if px >= self.draw.left && px <= self.draw.right && py >= self.draw.top && py <= self.draw.bottom
                && py as u32 & 1 != self.draw.skip_field
            {
                let s = Span {
                    y: py, x0: px, x1: px + 1, u: 0, v: 0, r: r << 12, g: g << 12, b: bl << 12,
                    du: 0, dv: 0, dr: 0, dg: 0, db: 0,
                };
                self.span(&s, shade);
            }
            x += sx;
            y += sy;
            r = r.wrapping_add(sr);
            g = g.wrapping_add(sg);
            bl = bl.wrapping_add(sb);
        }
        k as u32 + 1
    }
}

//! The GPU: 1MB of video memory, the drawing commands, and the display
//! timing that everything else counts by.

use crate::bus::{Irq, IrqController};
use crate::raster::{Shade, Span, Vertex};
use crate::state::{State, Sync};
use crate::sync_fields;
use crate::timers::Timers;

pub const VRAM_W: usize = 1024;
pub const VRAM_H: usize = 512;
pub type Vram = [u16; VRAM_W * VRAM_H];

/// A finished picture: RGBA, as a television would frame it.
#[derive(Clone, Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
    pub number: u64,
}

/// What the drawing commands set up: see `raster`.
#[derive(Clone, Default)]
pub struct DrawState {
    /// Texture page, colour depth, blending and dithering, as GP0(E1h) sets them.
    pub mode: u32,
    pub window: u32,
    pub clut: u32,
    /// The drawing area, inclusive.
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub offset: [i32; 2],
    /// Bit 0: set the mask bit of pixels drawn. Bit 1: don't draw over masked ones.
    pub mask: u32,
    /// Lines to leave alone (those on show, when interlaced): 0 or 1; or 2 for none.
    pub skip_field: u32,
}
sync_fields!(DrawState { mode, window, clut, left, top, right, bottom, offset, mask, skip_field });

#[derive(Clone, Copy, PartialEq, Default)]
enum Port {
    #[default]
    Command,
    PolyLine,
    /// A picture coming in.
    Load,
}

/// A rectangle on its way in or out of video memory.
#[derive(Clone, Default)]
struct Transfer {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    at: u32,
}
sync_fields!(Transfer { x, y, w, h, at });
impl Transfer {
    fn remaining(&self) -> u32 {
        self.w * self.h - self.at
    }
    fn next(&mut self) -> usize {
        let x = (self.x + self.at % self.w) & 1023;
        let y = (self.y + self.at / self.w) & 511;
        self.at += 1;
        (y * 1024 + x) as usize
    }
}

/// What was drawn in a frame, for the debugger.
#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub polygons: u32,
    pub rectangles: u32,
    pub lines: u32,
    pub fills: u32,
    pub copies: u32,
    pub uploads: u32,
    /// CPU cycles the GPU spent drawing.
    pub busy: u32,
}

pub struct Gpu {
    pub vram: Box<Vram>,
    pub draw: DrawState,
    port: Port,
    fifo: [u32; 16],
    len: usize,
    need: usize,
    line_last: (u32, u32),
    /// The colours of the last CLUT used: it's only read again when another is.
    pub clut: Box<[u16; 256]>,
    pub clut_key: u32,
    load: Transfer,
    store: Transfer,
    storing: bool,
    read_latch: u32,
    pub irq: bool,
    pub dma_direction: u32,
    pub display_disabled: bool,
    /// GP1(09h): the bit that turns textures off can be set.
    allow_untextured: bool,
    /// GP1(05h)-(08h).
    pub display_start: u32,
    pub display_x: u32,
    pub display_y: u32,
    pub display_mode: u32,
    pub line: u32,
    pub in_vblank: bool,
    pub field: bool,
    fraction: u32,
    pub next_event: u64,
    /// Drawing until then.
    pub busy_until: u64,
    pub frame_number: u64,
    pub frame: Frame,
    /// Set when a frame finishes, for whoever's running the machine to clear.
    pub frame_ready: bool,
    pub stats: Stats,
    pub last_stats: Stats,
}

impl Default for Gpu {
    fn default() -> Self {
        let mut g = Gpu {
            vram: vec![0u16; VRAM_W * VRAM_H].into_boxed_slice().try_into().unwrap(),
            draw: DrawState { skip_field: 2, ..Default::default() },
            port: Port::Command, fifo: [0; 16], len: 0, need: 0, line_last: (0, 0), clut: Box::new([0; 256]), clut_key: u32::MAX,
            load: Default::default(), store: Default::default(), storing: false, read_latch: 0,
            irq: false, dma_direction: 0, display_disabled: true, allow_untextured: false,
            display_start: 0, display_x: 0x260 | 0xC60 << 12, display_y: 0x10 | 0x100 << 10, display_mode: 0,
            line: 0, in_vblank: false, field: false, fraction: 0, next_event: 0, busy_until: 0,
            frame_number: 0, frame: Frame::default(), frame_ready: false,
            stats: Default::default(), last_stats: Default::default(),
        };
        g.compose();
        g
    }
}

impl Sync for Gpu {
    fn sync(&mut self, s: &mut State) {
        // (As bytes: a word at a time is slow for a megabyte.)
        let n = VRAM_W * VRAM_H * 2;
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.vram.as_mut_ptr() as *mut u8, n) };
        s.bytes(bytes);
        self.draw.sync(s);
        let mut p = self.port as u8;
        p.sync(s);
        self.port = match p {
            1 => Port::PolyLine,
            2 => Port::Load,
            _ => Port::Command,
        };
        self.fifo.sync(s);
        self.len.sync(s);
        self.need.sync(s);
        self.line_last.sync(s);
        self.clut.sync(s);
        self.clut_key.sync(s);
        self.load.sync(s);
        self.store.sync(s);
        self.storing.sync(s);
        self.read_latch.sync(s);
        self.irq.sync(s);
        self.dma_direction.sync(s);
        self.display_disabled.sync(s);
        self.allow_untextured.sync(s);
        self.display_start.sync(s);
        self.display_x.sync(s);
        self.display_y.sync(s);
        self.display_mode.sync(s);
        self.line.sync(s);
        self.in_vblank.sync(s);
        self.field.sync(s);
        self.fraction.sync(s);
        self.next_event.sync(s);
        self.busy_until.sync(s);
        self.frame_number.sync(s);
        if s.loading() {
            if self.len > 15 || self.need > 16 {
                s.fail();
                self.len = 0;
                self.need = 0;
            }
            self.compose();
        }
    }
}

/// How many words a command takes, by its first byte.
fn length(op: u32) -> usize {
    match op >> 5 {
        1 => {
            let vertices = if op & 8 != 0 { 4 } else { 3 };
            let per = 1 + (op >> 2 & 1) as usize + (op >> 4 & 1) as usize;
            vertices * per + if op & 16 != 0 { 0 } else { 1 }
        }
        2 => 3 + (op >> 4 & 1) as usize,
        3 => 2 + (op >> 2 & 1) as usize + (op >> 3 & 3 == 0) as usize,
        4 => 4,
        5 | 6 => 3,
        _ if op == 2 => 3,
        _ => 1,
    }
}

fn sign11(v: u32) -> i32 {
    (v << 21) as i32 >> 21
}

impl Gpu {
    // MARK: Registers

    pub fn pal(&self) -> bool {
        self.display_mode & 8 != 0
    }
    pub fn interlaced(&self) -> bool {
        self.display_mode & 0x20 != 0
    }
    fn tall(&self) -> bool {
        self.display_mode & 0x24 == 0x24
    }
    pub fn dot_divider(&self) -> u32 {
        if self.display_mode & 0x40 != 0 { 7 } else { [10, 8, 5, 4][(self.display_mode & 3) as usize] }
    }
    pub fn lines_per_frame(&self) -> u32 {
        if self.pal() { 314 } else { 263 }
    }
    /// Frames a second.
    pub fn refresh_rate(&self) -> f64 {
        let (clocks, lines) = if self.pal() { (3406.0, 314.0) } else { (3413.0, 263.0) };
        crate::bus::CPU_HZ as f64 * 11.0 / 7.0 / clocks / if self.interlaced() { lines - 0.5 } else { lines }
    }

    pub fn status(&self, now: u64) -> u32 {
        let m = self.display_mode;
        let idle = self.busy_until <= now;
        let ready_command = idle && self.port == Port::Command && self.len == 0;
        let ready_dma = idle || self.port == Port::Load;
        let mut s = self.draw.mode & 0x7FF
            | (self.draw.mode >> 11 & 1) << 15
            | self.draw.mask << 11
            | (!self.interlaced() || self.field) as u32 * 0x2000
            | (m & 0x80) << 7
            | (m >> 6 & 1) << 16
            | (m & 0x3F) << 17
            | (self.display_disabled as u32) << 23
            | (self.irq as u32) << 24
            | (ready_command as u32) << 26
            | (self.storing as u32) << 27
            | (ready_dma as u32) << 28
            | self.dma_direction << 29;
        let request = match self.dma_direction {
            1 => true,
            2 => ready_dma,
            3 => self.storing,
            _ => false,
        };
        s |= (request as u32) << 25;
        let odd = if self.in_vblank {
            false
        } else if self.tall() {
            self.field
        } else {
            self.line & 1 != 0
        };
        s | (odd as u32) << 31
    }

    pub fn read_data(&mut self) -> u32 {
        if self.storing {
            let mut v = self.vram[self.store.next()] as u32;
            if self.store.remaining() > 0 {
                v |= (self.vram[self.store.next()] as u32) << 16;
            }
            if self.store.remaining() == 0 {
                self.storing = false;
            }
            self.read_latch = v;
        }
        self.read_latch
    }

    pub fn gp1(&mut self, v: u32, now: u64) {
        match v >> 24 & 0x3F {
            0x00 => {
                self.reset_fifo(now);
                self.irq = false;
                self.display_disabled = true;
                self.dma_direction = 0;
                self.display_start = 0;
                self.display_x = 0x200 | 0xC00 << 12;
                self.display_y = 0x10 | 0x100 << 10;
                self.display_mode = 0;
                self.draw = DrawState { skip_field: 2, ..Default::default() };
            }
            0x01 => self.reset_fifo(now),
            0x02 => self.irq = false,
            0x03 => self.display_disabled = v & 1 != 0,
            0x04 => self.dma_direction = v & 3,
            0x05 => self.display_start = v & 0x7_FFFF,
            0x06 => self.display_x = v & 0xFF_FFFF,
            0x07 => self.display_y = v & 0xF_FFFF,
            0x08 => {
                self.display_mode = v & 0xFF;
                self.update_skip();
            }
            0x09 => self.allow_untextured = v & 1 != 0,
            0x10..=0x1F => {
                let d = &self.draw;
                self.read_latch = match v & 7 {
                    2 => d.window & 0xF_FFFF,
                    3 => d.left as u32 | (d.top as u32) << 10,
                    4 => d.right as u32 | (d.bottom as u32) << 10,
                    5 => d.offset[0] as u32 & 0x7FF | (d.offset[1] as u32 & 0x7FF) << 11,
                    7 => 2,
                    _ => self.read_latch,
                };
            }
            _ => {}
        }
    }

    fn reset_fifo(&mut self, now: u64) {
        self.port = Port::Command;
        self.len = 0;
        self.need = 0;
        self.storing = false;
        self.busy_until = now;
    }

    fn update_skip(&mut self) {
        self.draw.skip_field = if self.tall() && self.draw.mode & 0x400 == 0 {
            (self.display_start >> 10 & 1) ^ self.field as u32
        } else {
            2
        };
    }

    // MARK: Drawing

    pub fn gp0(&mut self, v: u32, now: u64, irq: &mut IrqController) {
        match self.port {
            Port::Load => {
                for half in [v as u16, (v >> 16) as u16] {
                    if self.load.remaining() == 0 {
                        break;
                    }
                    let at = self.load.next();
                    self.put(at, half);
                }
                if self.load.remaining() == 0 {
                    self.port = Port::Command;
                }
            }
            Port::PolyLine => {
                if v & 0xF000_F000 == 0x5000_5000 {
                    self.port = Port::Command;
                    self.len = 0;
                    return;
                }
                let shaded = self.fifo[0] >> 28 & 1 != 0;
                self.fifo[1 + self.len] = v;
                self.len += 1;
                if self.len == 1 + shaded as usize {
                    let (colour, at) = if shaded { (self.fifo[1], self.fifo[2]) } else { (self.fifo[0], self.fifo[1]) };
                    self.line_to(colour, at, now);
                    self.len = 0;
                }
            }
            Port::Command => {
                if self.len == 0 {
                    self.need = length(v >> 24);
                }
                self.fifo[self.len] = v;
                self.len += 1;
                if self.len == self.need {
                    self.len = 0;
                    self.execute(now, irq);
                }
            }
        }
    }

    #[inline(always)]
    fn put(&mut self, at: usize, v: u16) {
        let old = self.vram[at];
        if self.draw.mask & 2 == 0 || old & 0x8000 == 0 {
            self.vram[at] = v | ((self.draw.mask & 1) << 15) as u16;
        }
    }

    /// Adds drawing time, in sixteenths of a CPU cycle (pixels take fractions of one).
    fn spend(&mut self, now: u64, sixteenths: u32) {
        let cycles = sixteenths as u64 / 16;
        self.busy_until = self.busy_until.max(now) + cycles;
        self.stats.busy += cycles as u32;
    }

    fn execute(&mut self, now: u64, irq: &mut IrqController) {
        let c = self.fifo;
        let op = c[0] >> 24;
        match op {
            0x02 => {
                let (x, y) = (c[1] & 0x3F0, c[1] >> 16 & 0x1FF);
                let (w, h) = (((c[2] & 0x3FF) + 15) & !15, c[2] >> 16 & 0x1FF);
                let colour = (c[0] >> 3 & 31 | (c[0] >> 11 & 31) << 5 | (c[0] >> 19 & 31) << 10) as u16;
                for j in 0..h {
                    let y = (y + j) & 511;
                    if y & 1 == self.draw.skip_field {
                        continue;
                    }
                    for i in 0..w {
                        self.vram[(y * 1024 + (x + i & 1023)) as usize] = colour;
                    }
                }
                self.stats.fills += 1;
                self.spend(now, 460 + (w * 17 / 20 + 80) * h);
            }
            0x01 => self.clut_key = u32::MAX,
            0x1F => {
                if !self.irq {
                    self.irq = true;
                    irq.raise(Irq::Gpu);
                }
            }
            0x20..=0x3F => self.polygon(&c, now),
            0x40..=0x5F => {
                let shaded = op & 16 != 0;
                self.line_last = (c[0], c[1]);
                let (colour, at) = if shaded { (c[2], c[3]) } else { (c[0], c[2]) };
                self.line_to(colour, at, now);
                if op & 8 != 0 {
                    self.port = Port::PolyLine;
                }
            }
            0x60..=0x7F => self.rectangle(&c, now),
            0x80..=0x9F => {
                let (sx, sy, dx, dy) = (c[1] & 1023, c[1] >> 16 & 511, c[2] & 1023, c[2] >> 16 & 511);
                let (w, h) = size(c[3]);
                // Within a row the copy buffers a little, so overlaps to the right don't smear.
                let backwards = sx < dx;
                for j in 0..h {
                    let from = (sy + j & 511) * 1024;
                    let to = (dy + j & 511) * 1024;
                    for i in 0..w {
                        let i = if backwards { w - 1 - i } else { i };
                        let v = self.vram[(from + (sx + i & 1023)) as usize];
                        self.put((to + (dx + i & 1023)) as usize, v);
                    }
                }
                self.stats.copies += 1;
                self.spend(now, w * h * 21);
            }
            0xA0..=0xBF => {
                let (w, h) = size(c[2]);
                self.load = Transfer { x: c[1] & 1023, y: c[1] >> 16 & 511, w, h, at: 0 };
                self.port = Port::Load;
                self.stats.uploads += 1;
            }
            0xC0..=0xDF => {
                let (w, h) = size(c[2]);
                self.store = Transfer { x: c[1] & 1023, y: c[1] >> 16 & 511, w, h, at: 0 };
                self.storing = true;
            }
            0xE1 => {
                self.draw.mode = c[0] & if self.allow_untextured { 0x3FFF } else { 0x37FF };
                self.update_skip();
            }
            0xE2 => self.draw.window = c[0] & 0xF_FFFF,
            0xE3 => {
                self.draw.left = (c[0] & 1023) as i32;
                self.draw.top = (c[0] >> 10 & 511) as i32;
            }
            0xE4 => {
                self.draw.right = (c[0] & 1023) as i32;
                self.draw.bottom = (c[0] >> 10 & 511) as i32;
            }
            0xE5 => self.draw.offset = [sign11(c[0]), sign11(c[0] >> 11)],
            0xE6 => self.draw.mask = c[0] & 3,
            _ => {}
        }
    }

    fn vertex(&self, at: u32, colour: u32, uv: u32) -> Vertex {
        Vertex {
            x: sign11(at) + self.draw.offset[0],
            y: sign11(at >> 16) + self.draw.offset[1],
            r: colour & 255,
            g: colour >> 8 & 255,
            b: colour >> 16 & 255,
            u: uv & 255,
            v: uv >> 8 & 255,
        }
    }

    fn polygon(&mut self, c: &[u32; 16], now: u64) {
        let op = c[0] >> 24;
        let (shaded, quad, textured) = (op & 16 != 0, op & 8 != 0, op & 4 != 0);
        let count = if quad { 4 } else { 3 };
        let mut at = 0;
        let mut v = [Vertex::default(); 4];
        for i in 0..count {
            let colour = if shaded || i == 0 {
                at += 1;
                c[at - 1]
            } else {
                c[0]
            };
            let xy = c[at];
            at += 1;
            let uv = if textured {
                at += 1;
                c[at - 1]
            } else {
                0
            };
            if textured && i == 0 {
                self.draw.clut = uv >> 16;
            }
            if textured && i == 1 {
                let bits = if self.allow_untextured { 0x9FF } else { 0x1FF };
                self.draw.mode = self.draw.mode & !0x9FF | uv >> 16 & bits;
            }
            v[i] = self.vertex(xy, colour, uv);
        }
        let shade = Shade {
            textured,
            raw: textured && op & 1 != 0,
            gouraud: shaded,
            blend: op & 2 != 0,
            dither: self.draw.mode & 0x200 != 0 && (shaded || textured && op & 1 == 0),
        };
        self.stats.polygons += 1;
        if textured {
            self.load_clut();
        }
        let mut pixels = self.triangle(&v[0], &v[1], &v[2], shade);
        if quad {
            pixels += self.triangle(&v[1], &v[2], &v[3], shade);
        }
        let each = if textured { 26 } else if shade.blend { 13 } else { 9 } + if shaded { 2 } else { 0 };
        self.spend(now, 640 + 320 * count as u32 + pixels * each);
    }

    fn rectangle(&mut self, c: &[u32; 16], now: u64) {
        let op = c[0] >> 24;
        let textured = op & 4 != 0;
        let uv = if textured { c[2] } else { 0 };
        let (w, h) = match op >> 3 & 3 {
            0 => {
                let s = c[2 + textured as usize];
                (s & 1023, s >> 16 & 511)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        if textured {
            self.draw.clut = uv >> 16;
        }
        let shade = Shade { textured, raw: textured && op & 1 != 0, gouraud: false, blend: op & 2 != 0, dither: false };
        if textured {
            self.load_clut();
        }
        let o = self.vertex(c[1], c[0], uv);
        let (flip_x, flip_y) = (self.draw.mode & 0x1000 != 0, self.draw.mode & 0x2000 != 0);
        let du = if flip_x { -1i32 } else { 1 };
        let dv = if flip_y { -1i32 } else { 1 };
        let u0 = if flip_x { o.u | 1 } else { o.u };
        // (Positions wrap at 11 bits after the offset.)
        let (ox, oy) = (sign11(o.x as u32), sign11(o.y as u32));
        let x0 = ox.max(self.draw.left);
        let x1 = (ox + w as i32).min(self.draw.right + 1);
        let mut rows = 0;
        if x0 < x1 {
            for j in 0..h as i32 {
                let y = oy + j;
                if y < self.draw.top || y > self.draw.bottom || y as u32 & 1 == self.draw.skip_field {
                    continue;
                }
                rows += 1;
                let fixed = |v: i32| (v as u32) << 24;
                let span = Span {
                    y, x0, x1,
                    u: fixed(u0 as i32 + du * (x0 - ox)) | 1 << 23,
                    v: fixed(o.v as i32 + dv * j) | 1 << 23,
                    r: o.r << 24, g: o.g << 24, b: o.b << 24,
                    du: fixed(du), dv: 0, dr: 0, dg: 0, db: 0,
                };
                self.span(&span, shade);
            }
        }
        self.stats.rectangles += 1;
        let pixels = (x1 - x0).max(0) as u32 * rows;
        self.spend(now, 480 + pixels * if textured { 17 } else if shade.blend { 13 } else { 9 });
    }

    fn line_to(&mut self, colour: u32, at: u32, now: u64) {
        let (c0, p0) = self.line_last;
        self.line_last = (colour, at);
        let first = self.fifo[0] >> 24;
        let a = self.vertex(p0, c0, 0);
        let b = self.vertex(at, colour, 0);
        let shade = Shade {
            textured: false, raw: false, gouraud: first & 16 != 0, blend: first & 2 != 0,
            dither: self.draw.mode & 0x200 != 0,
        };
        self.stats.lines += 1;
        let pixels = self.draw_line(&a, &b, shade);
        self.spend(now, 320 + pixels * 10);
    }

    // MARK: Display

    /// The start of each line's horizontal blank.
    pub fn line_event(&mut self, irq: &mut IrqController, timers: &mut Timers) {
        let at = self.next_event;
        let units = (if self.pal() { 3406 } else { 3413 }) * 7 + self.fraction;
        self.next_event += (units / 11) as u64;
        self.fraction = units % 11;

        timers.hblank(at);
        self.line += 1;
        // An interlaced frame's odd fields are a line shorter.
        let lines = self.lines_per_frame() - (self.interlaced() && self.field) as u32;
        if self.line >= lines {
            self.line = 0;
        }
        let (y1, y2) = (self.display_y & 1023, self.display_y >> 10 & 1023);
        let (y1, y2) = if y1 < y2 && y2 < lines { (y1, y2) } else { (16, 256) };
        let blank = self.line < y1 || self.line >= y2;
        if blank != self.in_vblank {
            self.in_vblank = blank;
            timers.vblank(at, blank);
            if blank {
                irq.raise(Irq::VBlank);
                self.compose();
                self.frame_number += 1;
                self.frame.number = self.frame_number;
                self.frame_ready = true;
                self.last_stats = std::mem::take(&mut self.stats);
                self.field = self.interlaced() && !self.field;
                self.update_skip();
            }
        }
    }

    /// Draws what's on show into `frame`, placed as the display ranges place it.
    pub fn compose(&mut self) {
        let div = self.dot_divider() as i32;
        let scale = if self.tall() { 2 } else { 1 };
        let (left, top, lines) = if self.pal() { (628, 35, 256) } else { (608, 16, 240) };
        let width = if div == 7 { 368 } else { 2560 / div } as usize;
        let height = (lines * scale) as usize;
        const BLACK: u32 = 0xFF00_0000;
        let f = &mut self.frame;
        f.width = width;
        f.height = height;
        f.pixels.clear();
        f.pixels.resize(width * height, BLACK);
        if self.display_disabled {
            return;
        }
        let (x1, x2) = ((self.display_x & 0xFFF) as i32, (self.display_x >> 12 & 0xFFF) as i32);
        let (y1, y2) = ((self.display_y & 1023) as i32, (self.display_y >> 10 & 1023) as i32);
        let shown = ((x2 - x1).max(0) / div + 2) & !3;
        // Pictures start within a few dots of the edge: line them up with it.
        let px = (x1 - left) / div;
        let px = if px.abs() <= 8 && shown >= width as i32 - 8 { 0 } else { px };
        let (sx, sy) = ((self.display_start & 1023) as i32, (self.display_start >> 10 & 511) as i32);
        let deep = self.display_mode & 0x10 != 0;
        for row in 0..(y2 - y1).max(0) * scale {
            let y = (y1 - top) * scale + row;
            if y < 0 || y >= height as i32 {
                continue;
            }
            let line = ((sy + row) & 511) as usize * VRAM_W;
            let out = &mut f.pixels[y as usize * width..][..width];
            let first = (-px).max(0);
            let last = shown.min(width as i32 - px);
            for i in first..last {
                out[(px + i) as usize] = if deep {
                    let byte = sx * 2 + i * 3;
                    let get = |b: i32| (self.vram[line + (b as usize / 2 & 1023)] >> (8 * (b & 1)) & 255) as u32;
                    BLACK | get(byte) | get(byte + 1) << 8 | get(byte + 2) << 16
                } else {
                    rgba(self.vram[line + ((sx + i) & 1023) as usize])
                };
            }
        }
    }

    /// All of video memory as a picture, for the debugger.
    pub fn vram_picture(&self) -> Vec<u32> {
        self.vram.iter().map(|&p| rgba(p)).collect()
    }
}

pub fn rgba(p: u16) -> u32 {
    let p = p as u32;
    let c = |v: u32| v << 3 | v >> 2;
    0xFF00_0000 | c(p & 31) | c(p >> 5 & 31) << 8 | c(p >> 10 & 31) << 16
}

fn size(v: u32) -> (u32, u32) {
    (((v & 0xFFFF).wrapping_sub(1) & 1023) + 1, ((v >> 16).wrapping_sub(1) & 511) + 1)
}

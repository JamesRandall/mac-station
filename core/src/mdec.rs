//! The MDEC: JPEG-like macroblocks to pixels, for full-motion video.

use crate::state::{State, Sync};
use std::collections::VecDeque;

pub struct Mdec {
    command: u32,
    /// Parameter words still to come.
    remaining: u32,
    input: VecDeque<u16>,
    output: VecDeque<u32>,
    luma: [u8; 64],
    chroma: [u8; 64],
    scale: [i16; 64],
    enable_in: bool,
    enable_out: bool,
    /// The macroblock coming in: Cr, Cb, then four of Y (or, in grey, one).
    blocks: [[i32; 64]; 6],
    block: usize,
    /// Where in the block, or 64 before it begins.
    k: usize,
    q: i32,
}

impl Default for Mdec {
    fn default() -> Self {
        Mdec {
            command: 0, remaining: 0, input: VecDeque::new(), output: VecDeque::new(), luma: [0; 64], chroma: [0; 64],
            scale: [0; 64], enable_in: false, enable_out: false, blocks: [[0; 64]; 6], block: 0, k: 64, q: 0,
        }
    }
}

impl Sync for Mdec {
    fn sync(&mut self, s: &mut State) {
        self.command.sync(s);
        self.remaining.sync(s);
        self.luma.sync(s);
        self.chroma.sync(s);
        self.scale.sync(s);
        self.enable_in.sync(s);
        self.enable_out.sync(s);
        self.blocks.sync(s);
        self.block.sync(s);
        self.k.sync(s);
        self.q.sync(s);
        s.deque(&mut self.input, 1 << 18);
        s.deque(&mut self.output, 1 << 20);
        if self.block > 5 || self.k > 64 {
            s.fail();
            (self.block, self.k) = (0, 64);
        }
    }
}

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55,
    62, 63,
];

impl Mdec {
    fn depth(&self) -> u32 {
        self.command >> 27 & 3
    }

    pub fn wants_input(&self) -> bool {
        // (Decoding waits for what's been decoded to be taken.)
        self.enable_in && self.output.len() < 0x300
    }
    pub fn has_output(&self) -> bool {
        self.enable_out && !self.output.is_empty()
    }

    pub fn status(&self) -> u32 {
        let busy = self.remaining > 0 || !self.output.is_empty();
        let left = if self.command == 0 { 0 } else { self.remaining.wrapping_sub(1) & 0xFFFF };
        (self.output.is_empty() as u32) << 31
            | (busy as u32) << 29
            | (self.wants_input() as u32) << 28
            | (self.has_output() as u32) << 27
            | (self.command >> 25 & 15) << 23
            | (self.block as u32 + 4) % 6 << 16
            | left
    }

    pub fn write_control(&mut self, v: u32) {
        if v & 1 << 31 != 0 {
            self.command = 0;
            self.remaining = 0;
            self.input.clear();
            self.output.clear();
            (self.block, self.k) = (0, 64);
        }
        self.enable_in = v & 1 << 30 != 0;
        self.enable_out = v & 1 << 29 != 0;
    }

    pub fn read_data(&mut self) -> u32 {
        let v = self.output.pop_front().unwrap_or(0);
        self.decode();
        v
    }

    pub fn write_data(&mut self, v: u32) {
        if self.remaining == 0 {
            self.command = v;
            self.input.clear();
            (self.block, self.k) = (0, 64);
            self.remaining = match v >> 29 {
                1 => v & 0xFFFF,
                2 => 16 + 16 * (v & 1),
                3 => 32,
                _ => 0,
            };
            return;
        }
        self.input.extend([v as u16, (v >> 16) as u16]);
        self.remaining -= 1;
        match self.command >> 29 {
            1 => self.decode(),
            2 if self.remaining == 0 => {
                let bytes: Vec<u8> = self.input.drain(..).flat_map(|h| h.to_le_bytes()).collect();
                self.luma.copy_from_slice(&bytes[..64]);
                if bytes.len() >= 128 {
                    self.chroma.copy_from_slice(&bytes[64..128]);
                }
            }
            3 if self.remaining == 0 => {
                for (s, h) in self.scale.iter_mut().zip(self.input.drain(..)) {
                    *s = h as i16;
                }
            }
            _ => {}
        }
    }

    /// Decodes what's come in, while there's room for what comes out.
    fn decode(&mut self) {
        while self.command >> 29 == 1 && self.output.len() < 0x300 {
            let Some(n) = self.input.pop_front() else { break };
            self.halfword(n);
        }
    }

    fn halfword(&mut self, n: u16) {
        let signed = ((n << 6) as i16 >> 6) as i32;
        let chroma = self.depth() >= 2 && self.block < 2;
        let qt = if chroma { &self.chroma } else { &self.luma };
        let b = &mut self.blocks[self.block];
        let v = if self.k == 64 {
            if n == 0xFE00 {
                return; // Padding between blocks.
            }
            b.fill(0);
            self.k = 0;
            self.q = (n >> 10) as i32;
            signed * qt[0] as i32
        } else {
            self.k += (n >> 10) as usize + 1;
            if self.k > 63 {
                self.k = 64;
                return self.block_done();
            }
            signed * qt[self.k] as i32 * self.q + 4 >> 3
        };
        if self.q == 0 {
            b[self.k] = (signed * 2).clamp(-0x400, 0x3FF);
        } else {
            b[ZIGZAG[self.k] as usize] = v.clamp(-0x400, 0x3FF);
        }
        // A full block needs no end code.
        if self.k == 63 {
            self.k = 64;
            self.block_done();
        }
    }

    fn block_done(&mut self) {
        let mut b = self.blocks[self.block];
        self.idct(&mut b);
        self.blocks[self.block] = b;
        let flip = if self.command & 1 << 26 != 0 { 0 } else { 0x80 };
        if self.depth() < 2 {
            let px = b.map(|v| (v.clamp(-128, 127) as u8) ^ flip);
            if self.depth() == 1 {
                self.output.extend(px.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            } else {
                self.output.extend(px.chunks(8).map(|c| c.iter().rev().fold(0, |w, &p| w << 4 | (p as u32 + 8 >> 4).min(15))));
            }
            return;
        }
        self.block += 1;
        if self.block < 6 {
            return;
        }
        self.block = 0;
        let mut rgb = [[0u8; 3]; 256];
        for (i, out) in rgb.iter_mut().enumerate() {
            let (px, py) = (i % 16, i / 16);
            let c = px / 2 + py / 2 * 8;
            let (r, b) = (self.blocks[0][c], self.blocks[1][c]);
            let l = self.blocks[2 + px / 8 + py / 8 * 2][px % 8 + py % 8 * 8];
            let put = |v: i32| ((l + v).clamp(-128, 127) as i8 as u8) ^ flip;
            *out = [put(r * 359 + 128 >> 8), put((-88 * b & !0x1F) + (-183 * r & !7) + 128 >> 8), put(b * 454 + 128 >> 8)];
        }
        if self.depth() == 2 {
            let bytes = rgb.as_flattened();
            self.output.extend(bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        } else {
            let top = (self.command >> 25 & 1) << 15;
            let pack = |c: &[u8; 3]| (c[0] >> 3) as u32 | (c[1] as u32 >> 3) << 5 | (c[2] as u32 >> 3) << 10 | top;
            self.output.extend(rgb.chunks(2).map(|p| pack(&p[0]) | pack(&p[1]) << 16));
        }
    }

    fn idct(&self, b: &mut [i32; 64]) {
        // Two passes, each keeping 13 bits fewer and rounding halves down, on the table's top 13 bits.
        for _ in 0..2 {
            let mut t = [0i32; 64];
            for x in 0..8 {
                for y in 0..8 {
                    let sum: i32 = (0..8).map(|z| b[y + z * 8] * (self.scale[x + z * 8] as i32 >> 3)).sum();
                    t[x + y * 8] = sum + 0xFFF >> 13;
                }
            }
            *b = t;
        }
        for v in b.iter_mut() {
            *v = (*v << 23 >> 23).clamp(-128, 127);
        }
    }
}

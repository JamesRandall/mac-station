//! The SPU: 24 ADPCM voices with envelopes, noise, pitch modulation,
//! reverb, and CD audio mixed in, at 44.1kHz.

use crate::bus::{Irq, IrqController};
use crate::gauss::GAUSS;
use crate::state::{State, Sync};
use crate::sync_fields;

pub const RAM: usize = 512 << 10;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
#[repr(u8)]
pub enum Phase {
    #[default]
    Off,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// A level that climbs or falls the way the hardware's do (envelopes and
/// volume sweeps).
#[derive(Clone, Copy, Default)]
struct Ramp {
    counter: u32,
}

impl Ramp {
    fn step(&mut self, level: i32, rate: u32, falling: bool, exponential: bool, mask: u32) -> i32 {
        let base = (7 - (rate & 3)) as i32;
        let mut step = if falling { !base } else { base };
        let shift = rate >> 2;
        let mut increment = 0x8000u32;
        if shift < 11 {
            step <<= 11 - shift;
        } else {
            increment = increment.checked_shr(shift - 11).unwrap_or(0);
        }
        if exponential {
            if falling {
                step = step * level >> 15;
            } else if level > 0x6000 {
                if rate < 40 {
                    step >>= 2;
                } else if rate >= 44 {
                    increment >>= 2;
                } else {
                    step >>= 1;
                    increment >>= 1;
                }
            }
        }
        // (The slowest rate of all never moves.)
        if rate & mask != mask {
            increment = increment.max(1);
        } else {
            increment = 0;
        }
        self.counter += increment;
        if self.counter & 0x8000 == 0 {
            return level;
        }
        self.counter = 0;
        (level + step).clamp(0, 0x7FFF)
    }
}

/// A volume register: fixed, or sweeping.
#[derive(Clone, Copy, Default)]
pub struct Volume {
    pub reg: u16,
    pub level: i16,
    counter: u32,
}
sync_fields!(Volume { reg, level, counter });

impl Volume {
    fn write(&mut self, v: u16) {
        self.reg = v;
        if v & 0x8000 == 0 {
            self.level = (v << 1) as i16;
        }
    }
    #[inline(always)]
    fn tick(&mut self) {
        if self.reg & 0x8000 != 0 {
            let (rate, falling, exp) = (self.reg as u32 & 0x7F, self.reg & 0x2000 != 0, self.reg & 0x4000 != 0);
            let mut ramp = Ramp { counter: self.counter };
            let level = (self.level as i32).abs();
            let l = ramp.step(level, rate, falling, exp, 0x7F);
            self.counter = ramp.counter;
            self.level = if self.reg & 0x1000 != 0 { -l } else { l } as i16;
        }
    }
    #[inline(always)]
    fn apply(&self, s: i32) -> i32 {
        s * self.level as i32 >> 15
    }
}

#[derive(Clone, Default)]
pub struct Voice {
    pub volume: [Volume; 2],
    pub pitch: u16,
    pub start: u16,
    pub adsr: u32,
    pub level: i16,
    pub repeat: u16,
    pub phase: u8,
    pub address: u32,
    counter: u32,
    ramp: u32,
    block: [i16; 28],
    /// The last three samples of the block before, for interpolation.
    before: [i16; 3],
    history: [i16; 2],
    flags: u8,
    decoded: bool,
    keep_repeat: bool,
    pub output: i16,
}
sync_fields!(Voice {
    volume, pitch, start, adsr, level, repeat, phase, address, counter, ramp, block, before, history, flags, decoded,
    keep_repeat, output,
});

const FILTER: [(i32, i32); 5] = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)];

pub struct Spu {
    pub ram: Box<[u8; RAM]>,
    pub voices: [Voice; 24],
    pub main: [Volume; 2],
    reverb_volume: [i16; 2],
    cd_volume: [i16; 2],
    ext_volume: [u16; 2],
    pub fm: u32,
    pub noise: u32,
    pub reverb_on: u32,
    pub ended: u32,
    reverb_base: u16,
    reverb_at: u32,
    irq_address: u16,
    transfer_address: u16,
    transfer_at: u32,
    transfer_control: u16,
    pub control: u16,
    fifo: Vec<u16>,
    irq9: bool,
    reverb: [u16; 32],
    reverb_out: [i32; 2],
    reverb_in: [[i32; 2]; 2],
    odd: bool,
    capture: u32,
    noise_level: u16,
    noise_timer: i32,
    pub next_event: u64,
    /// Samples made and not yet taken: left, right, left…
    pub output: Vec<i16>,
    /// Voices muted from the debugger.
    pub muted: u32,
}

impl Default for Spu {
    fn default() -> Self {
        Spu {
            ram: vec![0u8; RAM].into_boxed_slice().try_into().unwrap(),
            voices: Default::default(), main: Default::default(), reverb_volume: [0; 2], cd_volume: [0; 2],
            ext_volume: [0; 2], fm: 0, noise: 0, reverb_on: 0, ended: 0, reverb_base: 0, reverb_at: 0, irq_address: 0,
            transfer_address: 0, transfer_at: 0, transfer_control: 0, control: 0, fifo: Vec::new(), irq9: false,
            reverb: [0; 32], reverb_out: [0; 2], reverb_in: [[0; 2]; 2], odd: false, capture: 0, noise_level: 1,
            noise_timer: 0, next_event: 768, output: Vec::new(), muted: 0,
        }
    }
}

impl Sync for Spu {
    fn sync(&mut self, s: &mut State) {
        s.bytes(&mut self.ram[..]);
        self.voices.sync(s);
        self.main.sync(s);
        self.reverb_volume.sync(s);
        self.cd_volume.sync(s);
        self.ext_volume.sync(s);
        self.fm.sync(s);
        self.noise.sync(s);
        self.reverb_on.sync(s);
        self.ended.sync(s);
        self.reverb_base.sync(s);
        self.reverb_at.sync(s);
        self.irq_address.sync(s);
        self.transfer_address.sync(s);
        self.transfer_at.sync(s);
        self.transfer_control.sync(s);
        self.control.sync(s);
        s.list(&mut self.fifo, 64);
        self.irq9.sync(s);
        self.reverb.sync(s);
        self.reverb_out.sync(s);
        self.reverb_in.sync(s);
        self.odd.sync(s);
        self.capture.sync(s);
        self.noise_level.sync(s);
        self.noise_timer.sync(s);
        self.next_event.sync(s);
        if s.loading() {
            self.output.clear();
            for v in &mut self.voices {
                v.address &= RAM as u32 - 1;
                v.counter %= 28 << 12;
            }
        }
    }
}

fn clamp16(v: i32) -> i32 {
    v.clamp(-0x8000, 0x7FFF)
}

impl Spu {
    #[inline(always)]
    fn ram16(&self, a: u32) -> i16 {
        let a = a as usize & (RAM - 2);
        i16::from_le_bytes([self.ram[a], self.ram[a + 1]])
    }
    #[inline(always)]
    fn set_ram16(&mut self, a: u32, v: i16) {
        let a = a as usize & (RAM - 2);
        self.ram[a..a + 2].copy_from_slice(&v.to_le_bytes());
    }

    /// The interrupt for reaching an address, whoever reaches it.
    #[inline(always)]
    fn touch(&mut self, a: u32, bytes: u32, irq: &mut IrqController) {
        if self.control & 0x8040 == 0x8040 && !self.irq9 {
            let target = (self.irq_address as u32) << 3;
            if target.wrapping_sub(a) < bytes {
                self.irq9 = true;
                irq.raise(Irq::Spu);
            }
        }
    }

    // MARK: Registers

    pub fn read(&self, r: u32) -> u16 {
        let half = |v: u32| if r & 2 == 0 { v as u16 } else { (v >> 16) as u16 };
        match r {
            0x000..=0x17F => {
                let v = &self.voices[(r >> 4) as usize];
                match r & 14 {
                    0 => v.volume[0].reg,
                    2 => v.volume[1].reg,
                    4 => v.pitch,
                    6 => v.start,
                    8 => v.adsr as u16,
                    10 => (v.adsr >> 16) as u16,
                    12 => v.level as u16,
                    _ => v.repeat,
                }
            }
            0x180 => self.main[0].reg,
            0x182 => self.main[1].reg,
            0x184 => self.reverb_volume[0] as u16,
            0x186 => self.reverb_volume[1] as u16,
            0x190 | 0x192 => half(self.fm),
            0x194 | 0x196 => half(self.noise),
            0x198 | 0x19A => half(self.reverb_on),
            0x19C | 0x19E => half(self.ended),
            0x1A2 => self.reverb_base,
            0x1A4 => self.irq_address,
            0x1A6 => self.transfer_address,
            0x1AA => self.control,
            0x1AC => self.transfer_control,
            0x1AE => {
                let mode = self.control >> 4 & 3;
                self.control & 0x3F
                    | (self.irq9 as u16) << 6
                    | (mode >= 2) as u16 * 0x80
                    | (mode == 2) as u16 * 0x100
                    | (mode == 3) as u16 * 0x200
                    | (self.capture >= 0x200) as u16 * 0x800
            }
            0x1B0 => self.cd_volume[0] as u16,
            0x1B2 => self.cd_volume[1] as u16,
            0x1B4 => self.ext_volume[0],
            0x1B6 => self.ext_volume[1],
            0x1B8 => self.main[0].level as u16,
            0x1BA => self.main[1].level as u16,
            0x1C0..=0x1FF => self.reverb[(r as usize - 0x1C0) / 2],
            0x200..=0x25F => self.voices[(r as usize - 0x200) / 4].volume[(r >> 1 & 1) as usize].level as u16,
            _ => 0,
        }
    }

    pub fn write(&mut self, r: u32, x: u16, irq: &mut IrqController) {
        let set = |v: &mut u32| {
            *v = if r & 2 == 0 { *v & !0xFFFF | x as u32 } else { *v & 0xFFFF | (x as u32) << 16 } & 0xFF_FFFF
        };
        match r {
            0x000..=0x17F => {
                let v = &mut self.voices[(r >> 4) as usize];
                match r & 14 {
                    0 => v.volume[0].write(x),
                    2 => v.volume[1].write(x),
                    4 => v.pitch = x,
                    6 => v.start = x,
                    8 => v.adsr = v.adsr & !0xFFFF | x as u32,
                    10 => v.adsr = v.adsr & 0xFFFF | (x as u32) << 16,
                    12 => v.level = x as i16,
                    _ => {
                        v.repeat = x;
                        v.keep_repeat = true;
                    }
                }
            }
            0x180 => self.main[0].write(x),
            0x182 => self.main[1].write(x),
            0x184 => self.reverb_volume[0] = x as i16,
            0x186 => self.reverb_volume[1] = x as i16,
            0x188 | 0x18A => {
                let first = if r == 0x188 { 0 } else { 16 };
                for i in (0..16).filter(|i| x >> i & 1 != 0 && first + i < 24) {
                    self.key_on(first + i);
                }
            }
            0x18C | 0x18E => {
                let first = if r == 0x18C { 0 } else { 16 };
                for i in (0..16).filter(|i| x >> i & 1 != 0 && first + i < 24) {
                    let v = &mut self.voices[first + i];
                    if v.phase != Phase::Off as u8 {
                        v.phase = Phase::Release as u8;
                        v.ramp = 0;
                    }
                }
            }
            0x190 | 0x192 => set(&mut self.fm),
            0x194 | 0x196 => set(&mut self.noise),
            0x198 | 0x19A => set(&mut self.reverb_on),
            0x1A2 => {
                self.reverb_base = x;
                self.reverb_at = (x as u32) << 3;
            }
            0x1A4 => self.irq_address = x,
            0x1A6 => {
                self.transfer_address = x;
                self.transfer_at = (x as u32) << 3;
            }
            0x1A8 => {
                if self.control >> 4 & 3 == 1 {
                    self.transfer_in(x, irq);
                } else if self.fifo.len() < 32 {
                    self.fifo.push(x);
                }
            }
            0x1AA => {
                self.control = x;
                if x & 0x40 == 0 {
                    self.irq9 = false;
                }
                if x & 0x8000 == 0 {
                    for v in &mut self.voices {
                        v.phase = Phase::Off as u8;
                        v.level = 0;
                    }
                }
                if x >> 4 & 3 == 1 {
                    for h in std::mem::take(&mut self.fifo) {
                        self.transfer_in(h, irq);
                    }
                }
            }
            0x1AC => self.transfer_control = x,
            0x1B0 => self.cd_volume[0] = x as i16,
            0x1B2 => self.cd_volume[1] = x as i16,
            0x1B4 => self.ext_volume[0] = x,
            0x1B6 => self.ext_volume[1] = x,
            0x1C0..=0x1FF => self.reverb[(r as usize - 0x1C0) / 2] = x,
            _ => {}
        }
    }

    fn transfer_in(&mut self, x: u16, irq: &mut IrqController) {
        self.set_ram16(self.transfer_at, x as i16);
        self.touch(self.transfer_at, 2, irq);
        self.transfer_at = self.transfer_at + 2 & (RAM as u32 - 1);
    }

    pub fn dma_write(&mut self, v: u32, irq: &mut IrqController) {
        self.transfer_in(v as u16, irq);
        self.transfer_in((v >> 16) as u16, irq);
    }

    pub fn dma_read(&mut self, irq: &mut IrqController) -> u32 {
        let mut v = 0;
        for s in [0, 16] {
            v |= (self.ram16(self.transfer_at) as u16 as u32) << s;
            self.touch(self.transfer_at, 2, irq);
            self.transfer_at = self.transfer_at + 2 & (RAM as u32 - 1);
        }
        v
    }

    // MARK: Voices

    fn key_on(&mut self, i: usize) {
        let v = &mut self.voices[i];
        v.address = (v.start as u32 & !1) << 3;
        v.phase = Phase::Attack as u8;
        v.level = 0;
        v.ramp = 0;
        v.counter = 0;
        v.history = [0; 2];
        v.before = [0; 3];
        v.block = [0; 28];
        v.decoded = false;
        v.keep_repeat = false;
        v.repeat = v.start;
        self.ended &= !(1 << i);
    }

    fn decode_block(&mut self, i: usize, irq: &mut IrqController) {
        let a = self.voices[i].address as usize & (RAM - 16);
        self.touch(a as u32, 16, irq);
        let raw: [u8; 16] = self.ram[a..a + 16].try_into().unwrap();
        let v = &mut self.voices[i];
        let shift = match raw[0] & 15 {
            s if s > 12 => 9,
            s => s,
        };
        let (f0, f1) = FILTER[(raw[0] >> 4 & 7).min(4) as usize];
        v.flags = raw[1];
        if v.flags & 4 != 0 && !v.keep_repeat {
            v.repeat = (a >> 3) as u16;
        }
        v.before = [v.block[25], v.block[26], v.block[27]];
        let [mut old, mut older] = v.history;
        for n in 0..28 {
            let nibble = raw[2 + n / 2] >> (n % 2 * 4) & 15;
            let s = ((nibble as i16) << 12) as i32 >> shift;
            let s = clamp16(s + (old as i32 * f0 + older as i32 * f1 + 32 >> 6)) as i16;
            v.block[n] = s;
            older = old;
            old = s;
        }
        v.history = [old, older];
        v.decoded = true;
    }

    #[inline(always)]
    fn voice(&mut self, i: usize, modulator: i32, irq: &mut IrqController) -> i32 {
        if self.voices[i].phase == Phase::Off as u8 && !(self.control & 0x40 != 0) {
            self.voices[i].output = 0;
            return 0;
        }
        if !self.voices[i].decoded {
            self.decode_block(i, irq);
        }
        let noise = self.noise >> i & 1 != 0;
        let noise_level = self.noise_level as i16 as i32;
        let fm = i > 0 && self.fm >> i & 1 != 0;
        let v = &mut self.voices[i];

        let mut sample = 0;
        if v.level != 0 {
            sample = if noise {
                noise_level
            } else {
                let at = (v.counter >> 12) as usize;
                let get = |back: usize| if at >= back { v.block[at - back] } else { v.before[3 + at - back] } as i32;
                let g = (v.counter >> 4 & 255) as usize;
                (GAUSS[255 - g] as i32 * get(3) >> 15)
                    + (GAUSS[511 - g] as i32 * get(2) >> 15)
                    + (GAUSS[256 + g] as i32 * get(1) >> 15)
                    + (GAUSS[g] as i32 * get(0) >> 15)
            };
            sample = sample * v.level as i32 >> 15;
        }
        v.output = clamp16(sample) as i16;

        // The envelope.
        let a = v.adsr;
        let mut ramp = Ramp { counter: v.ramp };
        let level = v.level as i32;
        let mut next = level;
        let phase = v.phase;
        match phase {
            1 => {
                next = ramp.step(level, a >> 8 & 0x7F, false, a & 0x8000 != 0, 0x7F);
                if next >= 0x7FFF {
                    v.phase = Phase::Decay as u8;
                }
            }
            2 => {
                next = ramp.step(level, (a >> 4 & 15) << 2, true, true, 0x7C);
                if next <= (((a & 15) + 1) * 0x800) as i32 {
                    v.phase = Phase::Sustain as u8;
                }
            }
            3 => next = ramp.step(level, a >> 22 & 0x7F, a & 1 << 30 != 0, a & 1 << 31 != 0, 0x7F),
            4 => {
                next = ramp.step(level, (a >> 16 & 31) << 2, true, a & 1 << 21 != 0, 0x7C);
                if next == 0 {
                    v.phase = Phase::Off as u8;
                }
            }
            _ => {}
        }
        v.ramp = if v.phase != phase { 0 } else { ramp.counter };
        v.level = next as i16;

        // Move along.
        let mut step = v.pitch as u32;
        if fm {
            let factor = modulator + 0x8000;
            step = (v.pitch as i16 as i32 * factor >> 15) as u32 & 0xFFFF;
        }
        v.counter += step.min(0x4000);
        if v.counter >= 28 << 12 {
            v.counter -= 28 << 12;
            v.decoded = false;
            v.address = v.address + 16 & (RAM as u32 - 1);
            if v.flags & 1 != 0 {
                self.ended |= 1 << i;
                v.address = (v.repeat as u32 & !1) << 3;
                if v.flags & 2 == 0 && !noise {
                    v.phase = Phase::Off as u8;
                    v.level = 0;
                }
            }
        }
        for vol in &mut v.volume {
            vol.tick();
        }
        v.output as i32
    }

    fn tick_noise(&mut self) {
        let step = 4 + (self.control >> 8 & 3) as i32;
        let shift = self.control >> 10 & 15;
        self.noise_timer -= step;
        if self.noise_timer < 0 {
            let n = self.noise_level;
            let parity = (n >> 15 ^ n >> 12 ^ n >> 11 ^ n >> 10 ^ 1) & 1;
            self.noise_level = n << 1 | parity;
            self.noise_timer += 0x20000 >> shift;
            if self.noise_timer < 0 {
                self.noise_timer += 0x20000 >> shift;
            }
        }
    }

    /// Makes one stereo sample.
    pub fn sample(&mut self, cd: [i16; 2], irq: &mut IrqController) {
        let mut mix = [0i32; 2];
        let mut wet = [0i32; 2];
        let mut previous = 0;
        for i in 0..24 {
            previous = self.voice(i, previous, irq);
            if previous != 0 && self.muted >> i & 1 == 0 {
                let l = self.voices[i].volume[0].apply(previous);
                let r = self.voices[i].volume[1].apply(previous);
                mix[0] += l;
                mix[1] += r;
                if self.reverb_on >> i & 1 != 0 {
                    wet[0] += l;
                    wet[1] += r;
                }
            }
        }
        self.tick_noise();
        if self.control & 0x4000 == 0 {
            mix = [0; 2];
            wet = [0; 2];
        }
        if self.control & 1 != 0 {
            for c in 0..2 {
                let v = cd[c] as i32 * self.cd_volume[c] as i32 >> 15;
                mix[c] += v;
                if self.control & 4 != 0 {
                    wet[c] += v;
                }
            }
        }

        // The capture buffers: CD left and right, voices 1 and 3.
        let captured = [cd[0], cd[1], self.voices[1].output, self.voices[3].output];
        for (n, s) in captured.into_iter().enumerate() {
            let a = n as u32 * 0x400 + self.capture;
            self.set_ram16(a, s);
            self.touch(a, 2, irq);
        }
        self.capture = self.capture + 2 & 0x3FF;

        let echo = self.run_reverb(wet);
        for c in 0..2 {
            let s = clamp16(mix[c] + echo[c]);
            self.output.push(clamp16(self.main[c].apply(s)) as i16);
            self.main[c].tick();
        }
        // (Nobody's listening: don't grow for ever.)
        if self.output.len() > 44100 * 4 {
            self.output.drain(..44100 * 2);
        }
    }

    // MARK: Reverb

    fn reverb_address(&self, offset: i32) -> u32 {
        let base = (self.reverb_base as u32) << 3;
        let size = RAM as u32 - base;
        base + ((self.reverb_at - base) as i64 + offset as i64).rem_euclid(size.max(2) as i64) as u32
    }

    /// The reverb runs at half rate: a side each sample, smoothed on the way in and out.
    fn run_reverb(&mut self, input: [i32; 2]) -> [i32; 2] {
        let before = self.reverb_in[0];
        self.reverb_in[0] = input;
        self.odd = !self.odd;
        let held = self.reverb_out;
        if self.odd {
            let halved: [i32; 2] = std::array::from_fn(|c| clamp16((input[c] + before[c]) >> 1));
            let write = self.control & 0x80 != 0;
            let k = self.reverb;
            let vol = |i: usize| k[i] as i16 as i32;
            let addr = |i: usize| (k[i] as i32) << 3;
            let rd = |s: &Self, o: i32| s.ram16(s.reverb_address(o)) as i32;
            let (iir, wall, apf1, apf2) = (vol(2), vol(7), vol(8), vol(9));
            let comb = [vol(3), vol(4), vol(5), vol(6)];
            for c in 0..2 {
                let o = 1 - c;
                let input = halved[c] * vol(30 + c) >> 15;
                if write {
                    // Reflections from the same side, and from the other.
                    for (to, from) in [(10 + c, 16 + c), (18 + c, 24 + o)] {
                        let last = rd(self, addr(to) - 2);
                        let v = (input + (rd(self, addr(from)) * wall >> 15) - last) as i64 * iir as i64 >> 15;
                        self.set_ram16(self.reverb_address(addr(to)), clamp16(v as i32 + last) as i16);
                    }
                }
                // (The registers: comb 1, 2 at 12-15; comb 3, 4 at 20-23.)
                let mut out = (0..4).map(|n| rd(self, addr([12, 14, 20, 22][n] + c)) * comb[n] >> 15).sum::<i32>();
                for (at, delay, gain) in [(26 + c, 0, apf1), (28 + c, 1, apf2)] {
                    let old = rd(self, addr(at) - addr(delay));
                    out = clamp16(out - (old * gain >> 15));
                    if write {
                        self.set_ram16(self.reverb_address(addr(at)), out as i16);
                    }
                    out = clamp16((out * gain >> 15) + old);
                }
                self.reverb_out[c] = out * self.reverb_volume[c] as i32 >> 15;
            }
            let base = (self.reverb_base as u32) << 3;
            self.reverb_at = (self.reverb_at + 2 & (RAM as u32 - 2)).max(base);
            self.reverb_in[1] = held;
            std::array::from_fn(|c| (held[c] + self.reverb_out[c]) >> 1)
        } else {
            held
        }
    }
}

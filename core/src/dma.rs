//! The DMA controller's seven channels.

use crate::bus::{Bus, Irq, IrqController, NEVER};
use crate::sync_fields;

pub const NAMES: [&str; 7] = ["MDEC in", "MDEC out", "GPU", "CD-ROM", "SPU", "PIO", "OTC"];

#[derive(Clone)]
pub struct Channel {
    pub madr: u32,
    pub bcr: u32,
    pub chcr: u32,
    /// When it next does something.
    next: u64,
    /// The transfer's done, but the time it takes hasn't passed.
    finishing: bool,
}
sync_fields!(Channel { madr, bcr, chcr, next, finishing });

pub struct Dma {
    pub channels: [Channel; 7],
    pub dpcr: u32,
    pub dicr: u32,
}
sync_fields!(Dma { channels, dpcr, dicr });

impl Default for Dma {
    fn default() -> Self {
        Dma {
            channels: std::array::from_fn(|_| Channel { madr: 0, bcr: 0, chcr: 0, next: NEVER, finishing: false }),
            dpcr: 0x0765_4321,
            dicr: 0,
        }
    }
}

const BUSY: u32 = 1 << 24;
const TRIGGER: u32 = 1 << 28;

impl Dma {
    pub fn next_event(&self) -> u64 {
        self.channels.iter().map(|c| c.next).min().unwrap()
    }

    fn enabled(&self, ch: usize) -> bool {
        self.dpcr & 8 << (ch * 4) != 0
    }

    pub fn read(&self, r: u32) -> u32 {
        match r >> 4 {
            ch @ 0..=6 => {
                let c = &self.channels[ch as usize];
                match r & 12 {
                    0 => c.madr,
                    4 => c.bcr,
                    _ => c.chcr,
                }
            }
            _ => match r & 12 {
                0 => self.dpcr,
                4 => self.dicr,
                _ => u32::MAX,
            },
        }
    }

    /// (Narrow stores write the whole register, with the value in its lane.)
    pub fn write(&mut self, r: u32, v: u32, now: u64, irq: &mut IrqController) {
        match (r >> 4, r & 12) {
            (ch @ 0..=6, 0) => self.channels[ch as usize].madr = v & 0xFF_FFFF,
            (ch @ 0..=6, 4) => self.channels[ch as usize].bcr = v,
            (ch @ 0..=6, _) => {
                let c = &mut self.channels[ch as usize];
                // OTC only goes one way.
                c.chcr = if ch == 6 { v & 0x5100_0000 | 2 } else { v & 0x7177_0703 };
                if c.chcr & BUSY == 0 {
                    c.next = NEVER;
                    c.finishing = false;
                } else {
                    self.start(ch as usize, now);
                }
            }
            (7, 0) => {
                self.dpcr = v;
                for ch in 0..7 {
                    self.start(ch, now);
                }
            }
            (7, 4) => {
                self.dicr = self.dicr & 0x7F00_0000 & !v | self.dicr & 1 << 31 | v & 0x00FF_803F;
                self.update_master(irq);
            }
            _ => {}
        }
    }

    fn start(&mut self, ch: usize, now: u64) {
        let enabled = self.enabled(ch);
        let c = &mut self.channels[ch];
        if !enabled || c.chcr & BUSY == 0 || c.next != NEVER {
            return;
        }
        // Bursts wait for the trigger bit, unless the device is asking.
        if matches!(ch, 3 | 5 | 6) && c.chcr >> 9 & 3 == 0 && c.chcr & TRIGGER == 0 {
            return;
        }
        c.next = now;
    }

    /// A device may be ready for a channel that was waiting for it.
    pub fn kick(&mut self, ch: usize, now: u64) {
        self.start(ch, now);
    }

    fn update_master(&mut self, irq: &mut IrqController) {
        let was = self.dicr >> 31;
        let flags = self.dicr >> 24 & 0x7F;
        let enables = self.dicr >> 16 & 0x7F;
        let on = self.dicr & 1 << 15 != 0 || self.dicr & 1 << 23 != 0 && flags & enables != 0;
        self.dicr = self.dicr & 0x7FFF_FFFF | (on as u32) << 31;
        if on && was == 0 {
            irq.raise(Irq::Dma);
        }
    }

    fn complete(&mut self, ch: usize, irq: &mut IrqController) {
        let c = &mut self.channels[ch];
        c.chcr &= !(BUSY | TRIGGER);
        c.next = NEVER;
        c.finishing = false;
        if self.dicr & 1 << (16 + ch) != 0 {
            self.dicr |= 1 << (24 + ch);
            self.update_master(irq);
        }
    }
}

impl Bus {
    pub fn run_dma(&mut self) {
        for ch in 0..7 {
            if self.dma.channels[ch].next > self.now {
                continue;
            }
            if self.dma.channels[ch].finishing {
                self.dma.complete(ch, &mut self.irq);
            } else {
                self.dma_step(ch);
            }
        }
    }

    fn dma_finish_after(&mut self, ch: usize, cycles: u64) {
        let c = &mut self.dma.channels[ch];
        c.finishing = true;
        c.next = self.now + cycles;
    }

    fn dma_step(&mut self, ch: usize) {
        let chcr = self.dma.channels[ch].chcr;
        let from_ram = chcr & 1 != 0;
        let step: u32 = if chcr & 2 != 0 { 4u32.wrapping_neg() } else { 4 };
        match chcr >> 9 & 3 {
            2 if ch == 2 => self.dma_list(),
            1 if ch < 2 => self.dma_mdec(ch, step),
            sync => {
                let bcr = self.dma.channels[ch].bcr;
                let size = match bcr & 0xFFFF {
                    0 => 0x1_0000,
                    n => n,
                };
                let words = if sync == 0 { size } else { size * (bcr >> 16).max(1) };
                let mut a = self.dma.channels[ch].madr;
                match ch {
                    6 => {
                        // An empty ordering table, each entry pointing at the one before.
                        for i in 0..words {
                            let v = if i == words - 1 { 0xFF_FFFF } else { a.wrapping_sub(4) & 0x1F_FFFF };
                            self.set_ram32(a, v);
                            a = a.wrapping_sub(4);
                        }
                    }
                    2 if from_ram => {
                        for _ in 0..words {
                            let v = self.ram32(a);
                            self.gpu.gp0(v, self.now, &mut self.irq);
                            a = a.wrapping_add(step);
                        }
                    }
                    2 => {
                        for _ in 0..words {
                            let v = self.gpu.read_data();
                            self.set_ram32(a, v);
                            a = a.wrapping_add(step);
                        }
                    }
                    3 => {
                        for _ in 0..words {
                            let v = u32::from_le_bytes(std::array::from_fn(|_| self.cdrom.read_data()));
                            self.set_ram32(a, v);
                            a = a.wrapping_add(step);
                        }
                    }
                    4 if from_ram => {
                        for _ in 0..words {
                            let v = self.ram32(a);
                            self.spu.dma_write(v, &mut self.irq);
                            a = a.wrapping_add(step);
                        }
                    }
                    4 => {
                        for _ in 0..words {
                            let v = self.spu.dma_read(&mut self.irq);
                            self.set_ram32(a, v);
                            a = a.wrapping_add(step);
                        }
                    }
                    0 => {
                        for _ in 0..words {
                            let v = self.ram32(a);
                            self.mdec.write_data(v);
                            a = a.wrapping_add(step);
                        }
                        self.dma.kick(1, self.now);
                    }
                    1 => {
                        for _ in 0..words {
                            let v = self.mdec.read_data();
                            self.set_ram32(a, v);
                            a = a.wrapping_add(step);
                        }
                    }
                    _ => {}
                }
                if sync == 1 {
                    let c = &mut self.dma.channels[ch];
                    c.madr = a & 0xFF_FFFF;
                    c.bcr &= 0xFFFF;
                }
                let cycles = words as u64 * [1, 1, 1, 24, 8, 20, 1][ch];
                if ch == 2 {
                    // The GPU takes a picture as fast as it comes, so the CPU hardly gets the bus.
                    self.now += words as u64 * if from_ram { 27 } else { 35 } / 16;
                    self.dma_finish_after(ch, 1);
                } else if sync == 0 {
                    // A burst holds the bus, and so the CPU.
                    self.now += cycles;
                    self.dma.complete(ch, &mut self.irq);
                } else {
                    self.dma_finish_after(ch, cycles);
                }
            }
        }
    }

    /// The MDEC's channels move a block each time it's ready for one.
    fn dma_mdec(&mut self, ch: usize, step: u32) {
        loop {
            let ready = if ch == 0 { self.mdec.wants_input() } else { self.mdec.has_output() };
            if !ready {
                self.dma.channels[ch].next = NEVER; // until it's kicked
                return;
            }
            let c = &self.dma.channels[ch];
            let (mut a, size, blocks) = (c.madr, c.bcr & 0xFFFF, c.bcr >> 16);
            for _ in 0..size {
                if ch == 0 {
                    let v = self.ram32(a);
                    self.mdec.write_data(v);
                } else {
                    let v = self.mdec.read_data();
                    self.set_ram32(a, v);
                }
                a = a.wrapping_add(step);
            }
            self.now += size as u64;
            let c = &mut self.dma.channels[ch];
            c.madr = a & 0xFF_FFFF;
            c.bcr = size | blocks.wrapping_sub(1) << 16;
            self.dma.kick(1 - ch, self.now);
            if blocks <= 1 {
                self.dma_finish_after(ch, 0);
                return;
            }
        }
    }

    /// The GPU's linked list: a slice at a time, as fast as it can draw.
    fn dma_list(&mut self) {
        let mut a = self.dma.channels[2].madr;
        let mut budget = 400i32;
        loop {
            let head = self.ram32(a);
            let words = head >> 24;
            for i in 0..words {
                let v = self.ram32(a.wrapping_add(4 + i * 4));
                self.gpu.gp0(v, self.now, &mut self.irq);
            }
            budget -= words as i32 + 8;
            a = head & 0xFF_FFFF;
            self.dma.channels[2].madr = a;
            let busy = self.gpu.busy_until;
            if a & 0x80_0000 != 0 {
                self.dma_finish_after(2, 1);
                return;
            }
            if budget < 0 || busy > self.now + 200 {
                // Walking the list takes the bus from the CPU some of the time.
                let spent = (400 - budget) as u64;
                self.now += spent * 3 / 8;
                self.dma.channels[2].next = busy.max(self.now + spent * 5 / 8);
                return;
            }
        }
    }
}

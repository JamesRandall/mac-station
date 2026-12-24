//! The memory map, the interrupt controller, and the schedule that keeps
//! the devices in step with the CPU.

use crate::cdrom::CdRom;
use crate::dma::Dma;
use crate::gpu::Gpu;
use crate::mdec::Mdec;
use crate::sio::Sio;
use crate::spu::Spu;
use crate::state::{State, Sync};
use crate::sync_fields;
use crate::timers::Timers;

/// The CPU's clock: 44100 * 768 Hz.
pub const CPU_HZ: u64 = 33_868_800;
pub const RAM_SIZE: usize = 2 << 20;
pub const BIOS_SIZE: usize = 512 << 10;
/// No event: far in the future.
pub const NEVER: u64 = u64::MAX;

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Irq {
    VBlank = 0,
    Gpu = 1,
    CdRom = 2,
    Dma = 3,
    Timer0 = 4,
    Timer1 = 5,
    Timer2 = 6,
    Pad = 7,
    Sio = 8,
    Spu = 9,
}

#[derive(Default)]
pub struct IrqController {
    pub stat: u32,
    pub mask: u32,
}
sync_fields!(IrqController { stat, mask });

impl IrqController {
    #[inline(always)]
    pub fn line(&self) -> bool {
        self.stat & self.mask != 0
    }
    pub fn raise(&mut self, i: Irq) {
        self.stat |= 1 << i as u32;
    }
}

pub struct Bus {
    pub ram: Box<[u8; RAM_SIZE]>,
    pub scratch: Box<[u8; 1024]>,
    pub bios: Box<[u8; BIOS_SIZE]>,
    /// Now, in CPU cycles since power on.
    pub now: u64,
    pub next_event: u64,
    pub irq: IrqController,
    pub dma: Dma,
    pub timers: Timers,
    pub gpu: Gpu,
    pub spu: Spu,
    pub cdrom: CdRom,
    pub sio: Sio,
    pub mdec: Mdec,
    /// Memory control 1 (timings and base addresses), then RAM_SIZE.
    pub mem_ctrl: [u32; 9],
    pub ram_size: u32,
    pub post: u8,
}

fn zeroed<const N: usize>() -> Box<[u8; N]> {
    vec![0u8; N].into_boxed_slice().try_into().unwrap()
}

impl Default for Bus {
    fn default() -> Self {
        Bus {
            ram: zeroed(), scratch: zeroed(), bios: zeroed(), now: 0, next_event: 0,
            irq: Default::default(), dma: Default::default(), timers: Default::default(), gpu: Default::default(),
            spu: Default::default(), cdrom: Default::default(), sio: Default::default(), mdec: Default::default(),
            mem_ctrl: [0x1F00_0000, 0x1F80_2000, 0x0013_243F, 0x0000_3022, 0x0013_243F, 0x2009_31E1, 0x0002_0843, 0x0007_0777, 0x0003_1125],
            ram_size: 0xB88, post: 0,
        }
    }
}

impl Sync for Bus {
    fn sync(&mut self, s: &mut State) {
        s.bytes(&mut self.ram[..]);
        s.bytes(&mut self.scratch[..]);
        self.now.sync(s);
        self.next_event.sync(s);
        self.irq.sync(s);
        self.dma.sync(s);
        self.timers.sync(s);
        self.gpu.sync(s);
        self.spu.sync(s);
        // (What varies in length goes last, so snapshots line up and can share pages.)
        self.sio.sync(s);
        self.cdrom.sync(s);
        self.mdec.sync(s);
        self.mem_ctrl.sync(s);
        self.ram_size.sync(s);
        self.post.sync(s);
    }
}

macro_rules! rd {
    ($t:ty, $mem:expr, $at:expr) => {{
        const N: usize = size_of::<$t>();
        let at = $at as usize & ($mem.len() - 1) & !(N - 1);
        <$t>::from_le_bytes($mem[at..at + N].try_into().unwrap())
    }};
}
macro_rules! wr {
    ($t:ty, $mem:expr, $at:expr, $v:expr) => {{
        const N: usize = size_of::<$t>();
        let at = $at as usize & ($mem.len() - 1) & !(N - 1);
        $mem[at..at + N].copy_from_slice(&($v as $t).to_le_bytes());
    }};
}

const RAM_READ: u64 = 4;

macro_rules! reads {
    ($name:ident, $t:ty, $bytes:expr) => {
        #[inline(always)]
        pub fn $name(&mut self, a: u32) -> u32 {
            let p = a & 0x1FFF_FFFF;
            if p < 0x80_0000 {
                self.now += RAM_READ;
                rd!($t, self.ram, p) as u32
            } else if p & !0x3FF == 0x1F80_0000 {
                rd!($t, self.scratch, p) as u32
            } else if p & !0x7_FFFF == 0x1FC0_0000 {
                self.now += 6 * $bytes;
                rd!($t, self.bios, p) as u32
            } else {
                self.io_read(p, $bytes)
            }
        }
    };
}
macro_rules! writes {
    ($name:ident, $t:ty, $bytes:expr) => {
        #[inline(always)]
        pub fn $name(&mut self, a: u32, v: u32) {
            let p = a & 0x1FFF_FFFF;
            if p < 0x80_0000 {
                wr!($t, self.ram, p, v);
            } else if p & !0x3FF == 0x1F80_0000 {
                wr!($t, self.scratch, p, v);
            } else {
                self.io_write(p, v, $bytes);
            }
        }
    };
}

impl Bus {
    reads!(read32, u32, 4);
    reads!(read16, u16, 2);
    reads!(read8, u8, 1);
    writes!(write32, u32, 4);
    writes!(write16, u16, 2);
    writes!(write8, u8, 1);

    #[inline(always)]
    pub fn fetch(&mut self, a: u32) -> Option<u32> {
        let p = a & 0x1FFF_FFFF;
        if p < 0x80_0000 {
            Some(rd!(u32, self.ram, p))
        } else if p & !0x7_FFFF == 0x1FC0_0000 {
            Some(rd!(u32, self.bios, p))
        } else {
            self.fetch_elsewhere(p)
        }
    }

    /// Code can run from some devices' registers, but not from the scratchpad.
    #[inline(never)]
    fn fetch_elsewhere(&mut self, p: u32) -> Option<u32> {
        match p {
            0x1F00_0000..=0x1F7F_FFFF => Some(u32::MAX),
            0x1F80_1080..=0x1F80_10FF | 0x1F80_1C00..=0x1F80_1FFF => Some(self.io_read(p, 4)),
            _ => None,
        }
    }

    #[inline(always)]
    pub fn fetch_line_cost(&self, a: u32, words: u32) -> u64 {
        if a & 0x1FFF_FFFF < 0x80_0000 { 3 + words as u64 } else { 24 * words as u64 }
    }
    #[inline(always)]
    pub fn fetch_word_cost(&self, a: u32) -> u64 {
        if a & 0x1FFF_FFFF < 0x80_0000 { 4 } else { 24 }
    }

    // MARK: Looking without touching (the debugger, DMA)

    pub fn peek8(&self, a: u32) -> u8 {
        let p = a & 0x1FFF_FFFF;
        if p < 0x80_0000 {
            self.ram[p as usize & (RAM_SIZE - 1)]
        } else if p & !0x3FF == 0x1F80_0000 {
            self.scratch[p as usize & 0x3FF]
        } else if p & !0x7_FFFF == 0x1FC0_0000 {
            self.bios[p as usize & (BIOS_SIZE - 1)]
        } else {
            0xFF
        }
    }
    pub fn peek16(&self, a: u32) -> u32 {
        self.peek8(a) as u32 | (self.peek8(a + 1) as u32) << 8
    }
    pub fn peek32(&self, a: u32) -> u32 {
        let p = a & 0x1FFF_FFFF;
        if p < 0x80_0000 {
            rd!(u32, self.ram, p)
        } else {
            u32::from_le_bytes(std::array::from_fn(|i| self.peek8(a.wrapping_add(i as u32))))
        }
    }
    /// Whether there's memory there (rather than a device, or nothing).
    pub fn is_memory(a: u32) -> bool {
        let p = a & 0x1FFF_FFFF;
        a < 0xC000_0000 && (p < 0x80_0000 || p & !0x3FF == 0x1F80_0000 || p & !0x7_FFFF == 0x1FC0_0000)
    }
    /// Changes memory for the debugger. The BIOS can't be.
    pub fn poke8(&mut self, a: u32, v: u8) -> bool {
        let p = a & 0x1FFF_FFFF;
        if p < 0x80_0000 {
            self.ram[p as usize & (RAM_SIZE - 1)] = v;
        } else if p & !0x3FF == 0x1F80_0000 {
            self.scratch[p as usize & 0x3FF] = v;
        } else {
            return false;
        }
        true
    }
    pub fn ram32(&self, a: u32) -> u32 {
        rd!(u32, self.ram, a)
    }
    pub fn set_ram32(&mut self, a: u32, v: u32) {
        wr!(u32, self.ram, a, v)
    }
    pub fn cstring(&self, a: u32, max: usize) -> String {
        let b: Vec<u8> = (0..max as u32).map(|i| self.peek8(a.wrapping_add(i))).take_while(|&c| c != 0).collect();
        String::from_utf8_lossy(&b).into_owned()
    }

    // MARK: Devices

    #[inline(never)]
    fn io_read(&mut self, p: u32, bytes: u32) -> u32 {
        let shift = (p & 3) * 8;
        self.now += 2;
        match p {
            0x1F80_1000..=0x1F80_1023 => self.mem_ctrl[(p as usize - 0x1F80_1000) / 4] >> shift,
            0x1F80_1040..=0x1F80_105F => {
                self.sio.read(p, bytes, self.now)
            }
            0x1F80_1060..=0x1F80_1063 => self.ram_size >> shift,
            0x1F80_1070..=0x1F80_1073 => self.irq.stat >> shift,
            0x1F80_1074..=0x1F80_1077 => self.irq.mask >> shift,
            0x1F80_1080..=0x1F80_10FF => self.dma.read(p & 0x7C) >> shift,
            0x1F80_1100..=0x1F80_112F => {
                let v = self.timers.read(p >> 4 & 3, p & 12, self.now);
                self.reschedule();
                v
            }
            0x1F80_1800..=0x1F80_1803 => {
                self.now += 1 + 6 * bytes as u64;
                // (The address doesn't go up during a wider read.)
                (0..bytes).fold(0, |v, i| v | (self.cdrom.read(p & 3, self.now) as u32) << (8 * i))
            }
            0x1F80_1810 => self.gpu.read_data(),
            0x1F80_1814..=0x1F80_1817 => self.gpu.status(self.now) >> shift,
            0x1F80_1820 => {
                let v = self.mdec.read_data();
                self.kick_mdec_dma();
                v
            }
            0x1F80_1824 => self.mdec.status(),
            0x1F80_1C00..=0x1F80_1FFF => {
                self.now += if bytes == 4 { 35 } else { 14 };
                let lo = self.spu.read(p & 0x3FE);
                match bytes {
                    4 => lo as u32 | (self.spu.read((p & 0x3FE) + 2) as u32) << 16,
                    1 => (lo >> ((p & 1) * 8)) as u32 & 0xFF,
                    _ => lo as u32,
                }
            }
            0x1F80_2021 => 0x0C, // (The debug UART: always ready to send.)
            0x1F00_0000..=0x1F7F_FFFF | 0x1F80_2000..=0x1F80_2FFF => {
                self.now += 6 * bytes as u64;
                u32::MAX >> (32 - 8 * bytes)
            }
            _ => u32::MAX >> (32 - 8 * bytes),
        }
    }

    #[inline(never)]
    fn io_write(&mut self, p: u32, v: u32, bytes: u32) {
        // Narrow stores to 32-bit registers put the value in its lane.
        let shift = (p & 3) * 8;
        let w = v << shift;
        match p {
            0x1F80_1000..=0x1F80_1023 => self.mem_ctrl[(p as usize - 0x1F80_1000) / 4] = w,
            0x1F80_1040..=0x1F80_105F => {
                self.sio.write(p, v, self.now, &mut self.irq);
                self.reschedule();
            }
            0x1F80_1060 => self.ram_size = w,
            0x1F80_1070..=0x1F80_1073 => self.irq.stat &= if bytes < 4 { w | !((u32::MAX >> (32 - 8 * bytes)) << shift) } else { w },
            0x1F80_1074..=0x1F80_1077 => self.irq.mask = w & 0x7FF,
            0x1F80_1080..=0x1F80_10FF => {
                self.dma.write(p & 0x7C, w, self.now, &mut self.irq);
                self.reschedule();
            }
            0x1F80_1100..=0x1F80_112F => {
                self.timers.write(p >> 4 & 3, p & 12, w, self.now);
                self.reschedule();
            }
            0x1F80_1800..=0x1F80_1803 => {
                self.cdrom.write(p & 3, v as u8, self.now, &mut self.irq);
                self.reschedule();
            }
            0x1F80_1810 => {
                self.gpu.gp0(w, self.now, &mut self.irq);
            }
            0x1F80_1814 => {
                self.gpu.gp1(w, self.now);
                self.timers.set_dot_divider(self.gpu.dot_divider(), self.now);
                self.reschedule();
            }
            0x1F80_1820 => {
                self.mdec.write_data(w);
                self.kick_mdec_dma();
            }
            0x1F80_1824 => {
                self.mdec.write_control(w);
                self.kick_mdec_dma();
            }
            0x1F80_1C00..=0x1F80_1FFF => {
                self.spu.write(p & 0x3FE, v as u16, &mut self.irq);
                if bytes == 4 {
                    self.spu.write((p & 0x3FE) + 2, (v >> 16) as u16, &mut self.irq);
                }
            }
            0x1F80_2041 => self.post = v as u8,
            _ => {}
        }
    }

    fn kick_mdec_dma(&mut self) {
        self.dma.kick(0, self.now);
        self.dma.kick(1, self.now);
        self.reschedule();
    }

    // MARK: The schedule

    pub fn reschedule(&mut self) {
        self.next_event = self
            .gpu
            .next_event
            .min(self.timers.next_event)
            .min(self.spu.next_event)
            .min(self.cdrom.next_event())
            .min(self.sio.next_event)
            .min(self.dma.next_event());
    }

    /// Runs whatever's due.
    #[inline(never)]
    pub fn run_events(&mut self) {
        let now = self.now;
        if self.gpu.next_event <= now {
            self.gpu.line_event(&mut self.irq, &mut self.timers);
        }
        if self.timers.next_event <= now {
            self.timers.run(now);
        }
        self.timers.take_irqs(&mut self.irq);
        if self.cdrom.next_event() <= now {
            self.cdrom.run(now, &mut self.irq);
        }
        while self.spu.next_event <= now {
            let cd = self.cdrom.audio_sample();
            self.spu.sample(cd, &mut self.irq);
            self.spu.next_event += 768;
        }
        if self.sio.next_event <= now {
            self.sio.run(now, &mut self.irq);
        }
        if self.dma.next_event() <= now {
            self.run_dma();
        }
        self.reschedule();
    }
}

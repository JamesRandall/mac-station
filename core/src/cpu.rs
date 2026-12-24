//! The R3000A: an interpreter with load and branch delay slots, the
//! instruction cache's timing, COP0 and precise exceptions.

use crate::bus::Bus;
use crate::gte::Gte;
use crate::sync_fields;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Exception {
    Interrupt = 0,
    AddressLoad = 4,
    AddressStore = 5,
    BusFetch = 6,
    BusData = 7,
    Syscall = 8,
    Break = 9,
    Reserved = 10,
    CopUnusable = 11,
    Overflow = 12,
}

impl Exception {
    pub fn name(code: u32) -> &'static str {
        match code {
            0 => "interrupt",
            4 => "address error (load)",
            5 => "address error (store)",
            6 => "bus error (fetch)",
            7 => "bus error (data)",
            8 => "syscall",
            9 => "break",
            10 => "reserved instruction",
            11 => "coprocessor unusable",
            12 => "overflow",
            _ => "unknown",
        }
    }
}

const NONE: u32 = 63;

pub struct Cpu {
    /// R0 to R31; the rest is where writes to "no register" go.
    pub regs: [u32; 64],
    pub hi: u32,
    pub lo: u32,
    /// The instruction to run next, and the one after.
    pub pc: u32,
    pub npc: u32,
    /// The instruction running now.
    pub current_pc: u32,
    /// The next instruction is in a branch's delay slot.
    pub in_delay: bool,
    branch_taken: bool,
    load_reg: u32,
    load_val: u32,
    next_load_reg: u32,
    next_load_val: u32,
    pub sr: u32,
    pub cause: u32,
    pub epc: u32,
    pub bad_vaddr: u32,
    pub tar: u32,
    pub dcic: u32,
    pub bpc: u32,
    pub bda: u32,
    pub bpcm: u32,
    pub bdam: u32,
    pub cache_control: u32,
    /// The address each line of the instruction cache holds, bits 0-3 which of its words.
    icache: [u32; 256],
    pub gte: Gte,
    gte_done: u64,
    muldiv_done: u64,
    /// How many exceptions there have been, and the last one's code (not interrupts), for the debugger.
    pub exceptions: u64,
    pub last_exception: u32,
    pub interrupts: u64,
    pub instructions: u64,
}

sync_fields!(Cpu {
    regs, hi, lo, pc, npc, current_pc, in_delay, branch_taken, load_reg, load_val, next_load_reg, next_load_val,
    sr, cause, epc, bad_vaddr, tar, dcic, bpc, bda, bpcm, bdam, cache_control, icache, gte, gte_done, muldiv_done,
    exceptions, last_exception, interrupts, instructions,
});

impl Default for Cpu {
    fn default() -> Self {
        Cpu {
            regs: [0; 64], hi: 0, lo: 0,
            pc: 0xBFC0_0000, npc: 0xBFC0_0004, current_pc: 0xBFC0_0000,
            in_delay: false, branch_taken: false,
            load_reg: NONE, load_val: 0, next_load_reg: NONE, next_load_val: 0,
            sr: 0x0040_0000, cause: 0, epc: 0, bad_vaddr: 0, tar: 0, dcic: 0, bpc: 0, bda: 0, bpcm: 0, bdam: 0,
            cache_control: 0, icache: [0; 256], gte: Gte::default(), gte_done: 0, muldiv_done: 0,
            exceptions: 0, last_exception: 0, interrupts: 0, instructions: 0,
        }
    }
}

#[inline(always)]
fn simm(op: u32) -> u32 {
    op as i16 as i32 as u32
}
#[inline(always)]
fn rs(op: u32) -> usize {
    (op >> 21 & 31) as usize
}
#[inline(always)]
fn rt(op: u32) -> usize {
    (op >> 16 & 31) as usize
}
#[inline(always)]
fn rd(op: u32) -> usize {
    (op >> 11 & 31) as usize
}

impl Cpu {
    #[inline(always)]
    fn r(&self, i: usize) -> u32 {
        self.regs[i & 63]
    }

    #[inline(always)]
    fn set(&mut self, i: usize, v: u32) {
        self.regs[i & 63] = v;
        self.regs[0] = 0;
        // A write beats the load it overtakes.
        if self.load_reg == i as u32 {
            self.load_reg = NONE;
        }
    }

    #[inline(always)]
    fn load(&mut self, i: usize, v: u32) {
        if i == 0 {
            return;
        }
        if self.load_reg == i as u32 {
            self.load_reg = NONE;
        }
        self.next_load_reg = i as u32;
        self.next_load_val = v;
    }

    /// Go somewhere, as the debugger or a loader does: nothing pending comes along.
    pub fn jump(&mut self, pc: u32) {
        self.settle();
        self.pc = pc;
        self.npc = pc.wrapping_add(4);
        self.in_delay = false;
        self.branch_taken = false;
    }

    /// Finish a pending load now.
    pub fn settle(&mut self) {
        self.regs[(self.load_reg & 63) as usize] = self.load_val;
        self.load_reg = NONE;
        self.regs[0] = 0;
    }

    /// The registers as a program would see them once pending loads land.
    pub fn visible_reg(&self, i: usize) -> u32 {
        if self.load_reg == i as u32 && i != 0 { self.load_val } else { self.regs[i & 31] }
    }

    #[inline(always)]
    pub fn cache_isolated(&self) -> bool {
        self.sr & 0x1_0000 != 0
    }

    #[inline(always)]
    fn fetch(&mut self, bus: &mut Bus, pc: u32) -> Option<u32> {
        // KUSEG and KSEG0 are cached, KSEG1 isn't.
        if pc < 0xA000_0000 {
            let line = (pc >> 4 & 0xFF) as usize;
            let tag = pc & 0x1FFF_FFF0;
            let word = 1 << (pc >> 2 & 3);
            let entry = self.icache[line];
            if entry & !15 != tag || entry & word == 0 {
                // A miss fills from the word wanted to the end of the line.
                let first = pc >> 2 & 3;
                let words = 4 - first;
                let valid = (15u32 << first) & 15;
                self.icache[line] = tag | valid | if entry & !15 == tag { entry & 15 } else { 0 };
                bus.now += bus.fetch_line_cost(pc, words);
            }
        } else {
            bus.now += bus.fetch_word_cost(pc);
        }
        bus.fetch(pc)
    }

    pub fn exception(&mut self, code: Exception, cop: u32) {
        let c = code as u32;
        self.cause = self.cause & 0xFF00 | c << 2 | cop << 28;
        if self.in_delay {
            self.epc = self.current_pc.wrapping_sub(4);
            self.cause |= 1 << 31;
            if self.branch_taken {
                self.cause |= 1 << 30;
            }
            self.tar = self.pc;
        } else {
            self.epc = self.current_pc;
        }
        self.sr = self.sr & !0x3F | (self.sr << 2 & 0x3F);
        let vector = if self.sr & 0x40_0000 != 0 { 0xBFC0_0180 } else { 0x8000_0080 };
        self.pc = vector;
        self.npc = vector + 4;
        self.in_delay = false;
        self.branch_taken = false;
        if code == Exception::Interrupt {
            self.interrupts += 1;
        } else {
            self.exceptions += 1;
            self.last_exception = c;
        }
    }

    #[inline(always)]
    fn branch(&mut self, taken: bool, op: u32, next_delay: &mut bool) {
        *next_delay = true;
        if taken {
            // (npc is already past the delay slot.)
            self.npc = self.pc.wrapping_add(simm(op) << 2);
            self.branch_taken = true;
        }
    }

    /// Runs one instruction.
    #[inline(always)]
    pub fn step(&mut self, bus: &mut Bus) {
        let pc = self.pc;
        self.current_pc = pc;

        self.cause = self.cause & !0x400 | (bus.irq.line() as u32) << 10;
        if self.sr & 1 != 0 && self.sr & self.cause & 0x700 != 0 {
            // A GTE command that an interrupt lands on runs anyway: handlers know to step over it.
            let op = bus.peek32(pc);
            if op >> 25 == 0x25 && self.sr & 0x4000_0000 != 0 {
                self.gte.command(op);
            }
            self.advance_loads();
            self.exception(Exception::Interrupt, 0);
            bus.now += 1;
            return;
        }
        if pc & 3 != 0 || (pc as i32) < 0 && self.sr & 2 != 0 {
            self.bad_vaddr = pc;
            self.advance_loads();
            self.exception(Exception::AddressLoad, 0);
            bus.now += 1;
            return;
        }

        let Some(op) = self.fetch(bus, pc) else {
            self.advance_loads();
            self.exception(Exception::BusFetch, 0);
            bus.now += 1;
            return;
        };
        self.pc = self.npc;
        self.npc = self.npc.wrapping_add(4);
        bus.now += 1;
        self.instructions += 1;
        let mut next_delay = false;
        let was_taken = std::mem::replace(&mut self.branch_taken, false);

        macro_rules! raise {
            ($e:expr) => { raise!($e, 0) };
            ($e:expr, $cop:expr) => {{
                self.branch_taken = was_taken;
                self.advance_loads();
                self.exception($e, $cop);
                return;
            }};
        }
        macro_rules! addr {
            () => { self.r(rs(op)).wrapping_add(simm(op)) };
        }
        macro_rules! load_checked {
            ($mask:expr, $read:expr) => {{
                let a = addr!();
                if a & $mask != 0 || (a as i32) < 0 && self.sr & 2 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressLoad);
                }
                let v: u32 = $read(&mut *bus, a);
                self.load(rt(op), v);
            }};
        }
        macro_rules! store_checked {
            ($mask:expr, $write:expr) => {{
                let a = addr!();
                if a & $mask != 0 || (a as i32) < 0 && self.sr & 2 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressStore);
                }
                let v = self.r(rt(op));
                if self.cache_isolated() {
                    self.isolated_store(a);
                } else if a == 0xFFFE_0130 {
                    self.cache_control = v;
                } else {
                    $write(&mut *bus, a, v);
                }
            }};
        }

        match op >> 26 {
            0x00 => match op & 63 {
                0x00 => self.set(rd(op), self.r(rt(op)) << (op >> 6 & 31)),
                0x02 => self.set(rd(op), self.r(rt(op)) >> (op >> 6 & 31)),
                0x03 => self.set(rd(op), (self.r(rt(op)) as i32 >> (op >> 6 & 31)) as u32),
                0x04 => self.set(rd(op), self.r(rt(op)) << (self.r(rs(op)) & 31)),
                0x06 => self.set(rd(op), self.r(rt(op)) >> (self.r(rs(op)) & 31)),
                0x07 => self.set(rd(op), (self.r(rt(op)) as i32 >> (self.r(rs(op)) & 31)) as u32),
                0x08 => {
                    next_delay = true;
                    self.npc = self.r(rs(op));
                    self.branch_taken = true;
                }
                0x09 => {
                    next_delay = true;
                    let to = self.r(rs(op));
                    self.set(rd(op), self.npc);
                    self.npc = to;
                    self.branch_taken = true;
                }
                0x0C => raise!(Exception::Syscall),
                0x0D => raise!(Exception::Break),
                0x10 => {
                    self.wait_muldiv(bus);
                    self.set(rd(op), self.hi)
                }
                0x11 => self.hi = self.r(rs(op)),
                0x12 => {
                    self.wait_muldiv(bus);
                    self.set(rd(op), self.lo)
                }
                0x13 => self.lo = self.r(rs(op)),
                0x18 => {
                    let a = self.r(rs(op)) as i32;
                    let v = a as i64 * self.r(rt(op)) as i32 as i64;
                    self.hi = (v >> 32) as u32;
                    self.lo = v as u32;
                    self.muldiv_done = bus.now + mult_cycles(if a < 0 { !a as u32 } else { a as u32 });
                }
                0x19 => {
                    let a = self.r(rs(op));
                    let v = a as u64 * self.r(rt(op)) as u64;
                    self.hi = (v >> 32) as u32;
                    self.lo = v as u32;
                    self.muldiv_done = bus.now + mult_cycles(a);
                }
                0x1A => {
                    let (n, d) = (self.r(rs(op)) as i32, self.r(rt(op)) as i32);
                    if d == 0 {
                        self.hi = n as u32;
                        self.lo = if n >= 0 { u32::MAX } else { 1 };
                    } else {
                        self.lo = n.wrapping_div(d) as u32;
                        self.hi = n.wrapping_rem(d) as u32;
                    }
                    self.muldiv_done = bus.now + 36;
                }
                0x1B => {
                    let (n, d) = (self.r(rs(op)), self.r(rt(op)));
                    self.lo = n.checked_div(d).unwrap_or(u32::MAX);
                    self.hi = n.checked_rem(d).unwrap_or(n);
                    self.muldiv_done = bus.now + 36;
                }
                0x20 => match (self.r(rs(op)) as i32).checked_add(self.r(rt(op)) as i32) {
                    Some(v) => self.set(rd(op), v as u32),
                    None => raise!(Exception::Overflow),
                },
                0x21 => self.set(rd(op), self.r(rs(op)).wrapping_add(self.r(rt(op)))),
                0x22 => match (self.r(rs(op)) as i32).checked_sub(self.r(rt(op)) as i32) {
                    Some(v) => self.set(rd(op), v as u32),
                    None => raise!(Exception::Overflow),
                },
                0x23 => self.set(rd(op), self.r(rs(op)).wrapping_sub(self.r(rt(op)))),
                0x24 => self.set(rd(op), self.r(rs(op)) & self.r(rt(op))),
                0x25 => self.set(rd(op), self.r(rs(op)) | self.r(rt(op))),
                0x26 => self.set(rd(op), self.r(rs(op)) ^ self.r(rt(op))),
                0x27 => self.set(rd(op), !(self.r(rs(op)) | self.r(rt(op)))),
                0x2A => self.set(rd(op), ((self.r(rs(op)) as i32) < self.r(rt(op)) as i32) as u32),
                0x2B => self.set(rd(op), (self.r(rs(op)) < self.r(rt(op))) as u32),
                _ => raise!(Exception::Reserved),
            },
            0x01 => {
                // BLTZ, BGEZ, and the linking kinds, which link whether taken or not.
                let v = self.r(rs(op)) as i32;
                let taken = (v < 0) != (op >> 16 & 1 != 0);
                if op >> 17 & 15 == 8 {
                    self.set(31, self.npc);
                }
                self.branch(taken, op, &mut next_delay);
            }
            0x02 => {
                next_delay = true;
                self.npc = self.pc & 0xF000_0000 | (op & 0x3FF_FFFF) << 2;
                self.branch_taken = true;
            }
            0x03 => {
                next_delay = true;
                self.set(31, self.npc);
                self.npc = self.pc & 0xF000_0000 | (op & 0x3FF_FFFF) << 2;
                self.branch_taken = true;
            }
            0x04 => self.branch(self.r(rs(op)) == self.r(rt(op)), op, &mut next_delay),
            0x05 => self.branch(self.r(rs(op)) != self.r(rt(op)), op, &mut next_delay),
            0x06 => self.branch(self.r(rs(op)) as i32 <= 0, op, &mut next_delay),
            0x07 => self.branch(self.r(rs(op)) as i32 > 0, op, &mut next_delay),
            0x08 => match (self.r(rs(op)) as i32).checked_add(simm(op) as i32) {
                Some(v) => self.set(rt(op), v as u32),
                None => raise!(Exception::Overflow),
            },
            0x09 => self.set(rt(op), addr!()),
            0x0A => self.set(rt(op), ((self.r(rs(op)) as i32) < simm(op) as i32) as u32),
            0x0B => self.set(rt(op), (self.r(rs(op)) < simm(op)) as u32),
            0x0C => self.set(rt(op), self.r(rs(op)) & (op & 0xFFFF)),
            0x0D => self.set(rt(op), self.r(rs(op)) | op & 0xFFFF),
            0x0E => self.set(rt(op), self.r(rs(op)) ^ (op & 0xFFFF)),
            0x0F => self.set(rt(op), op << 16),
            0x10 => {
                if self.sr & 0x1000_0002 == 2 {
                    raise!(Exception::CopUnusable, 0);
                }
                match op >> 21 & 31 {
                    0x00 => {
                        let v = self.cop0(rd(op));
                        self.load(rt(op), v);
                    }
                    0x04 => {
                        let v = self.r(rt(op));
                        self.set_cop0(rd(op), v);
                    }
                    0x10 if op & 63 == 0x10 => self.sr = self.sr & !15 | (self.sr >> 2 & 15),
                    _ => {}
                }
            }
            0x12 => {
                if self.sr & 0x4000_0000 == 0 {
                    raise!(Exception::CopUnusable, 2);
                }
                if op & 1 << 25 != 0 {
                    self.wait_gte(bus);
                    let cycles = self.gte.command(op);
                    self.gte_done = bus.now + cycles as u64;
                } else {
                    match op >> 21 & 31 {
                        0x00 => {
                            self.wait_gte(bus);
                            let v = self.gte.read_data(rd(op));
                            self.load(rt(op), v);
                        }
                        0x02 => {
                            self.wait_gte(bus);
                            let v = self.gte.read_control(rd(op));
                            self.load(rt(op), v);
                        }
                        0x04 => {
                            self.wait_gte(bus);
                            self.gte.write_data(rd(op), self.regs[rt(op)]);
                        }
                        0x06 => {
                            self.wait_gte(bus);
                            self.gte.write_control(rd(op), self.regs[rt(op)]);
                        }
                        _ => {}
                    }
                }
            }
            // There's nothing at coprocessors 1 and 3: enabled, their instructions do nothing.
            0x11 | 0x31 | 0x39 if self.sr & 0x2000_0000 == 0 => raise!(Exception::CopUnusable, 1),
            0x13 | 0x33 | 0x3B if self.sr & 0x8000_0000 == 0 => raise!(Exception::CopUnusable, 3),
            0x30 | 0x38 if self.sr & 0x1000_0000 == 0 => raise!(Exception::CopUnusable, 0),
            0x11 | 0x13 | 0x30 | 0x31 | 0x33 | 0x38 | 0x39 | 0x3B => {}
            0x20 => load_checked!(0, |b: &mut Bus, a| b.read8(a) as i8 as u32),
            0x21 => load_checked!(1, |b: &mut Bus, a| b.read16(a) as i16 as u32),
            0x22 | 0x26 => {
                let a = addr!();
                if (a as i32) < 0 && self.sr & 2 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressLoad);
                }
                let w = bus.read32(a & !3);
                let t = rt(op);
                // These merge with a load still on its way to the register.
                let old = if self.load_reg == t as u32 { self.load_val } else { self.r(t) };
                let v = if op >> 26 == 0x22 {
                    let shift = (3 - (a & 3)) * 8;
                    w << shift | old & ((1u64 << shift) - 1) as u32
                } else {
                    let shift = (a & 3) * 8;
                    w >> shift | old & !(u32::MAX >> shift)
                };
                self.load(t, v);
            }
            0x23 => load_checked!(3, |b: &mut Bus, a| if a == 0xFFFE_0130 { u32::MAX } else { b.read32(a) }),
            0x24 => load_checked!(0, |b: &mut Bus, a| b.read8(a) as u32),
            0x25 => load_checked!(1, |b: &mut Bus, a| b.read16(a) as u32),
            0x28 => store_checked!(0, |b: &mut Bus, a, v| b.write8(a, v)),
            0x29 => store_checked!(1, |b: &mut Bus, a, v| b.write16(a, v)),
            0x2A | 0x2E => {
                let a = addr!();
                if (a as i32) < 0 && self.sr & 2 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressStore);
                }
                if self.cache_isolated() {
                    self.isolated_store(a);
                } else {
                    let old = bus.peek32(a & !3);
                    let r = self.r(rt(op));
                    let v = if op >> 26 == 0x2A {
                        let shift = (3 - (a & 3)) * 8;
                        r >> shift | old & !(u32::MAX >> shift)
                    } else {
                        let shift = (a & 3) * 8;
                        r << shift | old & ((1u64 << shift) - 1) as u32
                    };
                    bus.write32(a & !3, v);
                }
            }
            0x2B => store_checked!(3, |b: &mut Bus, a, v| b.write32(a, v)),
            0x32 => {
                if self.sr & 0x4000_0000 == 0 {
                    raise!(Exception::CopUnusable, 2);
                }
                let a = addr!();
                if a & 3 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressLoad);
                }
                self.wait_gte(bus);
                let v = bus.read32(a);
                self.gte.write_data(rt(op), v);
            }
            0x3A => {
                if self.sr & 0x4000_0000 == 0 {
                    raise!(Exception::CopUnusable, 2);
                }
                let a = addr!();
                if a & 3 != 0 {
                    self.bad_vaddr = a;
                    raise!(Exception::AddressStore);
                }
                self.wait_gte(bus);
                let v = self.gte.read_data(rt(op));
                if self.cache_isolated() {
                    self.isolated_store(a);
                } else {
                    bus.write32(a, v);
                }
            }
            _ => raise!(Exception::Reserved),
        }

        self.in_delay = next_delay;
        self.advance_loads();
    }

    #[inline(always)]
    fn advance_loads(&mut self) {
        self.regs[(self.load_reg & 63) as usize] = self.load_val;
        self.load_reg = self.next_load_reg;
        self.load_val = self.next_load_val;
        self.next_load_reg = NONE;
    }

    #[inline(always)]
    fn wait_gte(&mut self, bus: &mut Bus) {
        bus.now = bus.now.max(self.gte_done);
    }

    #[inline(always)]
    fn wait_muldiv(&mut self, bus: &mut Bus) {
        bus.now = bus.now.max(self.muldiv_done);
    }

    /// Stores with the cache isolated go to it: that's how it's flushed.
    fn isolated_store(&mut self, a: u32) {
        self.icache[(a >> 4 & 0xFF) as usize] = 0;
    }

    pub fn flush_icache(&mut self) {
        self.icache = [0; 256];
    }

    pub fn cop0(&self, r: usize) -> u32 {
        match r {
            3 => self.bpc,
            5 => self.bda,
            6 => self.tar,
            7 => self.dcic,
            8 => self.bad_vaddr,
            9 => self.bdam,
            11 => self.bpcm,
            12 => self.sr,
            13 => self.cause,
            14 => self.epc,
            15 => 2,
            _ => 0,
        }
    }

    pub fn set_cop0(&mut self, r: usize, v: u32) {
        match r {
            3 => self.bpc = v,
            5 => self.bda = v,
            7 => self.dcic = v & 0xFF80_F03F,
            9 => self.bdam = v,
            11 => self.bpcm = v,
            12 => self.sr = v & 0xF27F_FF3F,
            13 => self.cause = self.cause & !0x300 | v & 0x300,
            _ => {}
        }
    }
}

fn mult_cycles(a: u32) -> u64 {
    if a < 0x800 {
        6
    } else if a < 0x10_0000 {
        9
    } else {
        13
    }
}

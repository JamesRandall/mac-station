//! The debugger: breakpoints of every sort, stepping, tracing and profiling.
//! None of it changes what the machine does, only when it stops.

use crate::bus::{Bus, BIOS_SIZE, RAM_SIZE};
use crate::console::{Console, Stop};
use crate::cpu::Exception;
use crate::disasm;
use crate::expr::{self, Scope};
use crate::symbols::Symbols;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Execute,
    Read,
    Write,
    Access,
    /// The CPU raises one; `address` is a mask of codes.
    Exception,
    /// The CPU takes an interrupt; `address` is a mask of sources.
    Interrupt,
    /// The BIOS is called: `address` is the table (A0, B0 or C0) and number, as 0xA03F.
    Bios,
}
pub const KINDS: [(&str, Kind); 7] = [
    ("execute", Kind::Execute), ("read", Kind::Read), ("write", Kind::Write), ("access", Kind::Access),
    ("exception", Kind::Exception), ("interrupt", Kind::Interrupt), ("bios", Kind::Bios),
];

#[derive(Clone, Debug)]
pub struct Breakpoint {
    pub id: u32,
    pub kind: Kind,
    pub address: u32,
    pub length: u32,
    /// Only when this is true (if it isn't empty).
    pub condition: String,
    /// Write this to the log, and carry on.
    pub log: String,
    /// Let it pass this many times first.
    pub ignore: u32,
    pub hits: u32,
    pub enabled: bool,
    /// What a write watch's memory last had, to notice DMA changing it.
    copy: Vec<u8>,
}

/// What a step is waiting for.
#[derive(Clone, PartialEq, Debug)]
pub enum Goal {
    Instructions(u64),
    /// An address, with the stack at least this high (so not in a deeper call).
    At { pc: u32, sp: u32 },
    Frame(u64),
    Scanline(u32, u64),
    Interrupt(u64),
    /// Another source line: `over` stays out of calls; `away` is where a call being stepped over returns to.
    Line { file: String, line: u32, over: bool, away: Option<(u32, u32)> },
}

#[derive(Clone, Debug, Default)]
pub struct Reason {
    /// "breakpoint", "step", "exception"…
    pub kind: String,
    pub text: String,
    pub breakpoint: Option<u32>,
}

#[derive(Clone, Copy)]
pub struct Traced {
    pub pc: u32,
    pub op: u32,
    pub at: u64,
    /// The register it wrote and what, or 255.
    pub reg: u8,
    pub value: u32,
}

pub struct LogLine {
    pub number: u64,
    pub at: u64,
    pub text: String,
}

const WORDS: usize = (RAM_SIZE + BIOS_SIZE) / 4;
/// Where a word of RAM or the BIOS is in the per-word tables.
pub fn word_index(a: u32) -> Option<usize> {
    let p = (a & 0x1FFF_FFFF) as usize;
    if p < 0x80_0000 {
        Some((p & (RAM_SIZE - 1)) / 4)
    } else if p & !(BIOS_SIZE - 1) == 0x1FC0_0000 {
        Some((RAM_SIZE + (p & (BIOS_SIZE - 1))) / 4)
    } else {
        None
    }
}
pub fn word_address(i: usize) -> u32 {
    let b = i as u32 * 4;
    if i * 4 < RAM_SIZE { 0x8000_0000 + b } else { 0xBFC0_0000 + b - RAM_SIZE as u32 }
}

pub struct Debugger {
    pub breakpoints: Vec<Breakpoint>,
    next_id: u32,
    /// Words with an execution breakpoint.
    marked: Vec<u64>,
    any_execute: bool,
    any_watch: bool,
    any_event: bool,
    pub goal: Option<Goal>,
    pub reason: Option<Reason>,
    /// Don't stop at the instruction execution's resuming from (the time it was at).
    pub pass: u64,
    pub trace_on: bool,
    pub trace: VecDeque<Traced>,
    pub trace_size: usize,
    /// Cycles spent on, and times through, each word.
    pub profile_on: bool,
    pub cycles: Vec<u64>,
    pub counts: Vec<u32>,
    pub log: VecDeque<LogLine>,
    pub log_total: u64,
}

impl Default for Debugger {
    fn default() -> Self {
        Debugger {
            breakpoints: vec![], next_id: 1, marked: vec![0; WORDS / 64 + 1], any_execute: false, any_watch: false,
            any_event: false, goal: None, reason: None, pass: u64::MAX, trace_on: false, trace: VecDeque::new(),
            trace_size: 1 << 16, profile_on: false, cycles: vec![], counts: vec![], log: VecDeque::new(), log_total: 0,
        }
    }
}

/// Registers, symbols and memory, for expressions.
pub struct View<'a> {
    pub c: &'a Console,
    pub symbols: &'a Symbols,
}
impl Scope for View<'_> {
    fn name(&self, n: &str) -> Option<i64> {
        register(self.c, n).or_else(|| self.symbols.address(n)).map(i64::from)
    }
    fn read(&self, a: u32, bytes: u32) -> u32 {
        (0..bytes).fold(0, |v, i| v | (self.c.bus.peek8(a.wrapping_add(i)) as u32) << (8 * i))
    }
}

/// A register's value by any of its names.
pub fn register(c: &Console, n: &str) -> Option<u32> {
    let l = n.to_lowercase();
    if let Some(i) = disasm::REGS.iter().position(|r| *r == l) {
        return Some(c.cpu.visible_reg(i));
    }
    if let Some(i) = disasm::COP0.iter().position(|r| *r == l) {
        return Some(c.cpu.cop0(i));
    }
    if let Some(i) = disasm::GTE_DATA.iter().position(|r| *r == l) {
        return Some(c.cpu.gte.read_data(i));
    }
    if let Some(i) = disasm::GTE_CONTROL.iter().position(|r| *r == l) {
        return Some(c.cpu.gte.read_control(i));
    }
    Some(match l.as_str() {
        "pc" => c.cpu.pc,
        "npc" => c.cpu.npc,
        "hi" => c.cpu.hi,
        "lo" => c.cpu.lo,
        "s8" => c.cpu.visible_reg(30),
        "frame" => c.bus.gpu.frame_number as u32,
        "scanline" => c.bus.gpu.line,
        "cycles" => c.bus.now as u32,
        _ => return None,
    })
}

pub fn set_register(c: &mut Console, n: &str, v: u32) -> bool {
    let l = n.to_lowercase();
    let l = if l == "s8" { "fp" } else { &l };
    if let Some(i) = disasm::REGS.iter().position(|r| *r == l) {
        c.cpu.settle();
        if i > 0 {
            c.cpu.regs[i] = v;
        }
    } else if let Some(i) = disasm::COP0.iter().position(|r| *r == l) {
        c.cpu.set_cop0(i, v);
    } else if let Some(i) = disasm::GTE_DATA.iter().position(|r| *r == l) {
        c.cpu.gte.write_data(i, v);
    } else if let Some(i) = disasm::GTE_CONTROL.iter().position(|r| *r == l) {
        c.cpu.gte.write_control(i, v);
    } else {
        match l {
            "pc" => c.cpu.jump(v & !3),
            "hi" => c.cpu.hi = v,
            "lo" => c.cpu.lo = v,
            _ => return false,
        }
    }
    true
}

pub struct CallFrame {
    pub pc: u32,
    /// Where the function begins, as near as can be told.
    pub function: u32,
    pub sp: u32,
    /// Where it returns to.
    pub ra: u32,
}

/// Works out who called whom, from the way compilers' functions begin: they take their stack and put RA in it.
pub fn call_stack(c: &Console, symbols: &Symbols) -> Vec<CallFrame> {
    let mut out = Vec::new();
    let (mut pc, mut sp, mut ra) = (c.cpu.pc, c.cpu.visible_reg(29), c.cpu.visible_reg(31));
    for depth in 0..64 {
        if pc & 3 != 0 || !Bus::is_memory(pc) {
            break;
        }
        let known = symbols.at(pc).filter(|(s, _)| s.size > 0).map(|(_, off)| pc - off);
        let mut start = pc;
        for i in 1..2048u32 {
            let a = pc.wrapping_sub(i * 4);
            if known.is_some_and(|k| a < k) || !Bus::is_memory(a) {
                break;
            }
            let op = c.bus.peek32(a);
            // The function before returned here.
            if known.is_none() && a.wrapping_add(8) <= pc && op == 0x03E0_0008 {
                break;
            }
            start = a;
            if op >> 16 == 0x27BD && op & 0x8000 != 0 {
                break;
            }
        }
        let (mut size, mut saved) = (0, None);
        for a in (start..pc).step_by(4) {
            let op = c.bus.peek32(a);
            if op >> 16 == 0x27BD {
                size += -(op as i16 as i32);
            } else if op >> 16 == 0xAFBF {
                saved = Some((op as i16 as i32, size));
            }
        }
        size = size.max(0);
        let ret = match saved {
            Some((off, _)) => c.bus.peek32(sp.wrapping_add(off as u32)),
            None if depth == 0 => ra,
            None => 0,
        };
        out.push(CallFrame { pc, function: known.unwrap_or(start), sp, ra: ret });
        if ret < 8 || ret & 3 != 0 || !Bus::is_memory(ret) || !disasm::is_call(c.bus.peek32(ret - 8)) {
            break;
        }
        sp = sp.wrapping_add(size as u32);
        pc = ret - 8;
        ra = 0;
    }
    out
}

impl Debugger {
    pub fn add(&mut self, kind: Kind, address: u32, length: u32) -> &mut Breakpoint {
        let id = self.next_id;
        self.next_id += 1;
        self.breakpoints.push(Breakpoint {
            id, kind, address, length: length.max(1), condition: String::new(), log: String::new(), ignore: 0, hits: 0,
            enabled: true, copy: vec![],
        });
        self.breakpoints.last_mut().unwrap()
    }

    /// Call after changing the breakpoints.
    pub fn refresh(&mut self, bus: &Bus) {
        self.marked.fill(0);
        (self.any_execute, self.any_watch, self.any_event) = (false, false, false);
        for b in &mut self.breakpoints {
            b.copy.clear();
            if !b.enabled {
                continue;
            }
            match b.kind {
                Kind::Execute => {
                    self.any_execute = true;
                    for a in (0..b.length).step_by(4) {
                        if let Some(i) = word_index(b.address.wrapping_add(a)) {
                            self.marked[i / 64] |= 1 << (i % 64);
                        }
                    }
                }
                Kind::Read | Kind::Write | Kind::Access => {
                    self.any_watch = true;
                    if b.kind != Kind::Read && b.length <= 4096 {
                        b.copy = (0..b.length).map(|i| bus.peek8(b.address.wrapping_add(i))).collect();
                    }
                }
                _ => self.any_event = true,
            }
        }
    }

    pub fn active(&self) -> bool {
        self.any_execute || self.any_watch || self.any_event || self.goal.is_some() || self.trace_on || self.profile_on
    }

    pub fn set_profile(&mut self, on: bool) {
        self.profile_on = on;
        if on && self.cycles.is_empty() {
            self.clear_profile();
        }
    }
    pub fn clear_profile(&mut self) {
        self.cycles = vec![0; WORDS];
        self.counts = vec![0; WORDS];
    }

    pub fn write_log(&mut self, at: u64, text: String) {
        self.log_total += 1;
        self.log.push_back(LogLine { number: self.log_total, at, text });
        if self.log.len() > 10_000 {
            self.log.pop_front();
        }
    }

    /// `Console::run`, watching.
    pub fn run(&mut self, c: &mut Console, target: u64, frame: bool, symbols: &Symbols) -> Stop {
        self.reason = None;
        while c.bus.now < target {
            if c.bus.now >= c.bus.next_event || c.bus.gpu.frame_ready {
                c.catch_up();
                if self.any_watch {
                    if let Some(r) = self.changed_by_device(c, symbols) {
                        self.reason = Some(r);
                        return Stop::Debugger;
                    }
                }
                if c.bus.gpu.frame_ready {
                    c.bus.gpu.frame_ready = false;
                    if let Some(Goal::Frame(n)) = self.goal {
                        if c.bus.gpu.frame_number >= n {
                            return self.reached("a frame");
                        }
                    }
                    if frame {
                        return Stop::Frame;
                    }
                }
                if let Some(Goal::Scanline(line, after)) = self.goal {
                    if c.bus.now > after && c.bus.gpu.line == line {
                        return self.reached("a scanline");
                    }
                }
            }
            while c.bus.now < c.bus.next_event && c.bus.now < target {
                if c.bus.now != self.pass {
                    if let Some(r) = self.before(c, symbols) {
                        self.reason = Some(r);
                        self.goal = None;
                        return Stop::Debugger;
                    }
                }
                if c.cpu.pc & 0xFF0F == 0 {
                    let pc = c.cpu.pc;
                    c.hook();
                    if c.cpu.pc != pc {
                        continue; // Starting a program: look where that is.
                    }
                }
                if self.step(c, symbols) {
                    self.goal = None;
                    return Stop::Debugger;
                }
            }
        }
        Stop::Done
    }

    fn reached(&mut self, what: &str) -> Stop {
        self.goal = None;
        self.reason = Some(Reason { kind: "step".into(), text: format!("Stepped to {what}."), breakpoint: None });
        Stop::Debugger
    }

    /// One instruction, recorded. True if something in it should stop the machine.
    fn step(&mut self, c: &mut Console, symbols: &Symbols) -> bool {
        let (pc, at) = (c.cpu.pc, c.bus.now);
        let (exceptions, interrupts) = (c.cpu.exceptions, c.cpu.interrupts);
        let pending = c.bus.irq.stat & c.bus.irq.mask;
        let op = c.bus.peek32(pc);
        c.cpu.step(&mut c.bus);
        let ran = c.cpu.interrupts == interrupts;
        if self.profile_on && ran {
            if let Some(i) = word_index(pc) {
                self.cycles[i] += c.bus.now - at;
                self.counts[i] = self.counts[i].saturating_add(1);
            }
        }
        if self.trace_on && ran {
            let reg = written(op);
            let value = if reg == 255 { 0 } else { c.cpu.visible_reg(reg as usize) };
            if self.trace.len() >= self.trace_size {
                self.trace.pop_front();
            }
            self.trace.push_back(Traced { pc, op, at, reg, value });
        }
        if self.any_event {
            let hit = if c.cpu.exceptions != exceptions {
                Some((Kind::Exception, c.cpu.last_exception, format!("{} at 0x{pc:08X}", capital(Exception::name(c.cpu.last_exception)))))
            } else if !ran {
                Some((Kind::Interrupt, pending.trailing_zeros(), format!("Interrupt: {}", IRQS[pending.trailing_zeros().min(10) as usize])))
            } else {
                None
            };
            if let Some((kind, bit, text)) = hit {
                for i in 0..self.breakpoints.len() {
                    let b = &self.breakpoints[i];
                    if b.enabled && b.kind == kind && b.address >> bit.min(31) & 1 != 0 {
                        if let Some(r) = self.hit(i, c, symbols, &text) {
                            self.reason = Some(r);
                            return true;
                        }
                    }
                }
            }
        }
        match &mut self.goal {
            Some(Goal::Instructions(n)) => {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    self.reason = Some(Reason { kind: "step".into(), text: "Stepped.".into(), breakpoint: None });
                    return true;
                }
            }
            Some(Goal::Interrupt(n)) if c.cpu.interrupts > *n => {
                let which = IRQS[pending.trailing_zeros().min(10) as usize];
                self.reason = Some(Reason { kind: "step".into(), text: format!("Interrupt: {which}"), breakpoint: None });
                return true;
            }
            Some(Goal::Line { over: true, away: away @ None, .. }) if ran && disasm::is_call(op) => {
                *away = Some((pc.wrapping_add(8), c.cpu.regs[29]));
            }
            _ => {}
        }
        false
    }

    /// Whether to stop before the instruction at PC.
    #[inline(always)]
    fn before(&mut self, c: &mut Console, symbols: &Symbols) -> Option<Reason> {
        let pc = c.cpu.pc;
        match &mut self.goal {
            Some(Goal::At { pc: to, sp }) if pc == *to && c.cpu.regs[29] >= *sp => {
                return Some(Reason { kind: "step".into(), text: "Stepped.".into(), breakpoint: None });
            }
            Some(Goal::Line { file, line, away, .. }) => {
                if away.is_some_and(|(to, sp)| pc == to && c.cpu.regs[29] >= sp) {
                    *away = None;
                }
                // (Not in a delay slot: the branch belongs to the line before.)
                if away.is_none() && !c.cpu.in_delay && symbols.line(pc).is_some_and(|(f, l)| l != *line || f != file) {
                    return Some(Reason { kind: "step".into(), text: "Stepped.".into(), breakpoint: None });
                }
            }
            _ => {}
        }
        if self.any_execute {
            if let Some(i) = word_index(pc) {
                if self.marked[i / 64] >> (i % 64) & 1 != 0 {
                    for n in 0..self.breakpoints.len() {
                        let b = &self.breakpoints[n];
                        let off = (pc & 0x1FFF_FFFF).wrapping_sub(b.address & 0x1FFF_FFFF);
                        if b.enabled && b.kind == Kind::Execute && off < b.length.max(4) {
                            let at = symbols.describe(pc).unwrap_or(format!("0x{pc:08X}"));
                            if let Some(r) = self.hit(n, c, symbols, &format!("Reached {at}")) {
                                return Some(r);
                            }
                        }
                    }
                }
            }
        }
        if self.any_event && pc & 0x1FFF_FF0F == 0 && matches!(pc & 0xF0, 0xA0 | 0xB0 | 0xC0) {
            let call = (pc & 0xF0) << 8 | c.cpu.visible_reg(9) & 0xFF;
            for n in 0..self.breakpoints.len() {
                let b = &self.breakpoints[n];
                if b.enabled && b.kind == Kind::Bios && (b.address == call || b.address == 0) {
                    if let Some(r) = self.hit(n, c, symbols, &format!("BIOS call {}", bios_call(call))) {
                        return Some(r);
                    }
                }
            }
        }
        if self.any_watch {
            if let Some((a, size, write)) = disasm::access(c.bus.peek32(pc), &c.cpu.regs) {
                if !(write && c.cpu.cache_isolated()) {
                    return self.watch(c, symbols, a, size, write);
                }
            }
        }
        None
    }

    #[inline(never)]
    fn watch(&mut self, c: &mut Console, symbols: &Symbols, a: u32, size: u32, write: bool) -> Option<Reason> {
        let p = a & 0x1FFF_FFFF;
        for n in 0..self.breakpoints.len() {
            let b = &self.breakpoints[n];
            let from = b.address & 0x1FFF_FFFF;
            let right = match b.kind {
                Kind::Access => true,
                Kind::Read => !write,
                Kind::Write => write,
                _ => false,
            };
            if !b.enabled || !right || p >= from.saturating_add(b.length) || p + size <= from {
                continue;
            }
            let mask = if size == 4 { u32::MAX } else { (1 << (size * 8)) - 1 };
            let was = View { c, symbols }.read(a, size);
            let digits = size as usize * 2;
            let place = symbols.describe(a).unwrap_or(format!("0x{a:08X}"));
            let text = if write {
                let v = c.cpu.regs[disasm::rt(c.bus.peek32(c.cpu.pc))] & mask;
                format!("About to write 0x{v:0digits$X} to {place} (it’s 0x{was:0digits$X})")
            } else {
                format!("About to read {place} (it’s 0x{was:0digits$X})")
            };
            let r = self.hit(n, c, symbols, &text);
            // The write's coming: when it does, it isn't news.
            if write && !self.breakpoints[n].copy.is_empty() {
                let v = c.cpu.regs[disasm::rt(c.bus.peek32(c.cpu.pc))];
                let b = &mut self.breakpoints[n];
                for i in 0..size {
                    if let Some(x) = b.copy.get_mut((p + i).wrapping_sub(from) as usize) {
                        *x = (v >> (8 * i)) as u8;
                    }
                }
            }
            if r.is_some() {
                return r;
            }
        }
        None
    }

    /// A write watch whose memory changed without the CPU writing it.
    fn changed_by_device(&mut self, c: &mut Console, symbols: &Symbols) -> Option<Reason> {
        for n in 0..self.breakpoints.len() {
            let b = &mut self.breakpoints[n];
            let Some(at) = (0..b.copy.len()).find(|&i| c.bus.peek8(b.address.wrapping_add(i as u32)) != b.copy[i]) else { continue };
            for i in 0..b.copy.len() {
                b.copy[i] = c.bus.peek8(b.address.wrapping_add(i as u32));
            }
            // (An unaligned store can only be seen here too.)
            let a = b.address.wrapping_add(at as u32);
            let place = symbols.describe(a).unwrap_or(format!("0x{a:08X}"));
            let text = format!("{place} changed, by DMA, to 0x{:02X}", c.bus.peek8(a));
            if let Some(r) = self.hit(n, c, symbols, &text) {
                return Some(r);
            }
        }
        None
    }

    /// A breakpoint's been met: whether it stops.
    fn hit(&mut self, n: usize, c: &Console, symbols: &Symbols, text: &str) -> Option<Reason> {
        let view = View { c, symbols };
        let b = &mut self.breakpoints[n];
        if !b.condition.is_empty() {
            match expr::eval(&b.condition, &view) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) => {
                    let text = format!("{text}, but its condition doesn’t work: {e}");
                    return Some(Reason { kind: "breakpoint".into(), text, breakpoint: Some(b.id) });
                }
            }
        }
        b.hits += 1;
        if b.hits <= b.ignore {
            return None;
        }
        if !b.log.is_empty() {
            let line = expr::format(&b.log, &view);
            self.write_log(c.bus.now, line);
            return None;
        }
        Some(Reason { kind: "breakpoint".into(), text: text.into(), breakpoint: Some(b.id) })
    }

    /// Whether a plain breakpoint would stop here: for running backwards, so nothing's counted or logged.
    pub fn would_stop(&self, c: &Console, symbols: &Symbols) -> Option<(u32, String)> {
        let pc = c.cpu.pc;
        let view = View { c, symbols };
        let ok = |b: &Breakpoint| b.enabled && b.log.is_empty() && (b.condition.is_empty() || expr::eval(&b.condition, &view).is_ok_and(|v| v != 0));
        if self.any_execute {
            let i = word_index(pc)?;
            if self.marked[i / 64] >> (i % 64) & 1 != 0 {
                let here = |b: &&Breakpoint| b.kind == Kind::Execute && (pc & 0x1FFF_FFFF).wrapping_sub(b.address & 0x1FFF_FFFF) < b.length.max(4);
                if let Some(b) = self.breakpoints.iter().filter(here).find(|b| ok(b)) {
                    return Some((b.id, format!("Went back to {}", symbols.describe(pc).unwrap_or(format!("0x{pc:08X}")))));
                }
            }
        }
        if self.any_watch {
            let (a, size, write) = disasm::access(c.bus.peek32(pc), &c.cpu.regs)?;
            let p = a & 0x1FFF_FFFF;
            for b in &self.breakpoints {
                let from = b.address & 0x1FFF_FFFF;
                let right = b.kind == Kind::Access || b.kind == Kind::Read && !write || b.kind == Kind::Write && write;
                if right && p < from.saturating_add(b.length) && p + size > from && !(write && c.cpu.cache_isolated()) && ok(b) {
                    let what = if write { "write to" } else { "read of" };
                    return Some((b.id, format!("Went back to the {what} {}", symbols.describe(a).unwrap_or(format!("0x{a:08X}")))));
                }
            }
        }
        None
    }
}

pub const IRQS: [&str; 11] = ["VBlank", "GPU", "CD-ROM", "DMA", "Timer 0", "Timer 1", "Timer 2", "Controller", "Serial", "SPU", "Lightpen"];

pub fn bios_call(call: u32) -> String {
    let (t, n) = ((call >> 8) as u8, call as u8);
    let table = (b'A' + (t >> 4) - 10) as char;
    match crate::bios_calls::CALLS.iter().find(|c| (c.0, c.1) == (t, n)) {
        Some(c) => format!("{table}({n:02X}h) {}", c.2),
        None => format!("{table}({n:02X}h)"),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// The register an instruction writes, or 255.
fn written(op: u32) -> u8 {
    let r = match op >> 26 {
        0 => match op & 63 {
            8 | 12 | 13 | 17 | 19 | 24..=27 => 0,
            _ => disasm::rd(op),
        },
        1 if disasm::is_call(op) => 31,
        3 => 31,
        8..=15 | 0x20..=0x26 => disasm::rt(op),
        0x10 | 0x12 if op >> 23 & 7 == 0 && op >> 25 & 1 == 0 => disasm::rt(op),
        _ => 0,
    };
    if r == 0 { 255 } else { r as u8 }
}

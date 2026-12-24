//! A console with its debugger, its last minute, and its symbols: what an
//! app, an agent or the command line drives. Anything that isn't needed
//! every frame is a named command, in and out as JSON.

use crate::bus::{Bus, CPU_HZ};
use crate::console::{Console, Stop};
use crate::debug::{self, Breakpoint, Debugger, Goal, Kind, Reason, View, KINDS};
use crate::disc::{Disc, Entry};
use crate::rewind::{Input, Rewinder};
use crate::sio::{Card, BUTTONS, CARD_SIZE};
use crate::symbols::Symbols;
use crate::{asm, disasm, expr, inspect};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

struct Kept {
    state: Vec<u8>,
    disc: Option<Arc<Disc>>,
    at: u64,
}

pub struct Session {
    pub console: Console,
    pub debug: Debugger,
    pub rewind: Rewinder,
    pub symbols: Symbols,
    snapshots: BTreeMap<String, Kept>,
}

type Answer = Result<Value, String>;

impl Session {
    pub fn new(bios: &[u8]) -> Result<Session, String> {
        Ok(Session {
            console: Console::new(bios)?, debug: Debugger::default(), rewind: Rewinder::default(), symbols: Symbols::default(),
            snapshots: BTreeMap::new(),
        })
    }

    /// Runs for up to so many cycles, or until a frame ends or the debugger stops it.
    pub fn run(&mut self, cycles: u64) -> Stop {
        let c = &mut self.console;
        self.rewind.truncate(c.bus.now);
        self.rewind.capture_if_due(c);
        let target = c.bus.now + cycles;
        let stop = if self.debug.active() {
            let stop = self.debug.run(c, target, true, &self.symbols);
            if stop == Stop::Debugger {
                // Going on from here doesn't stop here again.
                self.debug.pass = c.bus.now;
            }
            stop
        } else {
            c.run(target, true)
        };
        self.console.catch_up();
        stop
    }

    pub fn input(&mut self, port: usize, kind: u8, buttons: u16, sticks: [u8; 4]) {
        if port < 2 {
            self.rewind.input(&mut self.console, Input { at: 0, port, kind: kind.min(2), buttons, sticks });
        }
    }

    /// Something from outside changed the machine: the past before it still leads up to it, but doesn't lead past it.
    fn changed(&mut self) {
        self.rewind.truncate(self.console.bus.now);
        self.rewind.capture(&mut self.console);
        self.debug.refresh(&self.console.bus);
    }
    /// It's a different machine now: there's no past.
    fn restarted(&mut self) {
        self.rewind.reset();
        self.debug.goal = None;
        self.debug.pass = u64::MAX;
        self.debug.trace.clear();
        self.debug.refresh(&self.console.bus);
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        self.console.load_state(data)?;
        self.restarted();
        Ok(())
    }

    pub fn insert_card(&mut self, slot: usize, data: Vec<u8>) -> bool {
        if slot > 1 || !matches!(data.len(), 0 | CARD_SIZE) {
            return false;
        }
        self.console.bus.sio.cards[slot].insert(data);
        self.changed();
        true
    }

    pub fn peek(&self, a: u32, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate() {
            *b = self.console.bus.peek8(a.wrapping_add(i as u32));
        }
    }

    // MARK: Going back

    /// Steps back one instruction.
    fn back(&mut self) -> bool {
        let now = self.console.bus.now;
        let Some(from) = self.rewind.before(now) else { return false };
        let mut last = None;
        self.rewind.replay(&mut self.console, from, |c| {
            let there = c.bus.now >= now;
            if !there {
                last = Some(c.bus.now);
            }
            there
        });
        match last {
            Some(at) => self.go_to(at),
            None => self.go_to(now) && false,
        }
    }

    fn go_to(&mut self, at: u64) -> bool {
        let ok = self.rewind.go_to(&mut self.console, at);
        if ok {
            self.console.bus.gpu.compose();
            self.debug.pass = self.console.bus.now;
            self.debug.goal = None;
            self.debug.refresh(&self.console.bus);
        }
        ok
    }

    /// Runs backwards to the last time a breakpoint would have stopped it.
    fn reverse_continue(&mut self) -> Option<Reason> {
        let now = self.console.bus.now;
        let mut end = now;
        while let Some(from) = self.rewind.before(end) {
            let mut found = None;
            let (debug, symbols) = (&self.debug, &self.symbols);
            self.rewind.replay(&mut self.console, from, |c| {
                if c.bus.now >= end {
                    return true;
                }
                if let Some(hit) = debug.would_stop(c, symbols) {
                    found = Some((c.bus.now, hit));
                }
                false
            });
            if let Some((at, (id, text))) = found {
                self.go_to(at);
                return Some(Reason { kind: "breakpoint".into(), text, breakpoint: Some(id) });
            }
            end = self.rewind.snapshots[from].at;
        }
        self.go_to(now);
        None
    }

    // MARK: Commands

    pub fn command(&mut self, name: &str, a: &Value) -> Answer {
        let c = &mut self.console;
        match name {
            "status" => Ok(self.status()),
            "registers" => Ok(inspect::registers(c)),
            "gte" => Ok(inspect::gte(c)),
            "hardware" => Ok(inspect::hardware(c)),
            "set_register" => {
                let v = self.number(a, "value")?;
                let n = text(a, "name")?;
                if !debug::set_register(&mut self.console, n, v) {
                    return Err(format!("There's no register called “{n}”."));
                }
                self.changed();
                Ok(json!({"name": n, "value": v}))
            }
            "peek" => {
                let at = self.number(a, "address")?;
                let n = (self.number_or(a, "length", 256)? as usize).min(1 << 20);
                let mut b = vec![0; n];
                self.peek(at, &mut b);
                Ok(json!({"address": at, "hex": hex(&b)}))
            }
            "poke" => {
                let at = self.number(a, "address")?;
                let b = self.bytes(a)?;
                if !self.write(at, &b) {
                    return Err("There’s no memory there that can be changed.".into());
                }
                Ok(json!({"address": at, "written": b.len()}))
            }
            "search" => self.search(a),
            "disassemble" => self.disassemble(a),
            "assemble" => {
                let at = self.number(a, "address")?;
                let view = View { c: &self.console, symbols: &self.symbols };
                let (lines, labels) = asm::assemble(text(a, "source")?, at, &view)?;
                let out: Vec<Value> = lines.iter().map(|l| json!({"address": l.address, "hex": hex(&l.bytes), "source": l.source})).collect();
                let write = flag(a, "write");
                if write {
                    for l in &lines {
                        if !l.bytes.is_empty() && !Bus::is_memory(l.address) {
                            return Err(format!("There’s no memory at 0x{:08X}.", l.address));
                        }
                    }
                    for l in &lines {
                        for (i, b) in l.bytes.iter().enumerate() {
                            self.console.bus.poke8(l.address.wrapping_add(i as u32), *b);
                        }
                    }
                    self.console.cpu.flush_icache();
                    self.changed();
                }
                let bytes: usize = lines.iter().map(|l| l.bytes.len()).sum();
                Ok(json!({"lines": out, "labels": labels, "bytes": bytes, "written": write}))
            }
            "evaluate" => {
                let v = expr::eval(text(a, "expression")?, &View { c, symbols: &self.symbols })? as u32;
                Ok(json!({"value": v, "signed": v as i32, "symbol": self.symbols.describe(v)}))
            }
            "call_stack" => {
                let frames = debug::call_stack(c, &self.symbols);
                Ok(frames.iter().map(|f| {
                    let l = self.symbols.line(f.pc);
                    json!({
                        "pc": f.pc, "function": f.function, "sp": f.sp, "returns": f.ra, "name": self.symbols.describe(f.pc),
                        "file": l.map(|l| l.0), "line": l.map(|l| l.1),
                    })
                }).collect())
            }
            "breakpoints" => Ok(self.debug.breakpoints.iter().map(|b| self.describe(b)).collect()),
            "add_breakpoint" => self.add_breakpoint(a),
            "update_breakpoint" => {
                let id = a["id"].as_u64().ok_or("Which one? It needs an “id”.")? as u32;
                self.check(a)?;
                let b = self.debug.breakpoints.iter_mut().find(|b| b.id == id).ok_or(format!("There’s no breakpoint {id}."))?;
                set(b, a);
                self.debug.refresh(&self.console.bus);
                let b = self.debug.breakpoints.iter().find(|b| b.id == id).unwrap();
                Ok(self.describe(b))
            }
            "delete_breakpoint" => {
                let before = self.debug.breakpoints.len();
                match a["id"].as_u64() {
                    Some(id) => self.debug.breakpoints.retain(|b| b.id != id as u32),
                    None if flag(a, "all") => self.debug.breakpoints.clear(),
                    None => return Err("Which one? It needs an “id”, or “all”.".into()),
                }
                self.debug.refresh(&self.console.bus);
                Ok(json!({"deleted": before - self.debug.breakpoints.len()}))
            }
            "step" => self.step(a),
            "cancel_step" => {
                self.debug.goal = None;
                Ok(Value::Null)
            }
            "stop_reason" => Ok(self.debug.reason.as_ref().map_or(Value::Null, |r| reason(r))),
            "back" => {
                let n = self.number_or(a, "count", 1)?.clamp(1, 1000);
                let mut done = 0;
                while done < n && self.back() {
                    done += 1;
                }
                if done == 0 {
                    return Err("There’s nothing further back.".into());
                }
                Ok(self.place())
            }
            "reverse_continue" => match self.reverse_continue() {
                Some(r) => {
                    let mut p = self.place();
                    p["reason"] = reason(&r);
                    Ok(p)
                }
                None => Err("None of the breakpoints was met in the time there is to go back over.".into()),
            },
            "rewind" => {
                let s = a["seconds"].as_f64().unwrap_or(1.0).max(0.0);
                let at = c.bus.now.saturating_sub((s * CPU_HZ as f64) as u64);
                let at = at.max(self.rewind.oldest().ok_or("There’s nothing to go back to.")?);
                self.go_to(at);
                Ok(self.place())
            }
            "go_to" => {
                let at = a["at"].as_u64().ok_or("It needs a time, “at”.")?;
                if !self.go_to(at) {
                    return Err("That’s too long ago.".into());
                }
                Ok(self.place())
            }
            "timeline" => {
                let s: Vec<u64> = self.rewind.snapshots.iter().map(|s| s.at).collect();
                Ok(json!({"now": c.bus.now, "snapshots": s, "bytes": self.rewind.bytes(), "hz": CPU_HZ}))
            }
            "trace" => self.trace(a),
            "profile" => self.profile(a),
            "log" => {
                let since = a["since"].as_u64().unwrap_or(0);
                let lines: Vec<Value> = self.debug.log.iter().filter(|l| l.number > since).map(|l| json!({"number": l.number, "seconds": l.at as f64 / CPU_HZ as f64, "text": l.text})).collect();
                Ok(json!({"lines": lines, "last": self.debug.log_total}))
            }
            "clear_log" => {
                self.debug.log.clear();
                Ok(Value::Null)
            }
            "tty" => {
                let from = a["since"].as_u64().unwrap_or(0);
                let kept = c.tty_total - c.tty.len() as u64;
                let b = &c.tty[(from.clamp(kept, c.tty_total) - kept) as usize..];
                Ok(json!({"text": String::from_utf8_lossy(b), "total": c.tty_total}))
            }
            "load_symbols" => {
                let p = Path::new(text(a, "path")?);
                if flag(a, "replace") {
                    self.symbols.clear();
                }
                let (symbols, lines) = self.symbols.load(p)?;
                Ok(json!({"symbols": symbols, "lines": lines, "total": self.symbols.len(), "files": self.symbols.files.len()}))
            }
            "clear_symbols" => {
                self.symbols.clear();
                Ok(Value::Null)
            }
            "add_symbol" => {
                let at = self.number(a, "address")?;
                self.symbols.add(text(a, "name")?, at, 0);
                Ok(json!({"address": at}))
            }
            "find_symbols" => {
                let max = self.number_or(a, "max", 100)? as usize;
                let found = self.symbols.search(a["text"].as_str().unwrap_or(""), max);
                Ok(found.iter().map(|s| json!({"name": s.name, "address": s.address, "size": s.size})).collect())
            }
            "source_line" => {
                let at = self.number(a, "address")?;
                Ok(self.symbols.line(at).map_or(Value::Null, |(f, l)| json!({"file": f, "line": l})))
            }
            "line_address" => {
                let l = self.symbols.line_address(text(a, "file")?, self.number(a, "line")?);
                Ok(l.map_or(Value::Null, |(at, line)| json!({"address": at, "line": line})))
            }
            "source_files" => Ok(json!(self.symbols.files)),
            "power_cycle" => {
                self.console.power_cycle();
                self.restarted();
                Ok(self.place())
            }
            "reset" => {
                self.console.reset();
                self.restarted();
                Ok(self.place())
            }
            "insert_disc" => {
                let d = Disc::open(Path::new(text(a, "path")?))?;
                let info = inspect::disc(&d);
                let d = Some(Arc::new(d));
                if flag(a, "restart") {
                    c.bus.cdrom.disc = d;
                    c.power_cycle();
                    self.restarted();
                } else {
                    c.insert_disc(d);
                    self.changed();
                }
                Ok(info)
            }
            "eject_disc" => {
                if flag(a, "restart") {
                    c.bus.cdrom.disc = None;
                    c.power_cycle();
                    self.restarted();
                } else {
                    c.insert_disc(None);
                    self.changed();
                }
                Ok(Value::Null)
            }
            "load_program" => {
                let p = Path::new(text(a, "path")?);
                let b = std::fs::read(p).map_err(|e| e.to_string())?;
                c.load_program(&b)?;
                self.restarted();
                let mut names = (0, 0);
                if b.starts_with(b"\x7FELF") {
                    self.symbols.clear();
                    names = self.symbols.load(p).unwrap_or((0, 0));
                }
                Ok(json!({"symbols": names.0, "lines": names.1, "entry": self.console.program.as_ref().map(|p| p.pc)}))
            }
            "disc" => Ok(c.disc().map_or(Value::Null, |d| inspect::disc(d))),
            "disc_files" => {
                let d = c.disc().ok_or("There’s no disc in the drive.")?;
                files(d, a["path"].as_str().unwrap_or(""))
            }
            "options" => {
                if let Some(v) = a["fastBoot"].as_bool() {
                    c.fast_boot = v;
                }
                if let Some(v) = a["discSpeed"].as_u64() {
                    c.bus.cdrom.speed = v.clamp(1, 32) as u32;
                }
                if let Some(v) = a["rewind"].as_bool() {
                    self.rewind.enabled = v;
                    if !v {
                        self.rewind.reset();
                    }
                }
                if let Some(v) = a["mutedVoices"].as_u64() {
                    c.bus.spu.muted = v as u32;
                }
                Ok(json!({"fastBoot": c.fast_boot, "discSpeed": c.bus.cdrom.speed, "rewind": self.rewind.enabled, "mutedVoices": c.bus.spu.muted}))
            }
            "keep" => {
                let n = a["name"].as_str().unwrap_or("snapshot").to_string();
                let k = Kept { state: c.save_state(), disc: c.disc().cloned(), at: c.bus.now };
                self.snapshots.insert(n.clone(), k);
                Ok(json!({"name": n, "seconds": self.console.seconds()}))
            }
            "restore" => {
                let n = a["name"].as_str().unwrap_or("snapshot");
                let k = self.snapshots.get(n).ok_or(format!("There’s no snapshot called “{n}”."))?;
                let (state, disc) = (k.state.clone(), k.disc.clone());
                self.console.bus.cdrom.disc = disc;
                self.load_state(&state)?;
                Ok(self.place())
            }
            "snapshots" => Ok(self.snapshots.iter().map(|(n, k)| json!({"name": n, "seconds": k.at as f64 / CPU_HZ as f64})).collect()),
            "input" => {
                let port = a["port"].as_u64().unwrap_or(1).clamp(1, 2) as usize - 1;
                let p = &c.bus.sio.pads[port];
                let (mut kind, mut buttons, mut sticks) = (p.kind, p.buttons, p.sticks);
                if let Some(k) = a["kind"].as_str() {
                    kind = ["none", "digital", "dualshock"].iter().position(|x| *x == k).ok_or(format!("“{k}” isn’t a controller: none, digital or dualshock."))? as u8;
                }
                if let Some(l) = a["buttons"].as_array() {
                    buttons = 0;
                    for b in l {
                        let n = b.as_str().unwrap_or("").to_lowercase();
                        let i = BUTTONS.iter().position(|x| *x == n || *x == "cross" && n == "x");
                        buttons |= 1 << i.ok_or(format!("“{n}” isn’t a button. They’re: {}.", BUTTONS.join(", ")))?;
                    }
                }
                if let Some(s) = a["sticks"].as_array() {
                    for (i, v) in s.iter().take(4).enumerate() {
                        sticks[i] = v.as_u64().unwrap_or(128).min(255) as u8;
                    }
                }
                self.input(port, kind, buttons, sticks);
                Ok(Value::Null)
            }
            "card" => {
                let slot = a["slot"].as_u64().unwrap_or(1).clamp(1, 2) as usize - 1;
                Ok(inspect::card(&c.bus.sio.cards[slot].data))
            }
            "delete_save" => {
                let slot = a["slot"].as_u64().unwrap_or(1).clamp(1, 2) as usize - 1;
                let mut d = c.bus.sio.cards[slot].data.to_vec();
                if !inspect::delete_save(&mut d, a["block"].as_u64().unwrap_or(0) as usize) {
                    return Err("There’s no save there.".into());
                }
                let answer = inspect::card(&d);
                self.insert_card(slot, d);
                Ok(answer)
            }
            _ => Err(format!("There’s no “{name}” command.")),
        }
    }

    fn status(&self) -> Value {
        let c = &self.console;
        json!({
            "bios": c.bios_name(), "disc": c.disc().map(|d| inspect::disc(d)), "seconds": c.seconds(), "cycles": c.bus.now, "frame": c.bus.gpu.frame_number,
            "pc": c.cpu.pc, "place": self.symbols.describe(c.cpu.pc), "booted": c.booted, "drive": c.bus.cdrom.state_name(),
            "width": c.bus.gpu.frame.width, "height": c.bus.gpu.frame.height, "refresh": c.bus.gpu.refresh_rate(), "pal": c.bus.gpu.pal(),
            "breakpoints": self.debug.breakpoints.len(), "symbols": self.symbols.len(), "lastException": if c.cpu.exceptions > 0 { crate::cpu::Exception::name(c.cpu.last_exception) } else { "none" },
            "canRewindSeconds": self.rewind.oldest().map_or(0.0, |o| (c.bus.now.saturating_sub(o)) as f64 / CPU_HZ as f64),
        })
    }

    /// Where it's stopped, for the ends of steps.
    fn place(&self) -> Value {
        let c = &self.console;
        let pc = c.cpu.pc;
        let text = disasm::disassemble(c.bus.peek32(pc), pc, &|a| self.symbols.describe(a));
        let l = self.symbols.line(pc);
        json!({"pc": pc, "place": self.symbols.describe(pc), "instruction": text, "seconds": c.seconds(), "cycles": c.bus.now, "frame": c.bus.gpu.frame_number, "file": l.map(|l| l.0), "line": l.map(|l| l.1)})
    }

    /// A number, or an expression that makes one.
    fn number(&self, a: &Value, key: &str) -> Result<u32, String> {
        match &a[key] {
            Value::Number(n) => n.as_i64().map(|v| v as u32).ok_or(format!("“{key}” should be a whole number.")),
            Value::String(s) => Ok(expr::eval(s, &View { c: &self.console, symbols: &self.symbols })? as u32),
            _ => Err(format!("It needs “{key}”.")),
        }
    }
    fn number_or(&self, a: &Value, key: &str, or: u32) -> Result<u32, String> {
        if a[key].is_null() { Ok(or) } else { self.number(a, key) }
    }

    /// Bytes as `hex`, `text`, or a `value` of a `size`.
    fn bytes(&self, a: &Value) -> Result<Vec<u8>, String> {
        if let Some(h) = a["hex"].as_str() {
            return unhex(h).ok_or("That isn’t hex bytes.".into());
        }
        if let Some(t) = a["text"].as_str() {
            return Ok(t.as_bytes().to_vec());
        }
        let v = self.number(a, "value").map_err(|_| "It needs “hex”, “text” or a “value”.")?;
        let n = self.number_or(a, "size", 4)?;
        if !matches!(n, 1 | 2 | 4) {
            return Err("The size can be 1, 2 or 4 bytes.".into());
        }
        Ok(v.to_le_bytes()[..n as usize].to_vec())
    }

    pub fn write(&mut self, at: u32, b: &[u8]) -> bool {
        let ok = b.iter().enumerate().all(|(i, v)| self.console.bus.poke8(at.wrapping_add(i as u32), *v));
        self.console.cpu.flush_icache();
        self.changed();
        ok
    }

    fn search(&self, a: &Value) -> Answer {
        let want = self.bytes(a)?;
        if want.is_empty() {
            return Err("What for?".into());
        }
        let step = if a["value"].is_null() { 1 } else { want.len() };
        let max = self.number_or(a, "max", 100)? as usize;
        let ram = &self.console.bus.ram[..];
        let mut found = Vec::new();
        let within = a["within"].as_array();
        if let Some(l) = within {
            // Narrowing down an earlier search.
            for x in l.iter().filter_map(|x| x.as_u64()) {
                let i = x as usize & (ram.len() - 1);
                if ram.get(i..i + want.len()) == Some(&want) {
                    found.push(x);
                }
            }
        } else {
            for i in (0..=ram.len() - want.len()).step_by(step) {
                if ram[i] == want[0] && ram[i..i + want.len()] == want[..] {
                    found.push(0x8000_0000 + i as u64);
                }
            }
        }
        let total = found.len();
        found.truncate(max);
        Ok(json!({"addresses": found, "total": total}))
    }

    fn disassemble(&self, a: &Value) -> Answer {
        let c = &self.console;
        let before = self.number_or(a, "before", 0)?.min(4096);
        let at = (self.number_or(a, "address", c.cpu.pc)? & !3).wrapping_sub(before * 4);
        let count = self.number_or(a, "count", 32)?.min(4096);
        let mut last = None;
        Ok((0..count).map(|i| {
            let pc = at.wrapping_add(i * 4);
            let op = c.bus.peek32(pc);
            let mut v = json!({
                "address": pc, "op": op, "current": pc == c.cpu.pc,
                "text": if Bus::is_memory(pc) { disasm::disassemble(op, pc, &|a| self.symbols.describe(a)) } else { "—".into() },
            });
            if let Some(s) = self.symbols.exact(pc) {
                v["symbol"] = json!(s);
            }
            if let Some(l) = self.symbols.line(pc) {
                if last != Some(l) {
                    v["file"] = json!(l.0);
                    v["line"] = json!(l.1);
                }
                last = Some(l);
            }
            if let Some(t) = disasm::target(op, pc) {
                v["target"] = json!(t);
            }
            if let Some(b) = self.debug.breakpoints.iter().find(|b| b.kind == Kind::Execute && (pc & 0x1FFF_FFFF).wrapping_sub(b.address & 0x1FFF_FFFF) < b.length.max(4)) {
                v["breakpoint"] = json!(b.id);
                v["breakpointEnabled"] = json!(b.enabled);
            }
            if let Some(i) = debug::word_index(pc) {
                if self.debug.counts.get(i).is_some_and(|n| *n > 0) {
                    v["count"] = json!(self.debug.counts[i]);
                    v["cycles"] = json!(self.debug.cycles[i]);
                }
            }
            if pc == c.cpu.pc {
                if let Some((m, size, _)) = disasm::access(op, &c.cpu.regs) {
                    let now = View { c, symbols: &self.symbols };
                    v["note"] = json!(format!("0x{m:08X} = 0x{:0w$X}", expr::Scope::read(&now, m, size), w = size as usize * 2));
                }
            }
            v
        }).collect())
    }

    /// Conditions are tried once, so mistakes show now and not later.
    fn check(&self, a: &Value) -> Result<(), String> {
        match a["condition"].as_str() {
            Some(s) if !s.is_empty() => {
                let r = expr::eval(s, &View { c: &self.console, symbols: &self.symbols });
                r.map(|_| ()).or_else(|e| if e.contains("zero") { Ok(()) } else { Err(e) })
            }
            _ => Ok(()),
        }
    }

    fn add_breakpoint(&mut self, a: &Value) -> Answer {
        let k = a["kind"].as_str().unwrap_or("execute");
        let kind = KINDS.iter().find(|x| x.0 == k).map(|x| x.1).ok_or(format!("“{k}” isn’t a kind of breakpoint."))?;
        self.check(a)?;
        let address = match kind {
            Kind::Exception if a["address"].is_null() => 1 << 4 | 1 << 5 | 1 << 6 | 1 << 7 | 1 << 10 | 1 << 11 | 1 << 12,
            Kind::Interrupt if a["address"].is_null() => {
                let n = a["source"].as_str().unwrap_or("");
                match debug::IRQS.iter().position(|x| x.eq_ignore_ascii_case(n)) {
                    Some(i) => 1 << i,
                    None if n.is_empty() => 0x7FF,
                    None => return Err(format!("“{n}” isn’t an interrupt. They’re: {}.", debug::IRQS.join(", "))),
                }
            }
            Kind::Bios if a["address"].is_null() => 0,
            _ => match (a["file"].as_str(), a["line"].as_u64()) {
                (Some(f), Some(l)) => self.symbols.line_address(f, l as u32).ok_or(format!("No code came from line {l} of {f}."))?.0,
                _ => self.number(a, "address")?,
            },
        };
        if kind == Kind::Execute && debug::word_index(address).is_none() {
            return Err(format!("No code can run at 0x{address:08X}."));
        }
        let address = if kind == Kind::Execute { address & !3 } else { address };
        let length = self.number_or(a, "length", 4)?;
        let id = {
            let b = self.debug.add(kind, address, length);
            set(b, a);
            b.id
        };
        self.debug.refresh(&self.console.bus);
        let b = self.debug.breakpoints.iter().find(|b| b.id == id).unwrap();
        Ok(self.describe(b))
    }

    fn describe(&self, b: &Breakpoint) -> Value {
        let kind = KINDS.iter().find(|k| k.1 == b.kind).unwrap().0;
        let names = |list: &[&str]| (0..list.len()).filter(|i| b.address >> i & 1 != 0).map(|i| list[i]).collect::<Vec<_>>().join(", ");
        let place = match b.kind {
            Kind::Exception => {
                let all: Vec<&str> = (0..16).filter(|i| b.address >> i & 1 != 0).map(crate::cpu::Exception::name).filter(|n| *n != "unknown").collect();
                all.join(", ")
            }
            Kind::Interrupt if b.address & 0x7FF == 0x7FF => "any interrupt".into(),
            Kind::Interrupt => names(&debug::IRQS),
            Kind::Bios if b.address == 0 => "any BIOS call".into(),
            Kind::Bios => debug::bios_call(b.address),
            _ => self.symbols.describe(b.address).unwrap_or(format!("0x{:08X}", b.address)),
        };
        let l = self.symbols.line(b.address);
        json!({
            "id": b.id, "kind": kind, "address": b.address, "length": b.length, "place": place, "condition": b.condition, "log": b.log, "ignore": b.ignore,
            "hits": b.hits, "enabled": b.enabled, "file": l.map(|l| l.0), "line": l.map(|l| l.1),
        })
    }

    /// Sets what to run to. The machine then has to be run: it stops when it's there.
    fn step(&mut self, a: &Value) -> Answer {
        let c = &self.console;
        let (pc, sp) = (c.cpu.pc, c.cpu.regs[29]);
        let n = self.number_or(a, "count", 1)?.max(1) as u64;
        let line = self.symbols.line(pc).map(|(f, l)| (f.to_string(), l));
        let goal = match a["kind"].as_str().unwrap_or("into") {
            "into" => Goal::Instructions(n),
            "over" if disasm::is_call(c.bus.peek32(pc)) => Goal::At { pc: pc.wrapping_add(8), sp },
            "over" => Goal::Instructions(1),
            "out" => {
                let stack = debug::call_stack(c, &self.symbols);
                let f = stack.first().filter(|f| Bus::is_memory(f.ra) && f.ra & 3 == 0).ok_or("It’s not clear where this returns to.")?;
                // (In the caller, the stack's no lower than it is here.)
                Goal::At { pc: f.ra, sp: stack.get(1).map_or(sp, |g| g.sp.max(sp)) }
            }
            "frame" => Goal::Frame(c.bus.gpu.frame_number + n),
            "scanline" => {
                let line = match a["line"].as_u64() {
                    Some(l) => l as u32,
                    None => (c.bus.gpu.line + n as u32) % c.bus.gpu.lines_per_frame(),
                };
                Goal::Scanline(line, c.bus.now)
            }
            "interrupt" => Goal::Interrupt(c.cpu.interrupts),
            "to" => Goal::At { pc: self.number(a, "address")? & !3, sp: 0 },
            k @ ("line" | "line_over") => match line {
                Some((file, line)) => Goal::Line { file, line, over: k == "line_over", away: None },
                None => return self.step(&json!({"kind": if k == "line" { "into" } else { "over" }})),
            },
            k => return Err(format!("“{k}” isn’t a kind of step.")),
        };
        self.debug.goal = Some(goal);
        self.debug.pass = self.console.bus.now;
        Ok(Value::Null)
    }

    fn trace(&mut self, a: &Value) -> Answer {
        if let Some(on) = a["on"].as_bool() {
            if on && !self.debug.trace_on {
                self.debug.trace.clear();
            }
            self.debug.trace_on = on;
        }
        let n = self.number_or(a, "count", 100)? as usize;
        let d = &self.debug;
        let lines: Vec<Value> = d.trace.iter().skip(d.trace.len().saturating_sub(n)).map(|t| {
            let mut v = json!({"address": t.pc, "op": t.op, "cycle": t.at, "text": disasm::disassemble(t.op, t.pc, &|a| self.symbols.describe(a)), "place": self.symbols.describe(t.pc)});
            if t.reg != 255 {
                v["register"] = json!(disasm::REGS[t.reg as usize]);
                v["value"] = json!(t.value);
            }
            v
        }).collect();
        Ok(json!({"on": d.trace_on, "lines": lines, "kept": d.trace.len()}))
    }

    fn profile(&mut self, a: &Value) -> Answer {
        if flag(a, "clear") {
            self.debug.clear_profile();
        }
        if let Some(on) = a["on"].as_bool() {
            self.debug.set_profile(on);
        }
        let d = &self.debug;
        let total: u64 = d.cycles.iter().sum();
        let max = self.number_or(a, "max", 40)? as usize;
        // By function: each symbol's, or without symbols, each 256 bytes.
        let mut by: BTreeMap<u32, (u64, u64, String)> = BTreeMap::new();
        for (i, &n) in d.cycles.iter().enumerate().filter(|(_, n)| **n > 0) {
            let at = debug::word_address(i);
            let (key, name) = match self.symbols.at(at) {
                Some((s, _)) => (s.address, s.name.clone()),
                None => (at & !0xFF, format!("0x{:08X}", at & !0xFF)),
            };
            let e = by.entry(key).or_insert((0, 0, name));
            e.0 += n;
            e.1 += d.counts[i] as u64;
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        let functions: Vec<Value> = v.iter().take(max).map(|(at, (n, count, name))| json!({
            "address": at, "name": name, "cycles": n, "instructions": count, "percent": *n as f64 * 100.0 / total.max(1) as f64,
        })).collect();
        Ok(json!({"on": d.profile_on, "cycles": total, "functions": functions}))
    }
}

/// Commands that don't need a machine.
pub fn lone_command(name: &str, a: &Value) -> Answer {
    let open = || Disc::open(Path::new(text(a, "path")?));
    match name {
        "disc" => Ok(inspect::disc(&open()?)),
        "disc_files" => files(&open()?, a["directory"].as_str().unwrap_or("")),
        "extract" => {
            let d = open()?;
            let f = d.find(text(a, "file")?).ok_or("That file isn’t on the disc.")?;
            std::fs::write(text(a, "to")?, d.file(&f)).map_err(|e| e.to_string())?;
            Ok(json!({"size": f.size}))
        }
        "bios" => {
            let b = std::fs::read(text(a, "path")?).map_err(|e| e.to_string())?;
            let is = b.len() == crate::bus::BIOS_SIZE;
            Ok(json!({"valid": is, "name": if is { crate::console::bios_name(&b) } else { String::new() }}))
        }
        "card" => Ok(inspect::card(&std::fs::read(text(a, "path")?).map_err(|e| e.to_string())?)),
        "delete_save" => {
            let p = text(a, "path")?;
            let mut d = std::fs::read(p).map_err(|e| e.to_string())?;
            if !inspect::delete_save(&mut d, a["block"].as_u64().unwrap_or(0) as usize) {
                return Err("There’s no save there.".into());
            }
            std::fs::write(p, &d).map_err(|e| e.to_string())?;
            Ok(inspect::card(&d))
        }
        "new_card" => {
            std::fs::write(text(a, "path")?, Card::formatted()).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "buttons" => Ok(json!(BUTTONS)),
        _ => Err(format!("There’s no “{name}” command.")),
    }
}

fn files(d: &Disc, path: &str) -> Answer {
    let dir = if path.trim_matches(['/', '\\']).is_empty() { d.root() } else { d.find(path) }.ok_or("There’s no such folder on the disc.")?;
    if !dir.directory {
        return Err("That’s a file, not a folder.".into());
    }
    let one = |e: &Entry| json!({"name": e.name, "size": e.size, "sector": e.lba, "folder": e.directory});
    Ok(d.list(&dir).iter().map(one).collect())
}

fn set(b: &mut Breakpoint, a: &Value) {
    if let Some(s) = a["condition"].as_str() {
        b.condition = s.trim().into();
    }
    if let Some(s) = a["log"].as_str() {
        b.log = s.into();
    }
    if let Some(n) = a["ignore"].as_u64() {
        b.ignore = n as u32;
    }
    if let Some(v) = a["enabled"].as_bool() {
        b.enabled = v;
    }
    if let Some(v) = a["hits"].as_u64() {
        b.hits = v as u32;
    }
}

fn reason(r: &Reason) -> Value {
    json!({"kind": r.kind, "text": r.text, "breakpoint": r.breakpoint})
}
fn text<'a>(a: &'a Value, key: &str) -> Result<&'a str, String> {
    a[key].as_str().ok_or(format!("It needs “{key}”."))
}
fn flag(a: &Value, key: &str) -> bool {
    a[key].as_bool().unwrap_or(false)
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02X}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let d: Vec<u8> = s.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    (d.len() % 2 == 0).then(|| d.chunks(2).map(|p| p[0] << 4 | p[1]).collect())
}

//! A small assembler, for patching programs while they run.
//!
//! The usual MIPS syntax, one instruction or directive to a line: labels, `.org`, `.word`, `.half`,
//! `.byte`, `.ascii`, `.asciiz`, `.space`, `.align`; comments with `#`, `;` or `//`. Nothing is moved or
//! added: delay slots are yours to fill. `li`, `la`, `move`, `b`, `beqz`, `blt` and friends work.

use crate::disasm::{COP0, GTE_CONTROL, GTE_DATA, GTE_OPS, REGS};
use crate::expr::{self, Scope};
use std::collections::HashMap;

pub struct Line {
    pub address: u32,
    pub bytes: Vec<u8>,
    pub source: String,
}

struct Names<'a> {
    labels: &'a HashMap<String, u32>,
    outer: &'a dyn Scope,
    here: u32,
    /// On the first pass, labels further on aren't known.
    strict: bool,
    missed: std::cell::Cell<bool>,
}
impl Scope for Names<'_> {
    fn name(&self, n: &str) -> Option<i64> {
        if n == "." {
            return Some(self.here as i64);
        }
        let v = self.labels.get(n).map(|&v| v as i64).or_else(|| self.outer.name(n));
        if v.is_none() && !self.strict {
            self.missed.set(true);
            return Some(self.here as i64);
        }
        v
    }
    fn read(&self, a: u32, bytes: u32) -> u32 {
        self.outer.read(a, bytes)
    }
}

pub fn assemble(source: &str, origin: u32, scope: &dyn Scope) -> Result<(Vec<Line>, HashMap<String, u32>), String> {
    let mut labels = HashMap::new();
    let mut lines = Vec::new();
    for strict in [false, true] {
        lines = pass(source, origin, scope, &mut labels, strict)?;
    }
    Ok((lines, labels))
}

fn pass(source: &str, origin: u32, scope: &dyn Scope, labels: &mut HashMap<String, u32>, strict: bool) -> Result<Vec<Line>, String> {
    let mut at = origin;
    let mut out = Vec::new();
    for (n, full) in source.lines().enumerate() {
        let bad = |e: String| format!("Line {}: {e}", n + 1);
        let mut l = uncomment(full).trim();
        while let Some(i) = l.find(':').filter(|&i| i > 0 && l[..i].chars().all(|c| c.is_ascii_alphanumeric() || "_.$@".contains(c))) {
            if labels.insert(l[..i].into(), at).is_some() && !strict {
                return Err(bad(format!("“{}” is there twice.", &l[..i])));
            }
            l = l[i + 1..].trim();
        }
        if l.is_empty() {
            continue;
        }
        let (m, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let m = m.to_lowercase();
        let names = Names { labels, outer: scope, here: at, strict, missed: Default::default() };
        if m == ".org" {
            at = expr::eval(rest, &names).map_err(bad)? as u32;
            continue;
        }
        let bytes = if m.starts_with('.') {
            directive(&m, rest.trim(), at, &names)
        } else {
            if at & 3 != 0 {
                return Err(bad("Instructions have to be on a word boundary: use .align 2.".into()));
            }
            instruction(&m, &operands(rest), at, &names).map(|w| w.iter().flat_map(|w| w.to_le_bytes()).collect())
        }
        .map_err(bad)?;
        let address = at;
        at = at.wrapping_add(bytes.len() as u32);
        if at.wrapping_sub(origin) > 4 << 20 {
            return Err(bad("That's too much.".into()));
        }
        out.push(Line { address, bytes, source: l.to_string() });
    }
    Ok(out)
}

/// A line without its comment (but `#` and `;` can be in strings).
fn uncomment(l: &str) -> &str {
    let mut quote = None;
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (quote, b[i]) {
            (Some(_), b'\\') => i += 1,
            (Some(q), c) if q == c => quote = None,
            (None, c @ (b'"' | b'\'')) => quote = Some(c),
            (None, b'#' | b';') => return &l[..i],
            (None, b'/') if b.get(i + 1) == Some(&b'/') => return &l[..i],
            _ => {}
        }
        i += 1;
    }
    l
}

fn operands(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0);
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            out.push(std::mem::take(&mut cur).trim().to_string());
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn directive(m: &str, rest: &str, at: u32, names: &Names) -> Result<Vec<u8>, String> {
    let values = |size: usize| -> Result<Vec<u8>, String> {
        let mut b = Vec::new();
        for o in operands(rest) {
            b.extend_from_slice(&(expr::eval(&o, names)? as u32).to_le_bytes()[..size]);
        }
        Ok(b)
    };
    match m {
        ".word" | ".long" | ".int" => values(4),
        ".half" | ".short" | ".hword" => values(2),
        ".byte" => values(1),
        ".ascii" | ".asciiz" | ".string" => {
            let s = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).ok_or("The text needs quotes around it.")?;
            let mut b = Vec::new();
            let mut cs = s.chars();
            while let Some(c) = cs.next() {
                let c = if c == '\\' {
                    match cs.next() {
                        Some('n') => '\n',
                        Some('r') => '\r',
                        Some('t') => '\t',
                        Some('0') => '\0',
                        Some(c) => c,
                        None => '\\',
                    }
                } else {
                    c
                };
                b.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            if m != ".ascii" {
                b.push(0);
            }
            Ok(b)
        }
        ".space" | ".skip" => {
            let n = expr::eval(rest, names)? as u32;
            if n > 2 << 20 { Err("That's too much.".into()) } else { Ok(vec![0; n as usize]) }
        }
        ".align" => {
            let n = 1u32 << (expr::eval(rest, names)? as u32).min(16);
            Ok(vec![0; (at.wrapping_neg() & (n - 1)) as usize])
        }
        ".set" | ".text" | ".data" | ".globl" | ".global" | ".ent" | ".end" => Ok(vec![]),
        _ => Err(format!("There's no {m} directive here.")),
    }
}

fn register(s: &str) -> Result<u32, String> {
    let n = s.trim().trim_start_matches('$').to_lowercase();
    REGS.iter()
        .position(|r| *r == n)
        .or(match n.as_str() {
            "s8" => Some(30),
            "r0" => Some(0),
            // (A bare number is a number.)
            _ if s.trim().starts_with(['$', 'r', 'R']) => n.trim_start_matches('r').parse().ok().filter(|&i| i < 32),
            _ => None,
        })
        .map(|i| i as u32)
        .ok_or(format!("“{s}” isn't a register."))
}

fn instruction(m: &str, o: &[String], at: u32, names: &Names) -> Result<Vec<u32>, String> {
    let need = |n: usize| if o.len() == n { Ok(()) } else { Err(format!("“{m}” takes {n} operand{}.", if n == 1 { "" } else { "s" })) };
    let r = |i: usize| register(o.get(i).map_or("", |s| s));
    let v = |i: usize| -> Result<i64, String> {
        let s = o.get(i).ok_or("Something's missing at the end.")?;
        let part = |p: &str| s.to_lowercase().starts_with(p).then(|| &s[p.len()..]);
        if let Some(e) = part("%hi") {
            return Ok((expr::eval(e, names)? as u32).wrapping_add(0x8000) as i64 >> 16);
        }
        if let Some(e) = part("%lo") {
            return Ok(expr::eval(e, names)? as i16 as i64);
        }
        expr::eval(s, names)
    };
    let fits = |x: i64, lo: i64, hi: i64| {
        // (The top half of the unsigned range is negative numbers.)
        let s = x as u32 as i32 as i64;
        if (lo..=hi).contains(&s) || !names.strict { Ok(s as u32 & 0xFFFF) } else { Err(format!("{x} doesn't fit in 16 bits.")) }
    };
    let signed = |i: usize| v(i).and_then(|x| fits(x, -32768, 32767));
    let unsigned = |i: usize| v(i).and_then(|x| fits(x, 0, 65535));
    let branch = |i: usize, at: u32| -> Result<u32, String> {
        let d = (v(i)? as u32).wrapping_sub(at.wrapping_add(4)) as i32;
        if names.strict && (d & 3 != 0 || d >> 2 != (d >> 2) as i16 as i32) {
            return Err("That's too far away to branch to.".into());
        }
        Ok((d >> 2) as u32 & 0xFFFF)
    };
    let rrr = |f: u32, d: u32, s: u32, t: u32| s << 21 | t << 16 | d << 11 | f;
    let imm = |op: u32, t: u32, s: u32, i: u32| op << 26 | s << 21 | t << 16 | i;
    let find = |list: &[&str], s: &str| -> Result<u32, String> {
        let n = s.trim_start_matches('$').to_lowercase();
        list.iter().position(|x| *x == n).or(n.trim_start_matches('r').parse().ok().filter(|&i| i < 32)).map(|i| i as u32).ok_or(format!("“{s}” isn't one of its registers."))
    };

    if let Some(g) = GTE_OPS.iter().find(|g| g.0 == m) {
        return Ok(vec![g.2]);
    }
    let three = [
        ("add", 0x20), ("addu", 0x21), ("sub", 0x22), ("subu", 0x23), ("and", 0x24), ("or", 0x25), ("xor", 0x26), ("nor", 0x27),
        ("slt", 0x2A), ("sltu", 0x2B),
    ];
    if let Some((_, f)) = three.iter().find(|t| t.0 == m) {
        // (Two operands: the first is both. A number: the immediate form.)
        let o3 = if o.len() == 2 { 1 } else { need(3)?; 2 };
        if register(&o[o3]).is_err() {
            return instruction(match m { "add" => "addi", "addu" => "addiu", "and" => "andi", "or" => "ori", "xor" => "xori", "slt" => "slti", "sltu" => "sltiu", _ => return r(o3).map(|_| vec![]) }, o, at, names);
        }
        return Ok(vec![rrr(*f, r(0)?, r(o3 - 1)?, r(o3)?)]);
    }
    let immediates = [("addi", 8), ("addiu", 9), ("slti", 10), ("sltiu", 11), ("andi", 12), ("ori", 13), ("xori", 14)];
    if let Some((_, op)) = immediates.iter().find(|t| t.0 == m) {
        let l = if o.len() == 2 { 1 } else { need(3)?; 2 };
        return Ok(vec![imm(*op, r(0)?, r(l - 1)?, if *op < 12 { signed(l)? } else { unsigned(l)? })]);
    }
    let shifts = [("sll", 0), ("srl", 2), ("sra", 3), ("sllv", 4), ("srlv", 6), ("srav", 7)];
    if let Some((_, f)) = shifts.iter().find(|t| t.0 == m) {
        need(3)?;
        return Ok(vec![match register(&o[2]) {
            Ok(s) => rrr(f | 4, r(0)?, s, r(1)?),
            Err(_) => rrr(*f, r(0)?, 0, r(1)?) | (v(2)? as u32 & 31) << 6,
        }]);
    }
    let memory = [
        ("lb", 0x20), ("lh", 0x21), ("lwl", 0x22), ("lw", 0x23), ("lbu", 0x24), ("lhu", 0x25), ("lwr", 0x26), ("sb", 0x28),
        ("sh", 0x29), ("swl", 0x2A), ("sw", 0x2B), ("swr", 0x2E), ("lwc2", 0x32), ("swc2", 0x3A),
    ];
    if let Some((_, op)) = memory.iter().find(|t| t.0 == m) {
        need(2)?;
        let t = if op & 0x10 != 0 { find(&GTE_DATA, &o[0])? } else { r(0)? };
        // offset(base), (base), or just an address, by way of $at.
        if let Some((off, base)) = o[1].strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
            if let Ok(b) = register(base) {
                let off = off.trim();
                let x = if off.is_empty() {
                    0
                } else if off.to_lowercase().starts_with("%lo") {
                    expr::eval(&off[3..], names)? as u32 & 0xFFFF
                } else {
                    fits(expr::eval(off, names)?, -32768, 32767)?
                };
                return Ok(vec![imm(*op, t, b, x)]);
            }
        }
        let a = v(1)? as u32;
        return Ok(vec![imm(15, 1, 0, a.wrapping_add(0x8000) >> 16), imm(*op, t, 1, a & 0xFFFF)]);
    }
    let compare = [("blt", 0x2A, 0, 5), ("bge", 0x2A, 0, 4), ("bgt", 0x2A, 1, 5), ("ble", 0x2A, 1, 4)];
    if let Some((_, f, swap, op)) = compare.iter().find(|t| t.0 == m.trim_end_matches('u')) {
        need(3)?;
        let (mut a, mut b) = (r(0)?, r(1)?);
        if *swap == 1 {
            std::mem::swap(&mut a, &mut b);
        }
        let f = f + m.ends_with('u') as u32;
        return Ok(vec![rrr(f, 1, a, b), imm(*op, 0, 1, branch(2, at + 4)?)]);
    }
    let one = |w: u32| Ok(vec![w]);
    match m {
        "nop" => one(0),
        "move" => { need(2)?; one(rrr(0x21, r(0)?, r(1)?, 0)) }
        "not" => one(rrr(0x27, r(0)?, r(o.len() - 1)?, 0)),
        "neg" | "negu" => one(rrr(0x23, r(0)?, 0, r(o.len() - 1)?)),
        "li" | "la" => {
            need(2)?;
            let x = v(1)? as u32;
            // (A label's address isn't known on the first pass, so it always has the room.)
            if m == "la" || names.missed.get() {
                return Ok(vec![imm(15, r(0)?, 0, x >> 16), imm(13, r(0)?, r(0)?, x & 0xFFFF)]);
            }
            if x as i32 == x as i16 as i32 {
                one(imm(9, r(0)?, 0, x & 0xFFFF))
            } else if x < 0x1_0000 {
                one(imm(13, r(0)?, 0, x))
            } else if x & 0xFFFF == 0 {
                one(imm(15, r(0)?, 0, x >> 16))
            } else {
                Ok(vec![imm(15, r(0)?, 0, x >> 16), imm(13, r(0)?, r(0)?, x & 0xFFFF)])
            }
        }
        "lui" => { need(2)?; one(imm(15, r(0)?, 0, unsigned(1)?)) }
        "b" => { need(1)?; one(imm(4, 0, 0, branch(0, at)?)) }
        "bal" => { need(1)?; one(imm(1, 0x11, 0, branch(0, at)?)) }
        "beq" | "bne" => { need(3)?; one(imm(4 + (m == "bne") as u32, r(1)?, r(0)?, branch(2, at)?)) }
        "beqz" | "bnez" | "blez" | "bgtz" => {
            need(2)?;
            one(imm(match m { "beqz" => 4, "bnez" => 5, "blez" => 6, _ => 7 }, 0, r(0)?, branch(1, at)?))
        }
        "bltz" | "bgez" | "bltzal" | "bgezal" => {
            need(2)?;
            one(imm(1, match m { "bltz" => 0, "bgez" => 1, "bltzal" => 0x10, _ => 0x11 }, r(0)?, branch(1, at)?))
        }
        "j" | "jal" => {
            need(1)?;
            if let Ok(s) = register(&o[0]) {
                return one(if m == "j" { rrr(8, 0, s, 0) } else { rrr(9, 31, s, 0) });
            }
            let a = v(0)? as u32;
            if names.strict && (a & 3 != 0 || a >> 28 != at.wrapping_add(4) >> 28) {
                return Err("That's too far away to jump to.".into());
            }
            one(if m == "j" { 2 } else { 3 } << 26 | a >> 2 & 0x3FF_FFFF)
        }
        "jr" => { need(1)?; one(rrr(8, 0, r(0)?, 0)) }
        "jalr" => one(if o.len() == 2 { rrr(9, r(0)?, r(1)?, 0) } else { need(1)?; rrr(9, 31, r(0)?, 0) }),
        "syscall" | "break" => {
            let code = if o.is_empty() { 0 } else { v(0)? as u32 & 0xF_FFFF };
            one(code << 6 | if m == "break" { 13 } else { 12 })
        }
        "mfhi" | "mflo" => { need(1)?; one(rrr(if m == "mfhi" { 16 } else { 18 }, r(0)?, 0, 0)) }
        "mthi" | "mtlo" => { need(1)?; one(rrr(if m == "mthi" { 17 } else { 19 }, 0, r(0)?, 0)) }
        "mult" | "multu" | "div" | "divu" => {
            need(2)?;
            one(rrr(match m { "mult" => 24, "multu" => 25, "div" => 26, _ => 27 }, 0, r(0)?, r(1)?))
        }
        "mfc0" | "mtc0" => { need(2)?; one(0x4000_0000 | ((m == "mtc0") as u32) << 23 | r(0)? << 16 | find(&COP0, &o[1])? << 11) }
        "rfe" => one(0x4200_0010),
        "mfc2" | "mtc2" => { need(2)?; one(0x4800_0000 | ((m == "mtc2") as u32) << 23 | r(0)? << 16 | find(&GTE_DATA, &o[1])? << 11) }
        "cfc2" | "ctc2" => { need(2)?; one(0x4840_0000 | ((m == "ctc2") as u32) << 23 | r(0)? << 16 | find(&GTE_CONTROL, &o[1])? << 11) }
        "cop2" => { need(1)?; one(0x4A00_0000 | v(0)? as u32 & 0x1FF_FFFF) }
        _ => Err(format!("There's no “{m}” instruction.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disasm::disassemble;
    struct None_;
    impl Scope for None_ {
        fn name(&self, _: &str) -> Option<i64> { None }
        fn read(&self, _: u32, _: u32) -> u32 { 0 }
    }
    fn words(s: &str) -> Vec<u32> {
        let l = assemble(s, 0x8001_0000, &None_).unwrap().0;
        l.iter().flat_map(|l| l.bytes.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()))).collect()
    }

    /// Whatever disassembles to an instruction assembles back to the same one.
    #[test]
    fn round_trip() {
        let mut x = 0x1234_5678u32;
        let mut done = 0;
        for i in 0..400_000u32 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let op = x ^ x >> 13 ^ i << 26;
            let t = disassemble(op, 0x8001_0000, &|_| None);
            if t.starts_with(".word") || t.starts_with("mvmva") || t.starts_with("cop2") {
                continue;
            }
            let back = words(&t);
            assert_eq!(back.len(), 1, "{t}");
            // (Bits an instruction ignores can differ, so compare what they say.)
            assert_eq!(disassemble(back[0], 0x8001_0000, &|_| None), t, "{op:08X} {:08X}", back[0]);
            done += 1;
        }
        assert!(done > 100_000);
    }

    #[test]
    fn programs() {
        let w = words("start: li t0, 0x12345678 # hi\n loop: addiu t0, t0, -1\n bnez t0, loop\n nop\n jal start\n nop\n lw a0, data\n data: .word start, 5\n .asciiz \"a;b\"");
        assert_eq!(w, [0x3C08_1234, 0x3508_5678, 0x2508_FFFF, 0x1500_FFFE, 0, 0x0C00_4000, 0, 0x3C01_8001, 0x8C24_0024, 0x8001_0000, 5, 0x0062_3B61]);
        for bad in ["addiu a0, a0, 70000", "foo a0", "lw a0", "j 0x10", "b nowhere", "x: nop\nx: nop"] {
            assert!(assemble(bad, 0x8001_0000, &None_).is_err(), "{bad}");
        }
    }
}

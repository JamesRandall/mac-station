//! The disassembler.

pub const REGS: [&str; 32] = [
    "zero", "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7", "s0", "s1", "s2",
    "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp", "ra",
];
pub const COP0: [&str; 16] = [
    "c0_0", "c0_1", "c0_2", "bpc", "c0_4", "bda", "tar", "dcic", "badvaddr", "bdam", "c0_10", "bpcm", "sr", "cause", "epc",
    "prid",
];
pub const GTE_DATA: [&str; 32] = [
    "vxy0", "vz0", "vxy1", "vz1", "vxy2", "vz2", "rgbc", "otz", "ir0", "ir1", "ir2", "ir3", "sxy0", "sxy1", "sxy2", "sxyp",
    "sz0", "sz1", "sz2", "sz3", "rgb0", "rgb1", "rgb2", "res1", "mac0", "mac1", "mac2", "mac3", "irgb", "orgb", "lzcs",
    "lzcr",
];
pub const GTE_CONTROL: [&str; 32] = [
    "r11r12", "r13r21", "r22r23", "r31r32", "r33", "trx", "try", "trz", "l11l12", "l13l21", "l22l23", "l31l32", "l33",
    "rbk", "gbk", "bbk", "lr1lr2", "lr3lg1", "lg2lg3", "lb1lb2", "lb3", "rfc", "gfc", "bfc", "ofx", "ofy", "h", "dqa",
    "dqb", "zsf3", "zsf4", "flag",
];
/// The GTE's commands: name, function, and the whole usual instruction.
pub const GTE_OPS: [(&str, u32, u32); 22] = [
    ("rtps", 0x01, 0x4A18_0001), ("nclip", 0x06, 0x4B40_0006), ("op", 0x0C, 0x4B70_000C), ("dpcs", 0x10, 0x4A78_0010),
    ("intpl", 0x11, 0x4A98_0011), ("mvmva", 0x12, 0x4A40_0012), ("ncds", 0x13, 0x4AE8_0413), ("cdp", 0x14, 0x4B28_0414),
    ("ncdt", 0x16, 0x4AF8_0416), ("nccs", 0x1B, 0x4B08_041B), ("cc", 0x1C, 0x4B38_041C), ("ncs", 0x1E, 0x4AC8_041E),
    ("nct", 0x20, 0x4AD8_0420), ("sqr", 0x28, 0x4AA0_0428), ("dcpl", 0x29, 0x4A68_0029), ("dpct", 0x2A, 0x4AF8_002A),
    ("avsz3", 0x2D, 0x4B58_002D), ("avsz4", 0x2E, 0x4B68_002E), ("rtpt", 0x30, 0x4A28_0030), ("gpf", 0x3D, 0x4B90_003D),
    ("gpl", 0x3E, 0x4BA0_003E), ("ncct", 0x3F, 0x4B18_043F),
];

pub fn rs(op: u32) -> usize {
    (op >> 21 & 31) as usize
}
pub fn rt(op: u32) -> usize {
    (op >> 16 & 31) as usize
}
pub fn rd(op: u32) -> usize {
    (op >> 11 & 31) as usize
}

/// A signed number the way people write them.
fn signed(v: i32) -> String {
    if v.abs() < 10 { v.to_string() } else if v < 0 { format!("-0x{:X}", -v) } else { format!("0x{v:X}") }
}

/// Where a branch or jump with a fixed target goes.
pub fn target(op: u32, pc: u32) -> Option<u32> {
    match op >> 26 {
        1 | 4..=7 => Some(pc.wrapping_add(4).wrapping_add(((op as i16 as i32) << 2) as u32)),
        2 | 3 => Some(pc.wrapping_add(4) & 0xF000_0000 | (op & 0x3FF_FFFF) << 2),
        _ => None,
    }
}

/// Calls a subroutine.
pub fn is_call(op: u32) -> bool {
    match op >> 26 {
        0 => op & 63 == 9 && rd(op) != 0,
        1 => rt(op) & 0x1E == 0x10,
        3 => true,
        _ => false,
    }
}

/// Has a delay slot.
pub fn is_branch(op: u32) -> bool {
    match op >> 26 {
        0 => matches!(op & 63, 8 | 9),
        1..=7 => true,
        _ => false,
    }
}

/// The address and size a load or store will use, and whether it writes.
pub fn access(op: u32, regs: &[u32]) -> Option<(u32, u32, bool)> {
    let a = || regs[rs(op)].wrapping_add(op as i16 as i32 as u32);
    Some(match op >> 26 {
        0x20 | 0x24 => (a(), 1, false),
        0x21 | 0x25 => (a(), 2, false),
        0x22 | 0x26 => (a() & !3, 4, false),
        0x23 | 0x32 => (a(), 4, false),
        0x28 => (a(), 1, true),
        0x29 => (a(), 2, true),
        0x2A | 0x2E => (a() & !3, 4, true),
        0x2B | 0x3A => (a(), 4, true),
        _ => return None,
    })
}

/// One instruction. `name` gives an address its symbol, if it has one.
pub fn disassemble(op: u32, pc: u32, name: &dyn Fn(u32) -> Option<String>) -> String {
    let (s, t, d) = (REGS[rs(op)], REGS[rt(op)], REGS[rd(op)]);
    let imm = signed(op as i16 as i32);
    let uimm = op & 0xFFFF;
    let to = || {
        let a = target(op, pc).unwrap_or(0);
        name(a).unwrap_or(format!("0x{a:08X}"))
    };
    let i = |m: &str, rest: String| format!("{m:<8}{rest}").trim_end().to_string();
    let unknown = || i(".word", format!("0x{op:08X}"));
    let mem = |m: &str, r: &str| i(m, format!("{r}, {imm}({s})"));
    match op >> 26 {
        0 => {
            let sh = op >> 6 & 31;
            match op & 63 {
                0 if op == 0 => "nop".into(),
                0 => i("sll", format!("{d}, {t}, {sh}")),
                2 => i("srl", format!("{d}, {t}, {sh}")),
                3 => i("sra", format!("{d}, {t}, {sh}")),
                4 => i("sllv", format!("{d}, {t}, {s}")),
                6 => i("srlv", format!("{d}, {t}, {s}")),
                7 => i("srav", format!("{d}, {t}, {s}")),
                8 => i("jr", s.into()),
                9 if rd(op) == 31 => i("jalr", s.into()),
                9 => i("jalr", format!("{d}, {s}")),
                12 => i("syscall", if op >> 6 != 0 { format!("0x{:X}", op >> 6 & 0xF_FFFF) } else { String::new() }),
                13 => i("break", if op >> 6 != 0 { format!("0x{:X}", op >> 6 & 0xF_FFFF) } else { String::new() }),
                16 => i("mfhi", d.into()),
                17 => i("mthi", s.into()),
                18 => i("mflo", d.into()),
                19 => i("mtlo", s.into()),
                24 => i("mult", format!("{s}, {t}")),
                25 => i("multu", format!("{s}, {t}")),
                26 => i("div", format!("{s}, {t}")),
                27 => i("divu", format!("{s}, {t}")),
                0x21 | 0x25 if rt(op) == 0 => i("move", format!("{d}, {s}")),
                f @ (0x20..=0x27 | 0x2A | 0x2B) => {
                    let m = match f {
                        0x20 => "add",
                        0x21 => "addu",
                        0x22 => "sub",
                        0x23 => "subu",
                        0x24 => "and",
                        0x25 => "or",
                        0x26 => "xor",
                        0x27 => "nor",
                        0x2A => "slt",
                        _ => "sltu",
                    };
                    i(m, format!("{d}, {s}, {t}"))
                }
                _ => unknown(),
            }
        }
        1 => {
            let m = match (rt(op) & 0x1E == 0x10, rt(op) & 1) {
                (true, 0) => "bltzal",
                (true, _) => "bgezal",
                (_, 0) => "bltz",
                _ => "bgez",
            };
            i(m, format!("{s}, {}", to()))
        }
        2 => i("j", to()),
        3 => i("jal", to()),
        4 if rs(op) == 0 && rt(op) == 0 => i("b", to()),
        4 if rt(op) == 0 => i("beqz", format!("{s}, {}", to())),
        5 if rt(op) == 0 => i("bnez", format!("{s}, {}", to())),
        4 => i("beq", format!("{s}, {t}, {}", to())),
        5 => i("bne", format!("{s}, {t}, {}", to())),
        6 => i("blez", format!("{s}, {}", to())),
        7 => i("bgtz", format!("{s}, {}", to())),
        8 => i("addi", format!("{t}, {s}, {imm}")),
        9 if rs(op) == 0 => i("li", format!("{t}, {imm}")),
        9 => i("addiu", format!("{t}, {s}, {imm}")),
        10 => i("slti", format!("{t}, {s}, {imm}")),
        11 => i("sltiu", format!("{t}, {s}, {imm}")),
        12 => i("andi", format!("{t}, {s}, 0x{uimm:X}")),
        13 if rs(op) == 0 => i("li", format!("{t}, 0x{uimm:X}")),
        13 => i("ori", format!("{t}, {s}, 0x{uimm:X}")),
        14 => i("xori", format!("{t}, {s}, 0x{uimm:X}")),
        15 => i("lui", format!("{t}, 0x{uimm:X}")),
        0x10 => match rs(op) {
            0 => i("mfc0", format!("{t}, {}", COP0[rd(op) & 15])),
            4 => i("mtc0", format!("{t}, {}", COP0[rd(op) & 15])),
            0x10 if op & 63 == 0x10 => "rfe".into(),
            _ => unknown(),
        },
        0x12 if op >> 25 & 1 != 0 => match GTE_OPS.iter().find(|g| g.1 == op & 63) {
            Some(g) if g.0 == "mvmva" => {
                let mx = ["rt", "llm", "lcm", "?"][(op >> 17 & 3) as usize];
                let v = ["v0", "v1", "v2", "ir"][(op >> 15 & 3) as usize];
                let cv = ["tr", "bk", "fc", "0"][(op >> 13 & 3) as usize];
                i("mvmva", format!("{mx}, {v}, {cv}{}{}", if op >> 19 & 1 != 0 { ", sf" } else { "" }, if op >> 10 & 1 != 0 { ", lm" } else { "" }))
            }
            Some(g) => g.0.into(),
            None => i("cop2", format!("0x{:X}", op & 0x1FF_FFFF)),
        },
        0x12 => match rs(op) {
            0 => i("mfc2", format!("{t}, {}", GTE_DATA[rd(op)])),
            2 => i("cfc2", format!("{t}, {}", GTE_CONTROL[rd(op)])),
            4 => i("mtc2", format!("{t}, {}", GTE_DATA[rd(op)])),
            6 => i("ctc2", format!("{t}, {}", GTE_CONTROL[rd(op)])),
            _ => unknown(),
        },
        0x20 => mem("lb", t),
        0x21 => mem("lh", t),
        0x22 => mem("lwl", t),
        0x23 => mem("lw", t),
        0x24 => mem("lbu", t),
        0x25 => mem("lhu", t),
        0x26 => mem("lwr", t),
        0x28 => mem("sb", t),
        0x29 => mem("sh", t),
        0x2A => mem("swl", t),
        0x2B => mem("sw", t),
        0x2E => mem("swr", t),
        0x32 => mem("lwc2", GTE_DATA[rt(op)]),
        0x3A => mem("swc2", GTE_DATA[rt(op)]),
        _ => unknown(),
    }
}

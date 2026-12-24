//! The machine described as JSON, for the debugger and for agents.

use crate::console::Console;
use crate::cpu::Exception;
use crate::debug::IRQS;
use crate::disc::{Disc, Kind};
use crate::sio::{BUTTONS, CARD_SIZE};
use crate::{cdrom, disasm, dma};
use serde_json::{json, Value};

pub fn registers(c: &Console) -> Value {
    let cpu = &c.cpu;
    let general: Vec<Value> = (0..32).map(|i| json!({"name": disasm::REGS[i], "value": cpu.visible_reg(i)})).collect();
    let cop0: Vec<Value> = [12, 13, 14, 8, 3, 5, 7, 9, 11, 6].iter().map(|&i| json!({"name": disasm::COP0[i], "value": cpu.cop0(i)})).collect();
    let code = cpu.cause >> 2 & 31;
    json!({
        "pc": cpu.pc, "npc": cpu.npc, "hi": cpu.hi, "lo": cpu.lo, "delaySlot": cpu.in_delay, "general": general, "cop0": cop0,
        "status": {
            "interrupts": cpu.sr & 1 != 0, "user": cpu.sr & 2 != 0, "cacheIsolated": cpu.cache_isolated(),
            "gte": cpu.sr >> 30 & 1 != 0, "cause": Exception::name(code), "exceptions": cpu.exceptions,
        },
    })
}

pub fn gte(c: &Console) -> Value {
    let g = &c.cpu.gte;
    let list = |names: &[&str; 32], f: &dyn Fn(usize) -> u32| -> Vec<Value> {
        (0..32).map(|i| json!({"name": names[i], "value": f(i)})).collect()
    };
    json!({"data": list(&disasm::GTE_DATA, &|i| g.read_data(i)), "control": list(&disasm::GTE_CONTROL, &|i| g.read_control(i))})
}

pub fn hardware(c: &Console) -> Value {
    let b = &c.bus;
    let irqs: Vec<Value> = (0..11).map(|i| json!({"name": IRQS[i], "pending": b.irq.stat >> i & 1 != 0, "enabled": b.irq.mask >> i & 1 != 0})).collect();
    let channels: Vec<Value> = b.dma.channels.iter().enumerate().map(|(i, ch)| {
        let sync = ["burst", "blocks", "linked list", "?"][(ch.chcr >> 9 & 3) as usize];
        json!({
            "name": dma::NAMES[i], "enabled": b.dma.dpcr >> (i * 4 + 3) & 1 != 0, "busy": ch.chcr >> 24 & 1 != 0, "address": ch.madr,
            "block": ch.bcr, "control": ch.chcr, "sync": sync, "fromRAM": ch.chcr & 1 != 0,
        })
    }).collect();
    let timers: Vec<Value> = b.timers.timers.iter().enumerate().map(|(i, t)| {
        let source = match (i, t.mode >> 8 & 3) {
            (0, 1 | 3) => "dot clock",
            (1, 1 | 3) => "scanlines",
            (2, 2 | 3) => "CPU clock / 8",
            _ => "CPU clock",
        };
        json!({"counter": t.counter, "target": t.target, "mode": t.mode, "source": source, "irqAtTarget": t.mode >> 4 & 1 != 0, "irqAtOverflow": t.mode >> 5 & 1 != 0})
    }).collect();
    let g = &b.gpu;
    let s = &g.last_stats;
    let gpu = json!({
        "status": g.status(b.now), "width": g.frame.width, "height": g.frame.height, "pal": g.pal(), "interlaced": g.interlaced(),
        "refresh": g.refresh_rate(), "scanline": g.line, "lines": g.lines_per_frame(), "vblank": g.in_vblank, "blank": g.display_disabled,
        "displayStart": [g.display_start & 1023, g.display_start >> 10 & 511], "colour24": g.display_mode >> 4 & 1 != 0,
        "drawArea": [g.draw.left, g.draw.top, g.draw.right, g.draw.bottom], "drawOffset": g.draw.offset,
        "texturePage": [(g.draw.mode & 15) * 64, (g.draw.mode >> 4 & 1) * 256], "textureDepth": ([4, 8, 15, 15][(g.draw.mode >> 7 & 3) as usize]),
        "dither": g.draw.mode >> 9 & 1 != 0, "frame": g.frame_number,
        "lastFrame": {"polygons": s.polygons, "rectangles": s.rectangles, "lines": s.lines, "fills": s.fills, "copies": s.copies, "uploads": s.uploads, "busyCycles": s.busy},
    });
    let phases = ["off", "attack", "decay", "sustain", "release"];
    let voices: Vec<Value> = b.spu.voices.iter().enumerate().map(|(i, v)| json!({
        "voice": i, "phase": phases[(v.phase as usize).min(4)], "level": v.level, "volume": [v.volume[0].level, v.volume[1].level],
        "pitch": v.pitch, "hz": v.pitch as f64 * 44100.0 / 4096.0, "start": (v.start as u32) * 8, "address": v.address, "adsr": v.adsr, "output": v.output,
        "noise": b.spu.noise >> i & 1 != 0, "fm": b.spu.fm >> i & 1 != 0, "reverb": b.spu.reverb_on >> i & 1 != 0, "muted": b.spu.muted >> i & 1 != 0,
    })).collect();
    let cd = &b.cdrom;
    let pads: Vec<Value> = b.sio.pads.iter().map(|p| {
        let held: Vec<&str> = (0..16).filter(|i| p.buttons >> i & 1 != 0).map(|i| BUTTONS[i]).collect();
        json!({"kind": (["none", "digital", "dualshock"][(p.kind as usize).min(2)]), "buttons": held, "analog": p.analog, "sticks": p.sticks, "rumble": p.rumble})
    }).collect();
    json!({
        "irq": irqs, "dma": channels, "timers": timers, "gpu": gpu, "pads": pads, "mdec": {"status": b.mdec.status()}, "post": b.post,
        "spu": {"voices": voices, "control": b.spu.control, "volume": [b.spu.main[0].level, b.spu.main[1].level]},
        "cdrom": {"state": cd.state_name(), "sector": cd.position, "mode": cd.mode(), "sectorsRead": cd.sectors_read, "speed": cd.speed},
    })
}

pub fn disc(d: &Disc) -> Value {
    let tracks: Vec<Value> = d.tracks.iter().map(|t| {
        let kind = if t.kind == Kind::Audio { "audio" } else { "data" };
        json!({"number": t.number, "kind": kind, "start": t.start, "sectors": t.end - t.start})
    }).collect();
    json!({
        "serial": d.serial, "region": d.region.name(), "label": d.label, "boot": d.boot, "tracks": tracks,
        "path": d.path.as_ref().map(|p| p.to_string_lossy()), "sectors": d.end(),
    })
}

/// A game's saves on a memory card.
pub fn card(data: &[u8]) -> Value {
    if data.len() != CARD_SIZE {
        return json!({"formatted": false, "saves": [], "free": 0});
    }
    let formatted = &data[..2] == b"MC";
    let (mut saves, mut free) = (Vec::new(), 0);
    for block in 1..16usize {
        let e = &data[block * 128..][..128];
        if e[0] & 0xF0 == 0xA0 {
            free += 1;
        }
        if e[0] != 0x51 {
            continue;
        }
        let size = u32::from_le_bytes(e[4..8].try_into().unwrap());
        let file: String = e[10..30].iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
        let head = &data[block * 8192..][..512];
        let frames = if &head[..2] == b"SC" { (head[2] & 15).clamp(1, 3) as usize } else { 0 };
        let colour = |i: usize| crate::gpu::rgba(u16::from_le_bytes([head[0x60 + i * 2], head[0x61 + i * 2]]));
        let icon: Vec<u32> = if frames == 0 { vec![] } else {
            (0..256).map(|i| (head[0x80 + i / 2] >> (i % 2 * 4) & 15) as usize).map(|n| if head[0x60 + n * 2] == 0 && head[0x61 + n * 2] == 0 { 0 } else { colour(n) }).collect()
        };
        let serial = file.get(2..12).unwrap_or("").to_string();
        saves.push(json!({"block": block, "file": file, "serial": serial, "title": shift_jis(&head[4..68]), "blocks": size.div_ceil(8192), "icon": icon}));
    }
    json!({"formatted": formatted, "saves": saves, "free": free})
}

/// Takes a save off a card: its blocks go back to being free (as the BIOS does, keeping what was in them).
pub fn delete_save(data: &mut [u8], first: usize) -> bool {
    if data.len() != CARD_SIZE || !(1..16).contains(&first) || data[first * 128] != 0x51 {
        return false;
    }
    let mut block = first;
    for _ in 0..15 {
        let e = &mut data[block * 128..][..128];
        e[0] = e[0] & 0x0F | 0xA0;
        let next = u16::from_le_bytes([e[8], e[9]]);
        e[127] = e[..127].iter().fold(0, |a, b| a ^ b);
        block = next as usize + 1;
        if next >= 15 {
            break;
        }
    }
    true
}

/// Save titles are mostly full-width letters in Shift-JIS. Kana come out too; kanji don't.
fn shift_jis(b: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() && b[i] != 0 {
        let hi = b[i];
        if hi < 0x80 {
            out.push(hi as char);
            i += 1;
            continue;
        }
        let Some(&lo) = b.get(i + 1) else { break };
        i += 2;
        out.push(match (hi, lo) {
            (0x82, 0x4F..=0x58) => (b'0' + lo - 0x4F) as char,
            (0x82, 0x60..=0x79) => (b'A' + lo - 0x60) as char,
            (0x82, 0x81..=0x9A) => (b'a' + lo - 0x81) as char,
            (0x82, 0x9F..=0xF1) => char::from_u32(0x3041 + lo as u32 - 0x9F).unwrap_or('□'),
            (0x83, 0x40..=0x96) => char::from_u32(0x30A1 + lo as u32 - 0x40 - (lo > 0x7F) as u32).unwrap_or('□'),
            (0x81, _) => match lo {
                0x40 => ' ', 0x41 | 0x43 => ',', 0x42 | 0x44 => '.', 0x45 => '·', 0x46 => ':', 0x47 => ';', 0x48 => '?', 0x49 => '!',
                0x51 => '_', 0x5B | 0x5C | 0x5D | 0x7C => '-', 0x5E => '/', 0x60 => '~', 0x62 => '|', 0x65 | 0x66 => '\'', 0x67 | 0x68 => '"',
                0x69 => '(', 0x6A => ')', 0x6D => '[', 0x6E => ']', 0x6F => '{', 0x70 => '}', 0x7B => '+', 0x7E => '×', 0x81 => '=',
                0x83 => '<', 0x84 => '>', 0x8C => '\'', 0x8D => '"', 0x90 => '$', 0x93 => '%', 0x94 => '#', 0x95 => '&', 0x96 => '*', 0x97 => '@',
                0x99 => '☆', 0x9A => '★', _ => '□',
            },
            _ => '□',
        });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn commands() -> &'static [&'static str] {
    &cdrom::COMMANDS
}

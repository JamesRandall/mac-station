//! macstation-cli: the console without a window.

use serde_json::{json, Value};
use station_core::session::{lone_command, Session};
use station_core::sio::BUTTONS;
use station_core::Stop;
use std::process::exit;

const HELP: &str = "\
macstation-cli: a PlayStation without a window.

  macstation-cli run [FILE] [options]     Run a disc image (cue, bin, chd, iso…) or program (exe, elf)
      --bios FILE           A 512K BIOS (OpenBIOS otherwise)
      --disc FILE           A disc to go with a program
      --seconds N           Emulated seconds to run (10)
      --press AT:BUTTON[+BUTTON][:FOR]   Hold buttons at a time, for so many seconds (0.1). Repeatable
      --screenshot FILE     Write the last frame, as a PPM
      --vram FILE           Write video memory, as a PPM
      --wav FILE            Write the sound
      --state FILE          Write a save state at the end
      --from FILE           Start from a save state
      --log ADDRESS=TEXT    A log point: prints TEXT, with its {expressions}, each time ADDRESS runs
      --slow-boot           Show the BIOS’s opening
      --quiet               Don’t print what the program prints
  macstation-cli info DISC                What’s on a disc
  macstation-cli files DISC [FOLDER]      List its files
  macstation-cli extract DISC FILE TO     Copy a file off it
  macstation-cli disassemble FILE [ADDRESS] [COUNT]   A program’s code, from its start
  macstation-cli bench FILE [SECONDS]     How fast it runs";

const OPENBIOS: &[u8] = include_bytes!("../../resources/openbios.bin");

fn fail<T>(e: impl std::fmt::Display) -> T {
    eprintln!("macstation-cli: {e}");
    exit(1)
}

fn ppm(path: &str, w: usize, h: usize, px: &[u32]) {
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    out.extend(px.iter().flat_map(|p| [*p as u8, (p >> 8) as u8, (p >> 16) as u8]));
    std::fs::write(path, out).unwrap_or_else(fail);
}

fn is_program(f: &str) -> bool {
    let l = f.to_lowercase();
    [".exe", ".elf", ".psexe", ".ps-exe"].iter().any(|e| l.ends_with(e))
}

fn command(s: &mut Session, name: &str, a: Value) -> Value {
    s.command(name, &a).unwrap_or_else(fail)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| a.get(i).map(|s| s.as_str()).unwrap_or_else(|| { println!("{HELP}"); exit(2) });
    let print = |v: Result<Value, String>| println!("{}", serde_json::to_string_pretty(&v.unwrap_or_else(fail)).unwrap());
    match arg(0) {
        "run" => run(&a[1..], None),
        "bench" => run(&a[1..2.min(a.len())], Some(a.get(2).and_then(|s| s.parse().ok()).unwrap_or(30.0))),
        "info" => print(lone_command("disc", &json!({"path": arg(1)}))),
        "files" => {
            let l = lone_command("disc_files", &json!({"path": arg(1), "directory": a.get(2)})).unwrap_or_else(fail);
            for f in l.as_array().unwrap() {
                let size = if f["folder"] == true { "folder".into() } else { f["size"].to_string() };
                println!("{size:>10}  {}", f["name"].as_str().unwrap());
            }
        }
        "extract" => print(lone_command("extract", &json!({"path": arg(1), "file": arg(2), "to": arg(3)}))),
        "disassemble" => {
            let mut s = Session::new(OPENBIOS).unwrap_or_else(fail);
            command(&mut s, "load_program", json!({"path": arg(1)}));
            while !s.console.booted && s.console.seconds() < 20.0 {
                s.run(1_000);
            }
            let at = a.get(2).map_or(json!("pc"), |x| json!(x));
            let n: u32 = a.get(3).and_then(|n| n.parse().ok()).unwrap_or(32);
            for l in command(&mut s, "disassemble", json!({"address": at, "count": n})).as_array().unwrap() {
                if let Some(n) = l["symbol"].as_str() {
                    println!("{n}:");
                }
                println!("  {:08X}  {:08X}  {}", l["address"].as_u64().unwrap(), l["op"].as_u64().unwrap(), l["text"].as_str().unwrap());
            }
        }
        "help" | "--help" | "-h" => println!("{HELP}"),
        c => fail(format!("There’s no “{c}” command. Try “macstation-cli help”.")),
    }
}

fn run(a: &[String], bench: Option<f64>) {
    let (mut file, mut disc, mut bios, mut seconds) = (None, None, None, bench.unwrap_or(10.0));
    let (mut shot, mut vram, mut wav, mut state, mut from) = (None, None, None, None, None);
    let (mut presses, mut logs) = (Vec::new(), Vec::new());
    let (mut quiet, mut slow) = (bench.is_some(), false);
    let mut it = a.iter();
    while let Some(x) = it.next() {
        let mut next = || it.next().cloned().unwrap_or_else(|| fail(format!("{x} needs something after it.")));
        match x.as_str() {
            "--bios" => bios = Some(next()),
            "--disc" => disc = Some(next()),
            "--seconds" => seconds = next().parse().unwrap_or_else(fail),
            "--screenshot" => shot = Some(next()),
            "--vram" => vram = Some(next()),
            "--wav" => wav = Some(next()),
            "--state" => state = Some(next()),
            "--from" => from = Some(next()),
            "--log" => logs.push(next()),
            "--slow-boot" => slow = true,
            "--quiet" => quiet = true,
            "--press" => {
                let p = next();
                let w: Vec<&str> = p.split(':').collect();
                let at: f64 = w[0].parse().unwrap_or_else(fail);
                let mut mask = 0u16;
                for b in w.get(1).copied().unwrap_or("").split('+') {
                    mask |= 1 << BUTTONS.iter().position(|x| *x == b).unwrap_or_else(|| fail(format!("“{b}” isn’t a button: {}", BUTTONS.join(", "))));
                }
                presses.push((at, at + w.get(2).map_or(0.1, |s| s.parse().unwrap_or_else(fail)), mask));
            }
            o if o.starts_with("--") => fail(format!("There’s no {o} option.")),
            f => file = Some(f.to_string()),
        }
    }
    let rom = bios.map_or(OPENBIOS.to_vec(), |b| std::fs::read(b).unwrap_or_else(fail));
    let mut s = Session::new(&rom).unwrap_or_else(fail);
    s.rewind.enabled = false;
    s.console.fast_boot = !slow;
    if let Some(f) = &file {
        if is_program(f) {
            command(&mut s, "load_program", json!({"path": f}));
        } else {
            disc = Some(f.clone());
        }
    }
    if let Some(d) = disc {
        command(&mut s, "insert_disc", json!({"path": d}));
    }
    if let Some(f) = from {
        s.load_state(&std::fs::read(f).unwrap_or_else(fail)).unwrap_or_else(fail);
    }
    for l in logs {
        let (at, text) = l.split_once('=').unwrap_or_else(|| fail("A log point is ADDRESS=TEXT."));
        command(&mut s, "add_breakpoint", json!({"address": at, "log": text}));
    }
    let end = s.console.seconds() + seconds;
    let start = std::time::Instant::now();
    let (mut sound, mut printed, mut logged) = (Vec::new(), 0, 0);
    while s.console.seconds() < end {
        let t = s.console.seconds();
        let held = presses.iter().filter(|p| t >= p.0 && t < p.1).fold(0, |m, p| m | p.2);
        s.input(0, 2, held, [128; 4]);
        if s.run(1_000_000) == Stop::Debugger {
            break;
        }
        if wav.is_some() { s.console.take_audio(&mut sound) } else { s.console.bus.spu.output.clear() }
        if !quiet {
            let t = command(&mut s, "tty", json!({"since": printed}));
            print!("{}", t["text"].as_str().unwrap());
            printed = t["total"].as_u64().unwrap();
        }
        let l = command(&mut s, "log", json!({"since": logged}));
        for l in l["lines"].as_array().unwrap() {
            println!("[{:.3}] {}", l["seconds"].as_f64().unwrap(), l["text"].as_str().unwrap());
        }
        logged = l["last"].as_u64().unwrap();
    }
    let took = start.elapsed().as_secs_f64();
    if bench.is_some() {
        println!("{seconds} seconds in {took:.2}: {:.1}x real time, {:.0} MIPS", seconds / took, s.console.cpu.instructions as f64 / took / 1e6);
    }
    if let Some(p) = shot {
        let f = &s.console.bus.gpu.frame;
        ppm(&p, f.width, f.height, &f.pixels);
    }
    if let Some(p) = vram {
        ppm(&p, 1024, 512, &s.console.bus.gpu.vram_picture());
    }
    if let Some(p) = wav {
        let n = sound.len() as u32 * 2;
        let mut w = b"RIFF".to_vec();
        w.extend((n + 36).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        w.extend(44100u32.to_le_bytes());
        w.extend(176400u32.to_le_bytes());
        w.extend(b"\x04\0\x10\0data");
        w.extend(n.to_le_bytes());
        w.extend(sound.iter().flat_map(|v| v.to_le_bytes()));
        std::fs::write(p, w).unwrap_or_else(fail);
    }
    if let Some(p) = state {
        std::fs::write(p, s.console.save_state()).unwrap_or_else(fail);
    }
}

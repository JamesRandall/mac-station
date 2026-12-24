//! Whole-machine tests, on OpenBIOS with a program assembled here.

use serde_json::{json, Value};
use station_core::session::Session;
use station_core::Stop;

fn bios() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../resources/openbios.bin")).unwrap()
}

/// A PS-X EXE of a program at 0x80010000.
fn exe(source: &str) -> Vec<u8> {
    struct Nothing;
    impl station_core::expr::Scope for Nothing {
        fn name(&self, _: &str) -> Option<i64> { None }
        fn read(&self, _: u32, _: u32) -> u32 { 0 }
    }
    let code: Vec<u8> = station_core::asm::assemble(source, 0x8001_0000, &Nothing).unwrap().0.into_iter().flat_map(|l| l.bytes).collect();
    let mut b = vec![0u8; 0x800];
    b[..8].copy_from_slice(b"PS-X EXE");
    b[0x10..0x14].copy_from_slice(&0x8001_0000u32.to_le_bytes());
    b[0x18..0x1C].copy_from_slice(&0x8001_0000u32.to_le_bytes());
    b[0x1C..0x20].copy_from_slice(&(code.len() as u32).to_le_bytes());
    b.extend(code);
    b
}

const PROGRAM: &str = "
main:   li s0, 0
        la s1, 0x80020000
loop:   jal add
        nop
        sw s0, 0(s1)
        lw t0, 0(s1)
        nop
        b loop
        nop
add:    addiu sp, sp, -24
        sw ra, 20(sp)
        jal leaf
        nop
        lw ra, 20(sp)
        addiu sp, sp, 24
        jr ra
        nop
leaf:   jr ra
        addiu s0, s0, 1
";

/// A session stopped at the program's first instruction.
fn started() -> Session {
    let mut s = Session::new(&bios()).unwrap();
    s.console.load_program(&exe(PROGRAM)).unwrap();
    for (n, a) in [("main", 0x8001_0000u32), ("loop", 0x8001_000C), ("add", 0x8001_0028), ("leaf", 0x8001_0048)] {
        s.command("add_symbol", &json!({"name": n, "address": a})).unwrap();
    }
    let b = s.command("add_breakpoint", &json!({"address": "main"})).unwrap();
    until_stopped(&mut s);
    s.command("delete_breakpoint", &json!({"id": b["id"]})).unwrap();
    s
}

fn until_stopped(s: &mut Session) -> Value {
    for _ in 0..600 {
        if s.run(600_000) == Stop::Debugger {
            return s.command("stop_reason", &Value::Null).unwrap();
        }
    }
    panic!("it never stopped, at {:08X}: {:?} sr {:X} mask {:X}", s.console.cpu.pc, s.debug.goal, s.console.cpu.sr, s.console.bus.irq.mask);
}

fn step(s: &mut Session, kind: &str) -> u32 {
    s.command("step", &json!({"kind": kind})).unwrap();
    until_stopped(s);
    s.console.cpu.pc
}

fn reg(s: &mut Session, e: &str) -> u64 {
    s.command("evaluate", &json!({"expression": e})).unwrap()["value"].as_u64().unwrap()
}

fn same(a: &[u8], b: &[u8]) {
    let differ: Vec<usize> = (0..a.len().max(b.len())).filter(|&i| a.get(i) != b.get(i)).collect();
    assert!(differ.is_empty(), "{} bytes differ, from {:?}", differ.len(), &differ[..differ.len().min(20)]);
}

#[test]
fn stepping() {
    let mut s = started();
    assert_eq!(s.console.cpu.pc, 0x8001_0000);
    s.command("step", &json!({"kind": "to", "address": "loop"})).unwrap();
    until_stopped(&mut s);
    assert_eq!(step(&mut s, "over"), 0x8001_0014);
    assert_eq!(reg(&mut s, "s0"), 1);
    // Back past the whole call, one instruction at a time.
    s.command("back", &json!({"count": 12})).unwrap();
    assert_eq!(s.console.cpu.pc, 0x8001_000C);
    assert_eq!(reg(&mut s, "s0"), 0);
    // Into the call and the call it makes, and out of both.
    for _ in 0..2 {
        step(&mut s, "into");
    }
    assert_eq!(s.console.cpu.pc, 0x8001_0028);
    s.command("step", &json!({"kind": "to", "address": "leaf"})).unwrap();
    until_stopped(&mut s);
    let stack = s.command("call_stack", &Value::Null).unwrap();
    let names: Vec<&str> = stack.as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["leaf", "add+0x8", "loop"]);
    assert_eq!(step(&mut s, "out"), 0x8001_0038);
    assert_eq!(step(&mut s, "out"), 0x8001_0014);
    s.command("set_register", &json!({"name": "sr", "value": 0x401})).unwrap();
    s.console.bus.irq.mask = 1;
    for k in ["frame", "scanline", "interrupt"] {
        step(&mut s, k);
    }
}

#[test]
fn breakpoints() {
    let mut s = started();
    // Conditions, counts, and going on from one.
    let b = s.command("add_breakpoint", &json!({"address": "leaf", "condition": "s0 == 5"})).unwrap();
    until_stopped(&mut s);
    assert_eq!((s.console.cpu.pc, reg(&mut s, "s0")), (0x8001_0048, 5));
    s.command("update_breakpoint", &json!({"id": b["id"], "condition": "", "ignore": 3, "hits": 0})).unwrap();
    until_stopped(&mut s);
    assert_eq!(reg(&mut s, "s0"), 9);
    // Backwards to the time before.
    let r = s.command("reverse_continue", &Value::Null).unwrap();
    assert_eq!((r["pc"].as_u64(), reg(&mut s, "s0")), (Some(0x8001_0048), 8));
    s.command("delete_breakpoint", &json!({"all": true})).unwrap();
    // Watching memory: before the store.
    s.command("add_breakpoint", &json!({"kind": "write", "address": 0x8002_0000u32, "condition": "s0 > 20"})).unwrap();
    let r = until_stopped(&mut s);
    assert!(r["text"].as_str().unwrap().contains("About to write 0x00000015"), "{r}");
    assert_eq!(reg(&mut s, "[80020000]"), 20);
    s.command("delete_breakpoint", &json!({"all": true})).unwrap();
    // A log point never stops.
    s.command("add_breakpoint", &json!({"address": "leaf", "log": "s0 is {s0}", "condition": "s0 < 25"})).unwrap();
    s.command("add_breakpoint", &json!({"address": "leaf", "condition": "s0 == 30"})).unwrap();
    until_stopped(&mut s);
    let l = s.command("log", &Value::Null).unwrap();
    let texts: Vec<&str> = l["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["s0 is 21", "s0 is 22", "s0 is 23", "s0 is 24"]);
    for bad in [json!({"address": "leaf", "condition": "s0 =="}), json!({"address": 0x1F80_1810}), json!({"kind": "wat", "address": 0})] {
        assert!(s.command("add_breakpoint", &bad).is_err(), "{bad}");
    }
}

#[test]
fn watching_changes_nothing() {
    let mut plain = started();
    let mut watched = started();
    watched.command("add_breakpoint", &json!({"address": "leaf", "log": "{s0}"})).unwrap();
    watched.command("trace", &json!({"on": true})).unwrap();
    watched.command("profile", &json!({"on": true})).unwrap();
    for s in [&mut plain, &mut watched] {
        for _ in 0..30 {
            s.run(10_000_000);
        }
    }
    assert!(plain.console.save_state() == watched.console.save_state());
    let p = watched.command("profile", &Value::Null).unwrap();
    assert!(p["functions"][0]["name"].is_string());
}

#[test]
fn states_and_rewind_are_exact() {
    let mut s = started();
    for _ in 0..40 {
        s.run(10_000_000);
    }
    let (at, there) = (s.console.bus.now, s.console.save_state());
    s.command("keep", &json!({"name": "a"})).unwrap();
    s.run(10_000_000);
    for i in 0..60u16 {
        s.input(0, 2, 1 << (i % 16), [i as u8; 4]);
        s.run(10_000_000);
    }
    let (end, later) = (s.console.bus.now, s.console.save_state());
    // Back, forward again through the inputs, and the same by way of a saved state.
    s.command("go_to", &json!({"at": at})).unwrap();
    same(&s.console.save_state(), &there);
    s.command("go_to", &json!({"at": end})).unwrap();
    assert!(s.console.save_state() == later);
    s.command("restore", &json!({"name": "a"})).unwrap();
    assert!(s.console.save_state() == there);
    // A damaged state is refused, and changes nothing.
    assert!(s.load_state(&there[..there.len() - 5]).is_err());
    let mut bad = there.clone();
    bad[9] ^= 1;
    assert!(s.load_state(&bad).is_err());
    assert!(s.console.save_state() == there);
}

#[test]
fn patching() {
    let mut s = started();
    let r = s.command("assemble", &json!({"address": "leaf + 4", "source": "addiu s0, s0, 100", "write": true})).unwrap();
    assert_eq!(r["bytes"], 4);
    s.command("step", &json!({"kind": "to", "address": "loop"})).unwrap();
    until_stopped(&mut s);
    step(&mut s, "over");
    assert_eq!(reg(&mut s, "s0"), 100);
    s.command("poke", &json!({"address": "80020000", "value": "s0 * 2"})).unwrap();
    let f = s.command("search", &json!({"value": 200})).unwrap();
    assert!(f["addresses"].as_array().unwrap().contains(&json!(0x8002_0000u32)));
    let d = s.command("disassemble", &json!({"address": "leaf", "count": 2})).unwrap();
    assert_eq!((&d[0]["symbol"], &d[1]["text"]), (&json!("leaf"), &json!("addiu   s0, s0, 0x64")));
}

#[test]
fn memory_cards() {
    let mut s = started();
    assert!(!s.insert_card(0, vec![0; 100]));
    assert!(s.insert_card(0, station_core::sio::Card::formatted()));
    let c = s.command("card", &json!({"slot": 1})).unwrap();
    assert_eq!((&c["formatted"], &c["free"]), (&json!(true), &json!(15)));
}

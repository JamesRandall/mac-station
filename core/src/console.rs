//! The whole machine.

use crate::bus::{Bus, BIOS_SIZE, CPU_HZ, NEVER, RAM_SIZE};
use crate::cpu::Cpu;
use crate::disc::Disc;
use crate::exe::Program;
use crate::state::{State, Sync};
use std::path::Path;
use std::sync::Arc;

/// Why the machine stopped running.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop {
    /// It ran as long as it was asked to.
    Done,
    /// A frame finished, and it was asked to stop at one.
    Frame,
    /// The debugger stopped it.
    Debugger,
}

pub struct Console {
    pub cpu: Cpu,
    pub bus: Bus,
    /// Go straight to the disc, without the BIOS's opening.
    pub fast_boot: bool,
    /// The BIOS has got as far as its shell.
    pub booted: bool,
    /// A program to start instead of the shell.
    pub program: Option<Arc<Program>>,
    /// What programs have printed (the debug TTY).
    pub tty: Vec<u8>,
    pub tty_total: u64,
}

const MAGIC: &[u8; 8] = b"MACSTN\0\x01";

impl Console {
    pub fn new(bios: &[u8]) -> Result<Console, String> {
        if bios.len() != BIOS_SIZE {
            return Err("A PlayStation BIOS is 512K, and this file isn't.".into());
        }
        let mut c = Console {
            cpu: Cpu::default(), bus: Bus::default(), fast_boot: true, booted: false, program: None, tty: Vec::new(),
            tty_total: 0,
        };
        c.bus.bios.copy_from_slice(bios);
        c.bus.cdrom.region = c.bios_region();
        c.bus.cdrom.set_disc(None, None);
        c.bus.reschedule();
        Ok(c)
    }

    /// The BIOS's version line, or what's known of it.
    pub fn bios_name(&self) -> String {
        bios_name(&self.bus.bios[..])
    }

    fn bios_region(&self) -> u8 {
        let name = self.bios_name();
        match name.split_whitespace().last() {
            Some("E") => b'E',
            Some("J") => b'I',
            _ => b'A',
        }
    }

    /// Off and on again. The disc, cards and controllers stay.
    pub fn power_cycle(&mut self) {
        let mut bus = Bus::default();
        bus.bios = std::mem::replace(&mut self.bus.bios, Box::new([0; BIOS_SIZE]));
        bus.cdrom.disc = self.bus.cdrom.disc.take();
        bus.cdrom.speed = self.bus.cdrom.speed;
        bus.cdrom.region = self.bus.cdrom.region;
        std::mem::swap(&mut bus.sio.cards, &mut self.bus.sio.cards);
        for (new, old) in bus.sio.pads.iter_mut().zip(&self.bus.sio.pads) {
            new.kind = old.kind;
            new.buttons = old.buttons;
            new.sticks = old.sticks;
        }
        bus.reschedule();
        self.bus = bus;
        self.cpu = Cpu::default();
        self.booted = false;
        self.program = None;
        self.tty.clear();
    }

    /// The Reset button: RAM keeps what it had, until the BIOS clears it.
    pub fn reset(&mut self) {
        let ram = std::mem::replace(&mut self.bus.ram, Box::new([0; RAM_SIZE]));
        self.power_cycle();
        self.bus.ram = ram;
    }

    pub fn insert_disc(&mut self, disc: Option<Arc<Disc>>) {
        let now = (self.bus.now > 0).then_some(self.bus.now);
        self.bus.cdrom.set_disc(disc, now);
        self.bus.reschedule();
    }

    pub fn disc(&self) -> Option<&Arc<Disc>> {
        self.bus.cdrom.disc.as_ref()
    }

    /// Restarts into a program: a PS-X EXE or ELF file's bytes.
    pub fn load_program(&mut self, bytes: &[u8]) -> Result<(), String> {
        let p = Program::parse(bytes)?;
        self.power_cycle();
        self.program = Some(Arc::new(p));
        Ok(())
    }

    pub fn load_program_file(&mut self, path: &Path) -> Result<(), String> {
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        self.load_program(&b)
    }

    pub fn seconds(&self) -> f64 {
        self.bus.now as f64 / CPU_HZ as f64
    }

    // MARK: Running

    /// Runs until `target` (in CPU cycles since power on), or a frame finishes if `frame` says to stop there.
    pub fn run(&mut self, target: u64, frame: bool) -> Stop {
        while self.bus.now < target {
            self.catch_up();
            if self.bus.gpu.frame_ready {
                self.bus.gpu.frame_ready = false;
                if frame {
                    return Stop::Frame;
                }
            }
            while self.bus.now < self.bus.next_event && self.bus.now < target {
                if self.cpu.pc & 0xFF0F == 0 {
                    self.hook();
                }
                self.cpu.step(&mut self.bus);
            }
        }
        Stop::Done
    }

    /// Runs any events that are due. Done whenever the machine stops, so
    /// that what's done to it then always comes after them, replayed or not.
    #[inline]
    pub fn catch_up(&mut self) {
        if self.bus.now >= self.bus.next_event {
            self.bus.run_events();
        }
    }

    /// One instruction, and any events that are due before it.
    #[inline]
    pub fn step(&mut self) {
        self.catch_up();
        if self.cpu.pc & 0xFF0F == 0 {
            self.hook();
        }
        self.cpu.step(&mut self.bus);
    }

    pub fn run_frame(&mut self) -> Stop {
        // (Bounded, in case the display's set up never to blank.)
        self.run(self.bus.now + CPU_HZ / 10, true)
    }

    /// Places where the BIOS does something the host can help with, or listen to.
    #[inline(never)]
    pub(crate) fn hook(&mut self) {
        match self.cpu.pc & 0x1FFF_FFFF {
            0xA0 | 0xB0 => {
                let (table, call) = (self.cpu.pc & 0xF0, self.cpu.visible_reg(9) & 0xFF);
                let a0 = self.cpu.visible_reg(4);
                match (table, call) {
                    (0xA0, 0x3C) | (0xB0, 0x3D) => self.print(&[a0 as u8]),
                    (0xA0, 0x3E) | (0xB0, 0x3F) => {
                        let s = if a0 == 0 { "<NULL>".into() } else { self.bus.cstring(a0, 1024) };
                        self.print(s.as_bytes());
                    }
                    _ => {}
                }
            }
            0x3_0000 if !self.booted => {
                // The shell's about to start: the kernel's ready.
                self.booted = true;
                // (It's kept: going back to before now brings it here again.)
                if let Some(p) = self.program.clone() {
                    for (at, data) in &p.segments {
                        for (i, b) in data.iter().enumerate() {
                            self.bus.poke8(at.wrapping_add(i as u32), *b);
                        }
                    }
                    self.cpu.jump(p.pc);
                    self.cpu.flush_icache();
                    if p.gp != 0 {
                        self.cpu.regs[28] = p.gp;
                    }
                    let sp = if p.sp != 0 { p.sp } else { 0x801F_FFF0 };
                    self.cpu.regs[29] = sp;
                    self.cpu.regs[30] = sp;
                    self.cpu.regs[4] = 1;
                    self.cpu.regs[5] = 0;
                } else if self.fast_boot && self.bus.cdrom.disc.is_some() {
                    self.cpu.settle();
                    let ra = self.cpu.regs[31];
                    self.cpu.jump(ra);
                }
            }
            _ => {}
        }
    }

    fn print(&mut self, b: &[u8]) {
        self.tty.extend_from_slice(b);
        self.tty_total += b.len() as u64;
        if self.tty.len() > 1 << 18 {
            self.tty.drain(..1 << 17);
        }
    }

    // MARK: Save states

    fn sync(&mut self, s: &mut State) {
        self.cpu.sync(s);
        self.bus.sync(s);
        self.booted.sync(s);
    }

    /// Everything but the BIOS, the disc and a program still waiting to load.
    pub fn save_state(&mut self) -> Vec<u8> {
        let mut s = State::saver();
        s.bytes(&mut MAGIC.clone());
        self.bios_check().sync(&mut s);
        self.sync(&mut s);
        s.finish()
    }

    fn bios_check(&self) -> u32 {
        self.bus.bios.iter().fold(0x811C_9DC5u32, |h, b| (h ^ *b as u32).wrapping_mul(0x0100_0193))
    }

    /// Goes back to a saved state. If it can't, the machine's as it was.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        let mut magic = [0u8; 8];
        let mut check = 0u32;
        let mut s = State::loader(data);
        s.bytes(&mut magic);
        check.sync(&mut s);
        if &magic != MAGIC {
            return Err(if magic[..6] == MAGIC[..6] {
                "This state is from a different version of MacStation.".into()
            } else {
                "This isn't a MacStation state.".into()
            });
        }
        if check != self.bios_check() {
            return Err("This state was saved with a different BIOS.".into());
        }
        let before = self.save_state();
        self.sync(&mut s);
        if !s.complete() {
            let mut b = State::loader(&before[12..]);
            self.sync(&mut b);
            return Err("This state is damaged.".into());
        }
        Ok(())
    }

    /// Takes the sound made since last time.
    pub fn take_audio(&mut self, into: &mut Vec<i16>) {
        into.append(&mut self.bus.spu.output);
    }

    /// Nothing's scheduled that shouldn't be (for tests).
    pub fn is_sane(&self) -> bool {
        self.bus.next_event != NEVER
    }
}

pub fn bios_name(b: &[u8]) -> String {
    let find = |needle: &[u8]| b.windows(needle.len()).position(|w| w == needle);
    let text = |at: usize| {
        let s: Vec<u8> = b[at..].iter().copied().take(80).take_while(|c| (32..127).contains(c)).collect();
        String::from_utf8_lossy(&s).trim().to_string()
    };
    if find(b"OpenBIOS").is_some() {
        return "OpenBIOS".into();
    }
    match find(b"System ROM Version") {
        Some(at) => text(at).replace("System ROM Version", "PlayStation BIOS"),
        None => match find(b"Kernel") {
            Some(_) => "PlayStation BIOS".into(),
            None => "Unknown BIOS".into(),
        },
    }
}

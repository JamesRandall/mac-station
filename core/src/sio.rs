//! The controller and memory card port.

use crate::bus::{Irq, IrqController, NEVER};
use crate::state::{State, Sync};
use crate::sync_fields;

/// Bits of `Pad::buttons`, as the controller sends them (but 1 is pressed).
pub const BUTTONS: [&str; 16] = [
    "select", "l3", "r3", "start", "up", "right", "down", "left", "l2", "r2", "l1", "r1", "triangle", "circle", "cross",
    "square",
];

#[derive(Clone, Copy, PartialEq, Default, Debug)]
#[repr(u8)]
pub enum PadKind {
    Unplugged = 0,
    Digital = 1,
    #[default]
    DualShock = 2,
}

#[derive(Clone)]
pub struct Pad {
    pub kind: u8,
    pub buttons: u16,
    /// Right X, right Y, left X, left Y.
    pub sticks: [u8; 4],
    /// The analogue light.
    pub analog: bool,
    pub analog_locked: bool,
    config: bool,
    rumble_map: [u8; 6],
    /// The small motor (on or off) and the large one's speed.
    pub rumble: [u8; 2],
}
sync_fields!(Pad { kind, buttons, sticks, analog, analog_locked, config, rumble_map, rumble });

impl Default for Pad {
    fn default() -> Self {
        Pad {
            kind: PadKind::Unplugged as u8, buttons: 0, sticks: [0x80; 4], analog: false, analog_locked: false,
            config: false, rumble_map: [0xFF; 6], rumble: [0; 2],
        }
    }
}

impl Pad {
    fn id(&self) -> u8 {
        if self.config {
            0xF3
        } else if self.kind == PadKind::DualShock as u8 && self.analog {
            0x73
        } else {
            0x41
        }
    }

    /// What it answers to the byte `n` of a command, and whether there's more to come.
    fn reply(&mut self, n: usize, sent: u8, history: &[u8]) -> (u8, bool) {
        if n == 0 {
            return (0xFF, self.kind != PadKind::Unplugged as u8);
        }
        let command = history.get(1).copied().unwrap_or(sent);
        if n == 1 {
            let known = sent == 0x42 || self.kind == 2 && (sent == 0x43 || self.config && (0x40..=0x4F).contains(&sent));
            return (self.id(), known);
        }
        if n == 2 {
            return (0x5A, true);
        }
        let last = if self.id() == 0x41 { 4 } else { 8 };
        let i = n - 3;
        let digital = self.kind == 1;
        let buttons = !(if digital || self.id() == 0x41 { self.buttons & !6 } else { self.buttons });
        let option = history.get(3).copied().unwrap_or(sent);
        let out = match command {
            0x42 => {
                if self.kind == 2 {
                    for (motor, wanted) in [(0, 0x00), (1, 0x01)] {
                        if i < 6 && self.rumble_map[i] == wanted {
                            self.rumble[motor] = if motor == 0 { (sent & 1) * 255 } else { sent };
                        }
                    }
                }
                self.input(i, buttons)
            }
            0x43 => {
                let out = if self.config { 0 } else { self.input(i, buttons) };
                if n == last {
                    self.config = option == 1;
                }
                return (out, n < last);
            }
            0x44 => {
                if i == 0 && sent < 2 {
                    self.analog = sent == 1;
                }
                if i == 1 {
                    self.analog_locked = sent & 3 == 3;
                }
                0
            }
            0x45 => [1, 2, self.analog as u8, 2, 1, 0][i.min(5)],
            0x46 if option == 0 => [0, 0, 1, 2, 0, 0x0A][i.min(5)],
            0x46 if option == 1 => [0, 0, 1, 1, 1, 0x14][i.min(5)],
            0x47 => [0, 0, 2, 0, 1, 0][i.min(5)],
            0x4C if option == 0 => [0, 0, 0, 4, 0, 0][i.min(5)],
            0x4C if option == 1 => [0, 0, 0, 7, 0, 0][i.min(5)],
            0x4D => std::mem::replace(&mut self.rumble_map[i.min(5)], sent),
            _ => 0,
        };
        (out, n < last)
    }

    fn input(&self, i: usize, buttons: u16) -> u8 {
        match i {
            0 => buttons as u8,
            1 => (buttons >> 8) as u8,
            _ => self.sticks[(i - 2).min(3)],
        }
    }
}

pub const CARD_SIZE: usize = 128 << 10;

/// A memory card: 128K, in 128-byte sectors.
#[derive(Clone, Default)]
pub struct Card {
    /// Empty when there's no card.
    pub data: Vec<u8>,
    flag: u8,
    sector: u16,
    checksum: u8,
    bad: u8,
    buffer: Vec<u8>,
    /// Goes up with each sector written, so the host knows to save it.
    pub writes: u64,
}

impl Sync for Card {
    fn sync(&mut self, s: &mut State) {
        s.vec(&mut self.data, CARD_SIZE);
        self.flag.sync(s);
        self.sector.sync(s);
        self.checksum.sync(s);
        self.bad.sync(s);
        s.vec(&mut self.buffer, 256);
        self.writes.sync(s);
        if s.loading() && !self.data.is_empty() && self.data.len() != CARD_SIZE {
            s.fail();
        }
    }
}

impl Card {
    /// A card the BIOS will take as formatted.
    pub fn formatted() -> Vec<u8> {
        let mut d = vec![0u8; CARD_SIZE];
        let mut seal = |frame: usize, bytes: &[(usize, u8)]| {
            let f = &mut d[frame * 128..][..128];
            for &(at, v) in bytes {
                f[at] = v;
            }
            f[127] = f[..127].iter().fold(0, |a, b| a ^ b);
        };
        seal(0, &[(0, b'M'), (1, b'C')]);
        for i in 1..16 {
            seal(i, &[(0, 0xA0), (8, 0xFF), (9, 0xFF)]);
        }
        for i in 16..36 {
            seal(i, &[(0, 0xFF), (1, 0xFF), (2, 0xFF), (3, 0xFF), (8, 0xFF), (9, 0xFF)]);
        }
        seal(63, &[(0, b'M'), (1, b'C')]);
        d
    }

    pub fn insert(&mut self, data: Vec<u8>) {
        self.data = data;
        self.flag = 8; // New: not written to since it went in.
    }

    fn reply(&mut self, n: usize, sent: u8, history: &[u8]) -> (u8, bool) {
        if self.data.len() != CARD_SIZE {
            return (0xFF, false);
        }
        let before = if n > 0 { history[n - 1] } else { 0 };
        let command = history.get(1).copied().unwrap_or(sent);
        match (n, command) {
            (0, _) => return (0xFF, true),
            (1, _) => return (self.flag, matches!(sent, 0x52 | 0x53 | 0x57)),
            (2, _) => return (0x5A, true),
            (3, _) => return (0x5D, true),
            _ => {}
        }
        let at = |s: u16| (s as usize & 0x3FF) * 128;
        match command {
            0x52 => match n {
                4 => {
                    self.sector = (sent as u16) << 8;
                    (0, true)
                }
                5 => {
                    self.sector |= sent as u16;
                    if self.sector > 0x3FF {
                        self.sector = 0xFFFF;
                    }
                    (before, true)
                }
                6 => (0x5C, true),
                7 => (0x5D, true),
                8 => (self.sector.to_be_bytes()[0], true),
                9 => {
                    let [hi, lo] = self.sector.to_be_bytes();
                    self.checksum = hi ^ lo;
                    (lo, self.sector != 0xFFFF)
                }
                10..=137 => {
                    let b = self.data[at(self.sector) + n - 10];
                    self.checksum ^= b;
                    (b, true)
                }
                138 => (self.checksum, true),
                _ => (0x47, false),
            },
            0x57 => match n {
                4 => {
                    self.sector = (sent as u16) << 8;
                    self.checksum = sent;
                    self.buffer.clear();
                    (0, true)
                }
                5 => {
                    self.sector |= sent as u16;
                    self.checksum ^= sent;
                    (before, true)
                }
                6..=133 => {
                    self.buffer.push(sent);
                    self.checksum ^= sent;
                    (before, true)
                }
                134 => {
                    self.bad = (sent != self.checksum) as u8;
                    (before, true)
                }
                135 => (0x5C, true),
                136 => (0x5D, true),
                _ => {
                    if self.sector > 0x3FF {
                        return (0xFF, false);
                    }
                    if self.bad != 0 || self.buffer.len() != 128 {
                        return (0x4E, false);
                    }
                    let a = at(self.sector);
                    self.data[a..a + 128].copy_from_slice(&self.buffer);
                    self.flag &= !8;
                    self.writes += 1;
                    (0x47, false)
                }
            },
            0x53 => ([0x5C, 0x5D, 0x04, 0x00, 0x00, 0x80][(n - 4).min(5)], n < 9),
            _ => (0xFF, false),
        }
    }
}

pub struct Sio {
    pub pads: [Pad; 2],
    pub cards: [Card; 2],
    mode: u16,
    control: u16,
    baud: u16,
    rx: Option<u8>,
    /// The byte on its way out.
    tx: Option<u8>,
    /// Waiting for the acknowledgement (true), or for the byte to go.
    acking: bool,
    ack: bool,
    irq: bool,
    /// What's been sent since the port was selected; the first says who to.
    history: Vec<u8>,
    ignored: bool,
    pub next_event: u64,
    link: [u16; 8],
    /// Times the pads have been read, so scripts can press buttons for whole polls.
    pub polls: u64,
}

impl Default for Sio {
    fn default() -> Self {
        let mut pads: [Pad; 2] = Default::default();
        pads[0].kind = PadKind::DualShock as u8;
        Sio {
            pads, cards: Default::default(), mode: 0, control: 0, baud: 0x88, rx: None, tx: None, acking: false,
            ack: false, irq: false, history: Vec::new(), ignored: false, next_event: NEVER, link: [0; 8], polls: 0,
        }
    }
}

impl Sync for Sio {
    fn sync(&mut self, s: &mut State) {
        self.pads.sync(s);
        self.cards.sync(s);
        self.mode.sync(s);
        self.control.sync(s);
        self.baud.sync(s);
        self.rx.sync(s);
        self.tx.sync(s);
        self.acking.sync(s);
        self.ack.sync(s);
        self.irq.sync(s);
        s.vec(&mut self.history, 4096);
        self.ignored.sync(s);
        self.next_event.sync(s);
        self.link.sync(s);
        self.polls.sync(s);
    }
}

impl Sio {
    pub fn read(&mut self, p: u32, _bytes: u32, _now: u64) -> u32 {
        match p & 0x1E {
            0x00 => self.rx.take().unwrap_or(0xFF) as u32,
            0x04 => {
                let sending = self.tx.is_some() && !self.acking;
                // (Really a brief pulse: here, seen once.)
                let pulse = std::mem::take(&mut self.ack);
                1 | (self.rx.is_some() as u32) << 1 | (!sending as u32) << 2 | (pulse as u32) << 7 | (self.irq as u32) << 9
            }
            0x08 => self.mode as u32,
            0x0A => self.control as u32,
            0x0E => self.baud as u32,
            0x14 => 5, // (The serial port: ready, and nobody there.)
            a @ 0x10..=0x1E => self.link[(a as usize - 0x10) / 2] as u32,
            _ => 0,
        }
    }

    pub fn write(&mut self, p: u32, v: u32, now: u64, _irq: &mut IrqController) {
        match p & 0x1E {
            0x00 => {
                self.tx = Some(v as u8);
                self.acking = false;
                self.ack = false;
                if self.control & 3 != 0 {
                    self.next_event = now + self.baud.max(1) as u64 * 8;
                }
            }
            0x08 => self.mode = v as u16 & 0x3F,
            0x0A => {
                let v = v as u16;
                if v & 0x40 != 0 {
                    self.control = 0;
                    self.mode = 0;
                    self.irq = false;
                    self.rx = None;
                    self.tx = None;
                    self.history.clear();
                    self.next_event = NEVER;
                    return;
                }
                if v & 0x10 != 0 {
                    self.irq = false;
                }
                // Letting go of the select line, or choosing the other port, ends the conversation.
                if v & 2 == 0 || (v ^ self.control) & 0x2000 != 0 {
                    self.history.clear();
                    self.ignored = false;
                    self.ack = false;
                    if self.acking {
                        self.acking = false;
                        self.next_event = NEVER;
                    }
                }
                self.control = v & !0x50;
                if self.tx.is_some() && !self.acking && self.next_event == NEVER && v & 3 != 0 {
                    self.next_event = now + self.baud.max(1) as u64 * 8;
                }
            }
            0x0E => self.baud = v as u16,
            a @ 0x10..=0x1E => self.link[(a as usize - 0x10) / 2] = v as u16,
            _ => {}
        }
    }

    pub fn run(&mut self, now: u64, irq: &mut IrqController) {
        self.next_event = NEVER;
        if self.acking {
            self.acking = false;
            self.ack = true;
            if self.control & 0x1000 != 0 {
                self.irq = true;
                irq.raise(Irq::Pad);
            }
            return;
        }
        let Some(sent) = self.tx.take() else { return };
        let (mut reply, mut ack) = (0xFF, false);
        let mut wait = 0;
        if self.control & 2 != 0 && !self.ignored {
            let port = (self.control >> 13 & 1) as usize;
            let n = self.history.len();
            let who = *self.history.first().unwrap_or(&sent);
            (reply, ack) = match who {
                0x01 => {
                    wait = 338;
                    self.pads[port].reply(n, sent, &self.history)
                }
                0x81 => {
                    wait = 170;
                    self.cards[port].reply(n, sent, &self.history)
                }
                _ => (0xFF, false),
            };
            if n == 1 && who == 1 {
                self.polls += 1;
            }
            self.history.push(sent);
            self.ignored = !ack;
        }
        self.rx = Some(reply);
        if ack {
            self.acking = true;
            self.next_event = now + wait;
        }
    }
}

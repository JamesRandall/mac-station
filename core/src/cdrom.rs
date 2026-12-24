//! The CD-ROM drive and its controller, with CD audio and XA-ADPCM.

use crate::bus::{Irq, IrqController, CPU_HZ, NEVER};
use crate::disc::{bcd, msf, unbcd, Disc, Sector, SECTOR};
use crate::state::{State, Sync};
use crate::sync_fields;
use std::collections::VecDeque;
use std::sync::Arc;

/// An interrupt and the bytes that come with it.
#[derive(Clone, Default)]
struct Response {
    int: u8,
    data: Vec<u8>,
}
impl Sync for Response {
    fn sync(&mut self, s: &mut State) {
        self.int.sync(s);
        s.vec(&mut self.data, 16);
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
#[repr(u8)]
enum Drive {
    #[default]
    Idle,
    /// Seeking, and then as `after` says.
    Seeking,
    Reading,
    Playing,
}

#[derive(Clone, Copy, Default)]
struct Xa {
    old: [[i32; 2]; 2],
    /// The last few samples before resampling, for each side.
    tail: [[i16; 4]; 2],
    phase: u32,
}
sync_fields!(Xa { old, tail, phase });

pub struct CdRom {
    pub disc: Option<Arc<Disc>>,
    index: u8,
    enable: u8,
    flag: u8,
    params: Vec<u8>,
    result: Vec<u8>,
    result_at: usize,
    data: Vec<u8>,
    data_at: usize,
    want_data: bool,
    command: Option<u8>,
    command_at: u64,
    /// A command's second answer.
    second: Option<Response>,
    second_at: u64,
    queue: VecDeque<Response>,
    deliver_at: u64,
    drive: u8,
    after: u8,
    drive_at: u64,
    /// A seek command waiting to say it's done, and whether it was to data.
    seek_answers: bool,
    seek_logical: bool,
    motor: bool,
    shell: bool,
    id_error: bool,
    mode: u8,
    filter: [u8; 2],
    setloc: i32,
    setloc_pending: bool,
    pub position: i32,
    sector: Vec<u8>,
    header: [u8; 8],
    header_valid: bool,
    subq: [u8; 10],
    play_track: u8,
    muted: bool,
    adp_muted: bool,
    volume: [u8; 4],
    volume_next: [u8; 4],
    audio: VecDeque<u32>,
    xa: Xa,
    /// When a disc being swapped goes in.
    close_at: u64,
    /// Reads this many times faster than the real drive (1 is real).
    pub speed: u32,
    pub region: u8,
    pub sectors_read: u64,
}

impl Default for CdRom {
    fn default() -> Self {
        CdRom {
            disc: None, index: 0, enable: 0, flag: 0, params: vec![], result: vec![], result_at: 0, data: vec![], data_at: 0,
            want_data: false, command: None, command_at: NEVER, second: None, second_at: NEVER, queue: VecDeque::new(),
            deliver_at: NEVER, drive: 0, after: 0, drive_at: NEVER, seek_answers: false, seek_logical: false, motor: true,
            shell: false, id_error: false, mode: 0x20, filter: [0; 2], setloc: 0, setloc_pending: false, position: 0,
            sector: vec![0; SECTOR], header: [0; 8], header_valid: false, subq: [0; 10], play_track: 0, muted: false,
            adp_muted: false, volume: [0x80, 0, 0x80, 0], volume_next: [0x80, 0, 0x80, 0], audio: VecDeque::new(),
            xa: Default::default(), close_at: NEVER, speed: 1, region: b'A', sectors_read: 0,
        }
    }
}

impl Sync for CdRom {
    fn sync(&mut self, s: &mut State) {
        // (The disc itself is the host's to put back.)
        self.index.sync(s);
        self.enable.sync(s);
        self.flag.sync(s);
        s.vec(&mut self.params, 16);
        s.vec(&mut self.result, 16);
        self.result_at.sync(s);
        s.vec(&mut self.data, SECTOR);
        self.data_at.sync(s);
        self.want_data.sync(s);
        self.command.sync(s);
        self.command_at.sync(s);
        self.second.sync(s);
        self.second_at.sync(s);
        s.deque(&mut self.queue, 64);
        self.deliver_at.sync(s);
        self.drive.sync(s);
        self.after.sync(s);
        self.drive_at.sync(s);
        self.seek_answers.sync(s);
        self.seek_logical.sync(s);
        self.motor.sync(s);
        self.shell.sync(s);
        self.id_error.sync(s);
        self.mode.sync(s);
        self.filter.sync(s);
        self.setloc.sync(s);
        self.setloc_pending.sync(s);
        self.position.sync(s);
        s.vec(&mut self.sector, SECTOR);
        self.header.sync(s);
        self.header_valid.sync(s);
        self.subq.sync(s);
        self.play_track.sync(s);
        self.muted.sync(s);
        self.adp_muted.sync(s);
        self.volume.sync(s);
        self.volume_next.sync(s);
        s.deque(&mut self.audio, 1 << 17);
        self.xa.sync(s);
        self.close_at.sync(s);
        self.speed.sync(s);
        self.region.sync(s);
        self.sectors_read.sync(s);
        if s.loading() && self.sector.len() != SECTOR {
            s.fail();
            self.sector.resize(SECTOR, 0);
        }
    }
}

pub const COMMANDS: [&str; 32] = [
    "Sync", "Nop", "Setloc", "Play", "Forward", "Backward", "ReadN", "MotorOn", "Stop", "Pause", "Init", "Mute", "Demute",
    "Setfilter", "Setmode", "Getparam", "GetlocL", "GetlocP", "SetSession", "GetTN", "GetTD", "SeekL", "SeekP", "?", "?",
    "Test", "GetID", "ReadS", "Reset", "GetQ", "ReadTOC", "VideoCD",
];

impl CdRom {
    pub fn next_event(&self) -> u64 {
        self.command_at.min(self.second_at).min(self.deliver_at).min(self.drive_at).min(self.close_at)
    }

    pub fn state_name(&self) -> &'static str {
        match self.drive {
            1 => "Seeking",
            2 => "Reading",
            3 => "Playing",
            _ if self.shell => "Open",
            _ if self.disc.is_none() => "Empty",
            _ => "Idle",
        }
    }
    pub fn busy(&self) -> bool {
        self.drive != Drive::Idle as u8
    }
    pub fn mode(&self) -> u8 {
        self.mode
    }

    /// Changes the disc, by way of an open lid if the machine's running.
    pub fn set_disc(&mut self, disc: Option<Arc<Disc>>, now: Option<u64>) {
        self.disc = disc;
        if let Some(now) = now {
            self.shell = true;
            self.motor = false;
            self.stop();
            self.second = None;
            self.second_at = NEVER;
            self.push(now, 5, vec![0x11, 0x08]);
            self.close_at = now + CPU_HZ;
        }
    }

    fn stat(&self) -> u8 {
        (self.motor as u8) << 1
            | (self.id_error as u8) << 3
            | (self.shell as u8) << 4
            | match self.drive {
                1 => 0x40,
                2 => 0x20,
                3 => 0x80,
                _ => 0,
            }
    }

    // MARK: Registers

    pub fn read(&mut self, port: u32, _now: u64) -> u8 {
        match port {
            0 => {
                self.index
                    | (!self.audio.is_empty() && self.mode & 0x40 != 0) as u8 * 4
                    | self.params.is_empty() as u8 * 8
                    | (self.params.len() < 16) as u8 * 0x10
                    | (self.result_at < self.result.len()) as u8 * 0x20
                    | (self.data_at < self.data.len()) as u8 * 0x40
                    | self.command.is_some() as u8 * 0x80
            }
            1 => {
                let v = self.result.get(self.result_at).copied().unwrap_or(0);
                self.result_at = (self.result_at + 1).min(16);
                v
            }
            2 => self.read_data(),
            _ if self.index & 1 == 0 => self.enable | 0xE0,
            _ => self.flag | 0xE0,
        }
    }

    pub fn read_data(&mut self) -> u8 {
        let v = match self.data.get(self.data_at) {
            Some(v) => *v,
            // Past the end, the last few bytes repeat.
            None => self.data.len().checked_sub(8).map_or(0, |a| self.data[a]),
        };
        self.data_at += (self.data_at < self.data.len()) as usize;
        v
    }

    pub fn write(&mut self, port: u32, v: u8, now: u64, irq: &mut IrqController) {
        match (port, self.index) {
            (0, _) => self.index = v & 3,
            (1, 0) => {
                self.command = Some(v);
                // Init takes longer to be acknowledged than the rest.
                // (The controller looks every so often, so how long varies.)
                let wait = (now.wrapping_mul(0x9E37_79B9) >> 20) % 24_000;
                self.command_at = now + if v == 0x0A { 70_000 } else if self.motor { 25_000 } else { 15_000 } + wait;
            }
            (2, 0) => {
                if self.params.len() < 16 {
                    self.params.push(v);
                }
            }
            (3, 0) => {
                if v & 0x80 != 0 {
                    if !self.want_data || self.data_at >= self.data.len() {
                        self.data = if self.mode & 0x20 != 0 {
                            self.sector[12..2352].to_vec()
                        } else {
                            // (Mode 1 sectors have no subheader to step over.)
                            let from = if self.sector[15] == 1 { 16 } else { 24 };
                            self.sector[from..from + 2048].to_vec()
                        };
                        self.data_at = 0;
                    }
                    self.want_data = true;
                } else {
                    self.want_data = false;
                    self.data.clear();
                    self.data_at = 0;
                }
            }
            (2, 1) => {
                self.enable = v & 0x1F;
                self.update_irq(irq);
            }
            (3, 1) => {
                self.flag &= !(v & 0x1F);
                if v & 0x40 != 0 {
                    self.params.clear();
                }
                if self.flag == 0 && !self.queue.is_empty() {
                    self.deliver_at = self.deliver_at.min(now + 2_000);
                }
            }
            (2, 2) => self.volume_next[0] = v,
            (3, 2) => self.volume_next[1] = v,
            (1, 3) => self.volume_next[2] = v,
            (2, 3) => self.volume_next[3] = v,
            (3, 3) => {
                self.adp_muted = v & 1 != 0;
                if v & 0x20 != 0 {
                    self.volume = self.volume_next;
                }
            }
            _ => {}
        }
    }

    fn update_irq(&mut self, irq: &mut IrqController) {
        if self.flag & self.enable != 0 {
            irq.raise(Irq::CdRom);
        }
    }

    // MARK: Answers

    fn push(&mut self, now: u64, int: u8, data: Vec<u8>) {
        // Another sector arriving before the last was noticed takes its place.
        if int == 1 {
            if let Some(q) = self.queue.iter_mut().find(|q| q.int == 1) {
                q.data = data;
                return;
            }
        }
        self.queue.push_back(Response { int, data });
        if self.flag == 0 {
            self.deliver_at = self.deliver_at.min(now);
        }
    }

    fn ok(&mut self, now: u64) {
        let s = self.stat();
        self.push(now, 3, vec![s]);
    }
    fn error(&mut self, now: u64, code: u8) {
        let s = self.stat() | 1;
        self.push(now, 5, vec![s, code]);
    }
    fn later(&mut self, now: u64, cycles: u64, int: u8, data: Vec<u8>) {
        self.second = Some(Response { int, data });
        self.second_at = now + cycles;
    }

    pub fn run(&mut self, now: u64, irq: &mut IrqController) {
        if self.close_at <= now {
            self.close_at = NEVER;
            self.motor = self.disc.is_some();
            // (The status bit stays until a Nop has read it.)
        }
        if self.command_at <= now {
            if self.flag != 0 || !self.queue.is_empty() {
                // An earlier answer hasn't been acknowledged yet.
                self.command_at = now + 1_000;
            } else if let Some(c) = self.command.take() {
                self.command_at = NEVER;
                self.execute(c, now);
                self.params.clear();
            } else {
                self.command_at = NEVER;
            }
        }
        if self.second_at <= now {
            self.second_at = NEVER;
            if let Some(mut r) = self.second.take() {
                if r.int == 2 && r.data.len() == 1 {
                    r.data[0] = self.stat();
                }
                self.push(now, r.int, r.data);
            }
        }
        if self.drive_at <= now {
            self.drive_event(now);
        }
        if self.deliver_at <= now {
            self.deliver_at = NEVER;
            if self.flag == 0 {
                if let Some(r) = self.queue.pop_front() {
                    self.flag = r.int;
                    self.result = r.data;
                    self.result_at = 0;
                    self.update_irq(irq);
                }
            }
        }
    }

    // MARK: Commands

    fn execute(&mut self, c: u8, now: u64) {
        let p = std::mem::take(&mut self.params);
        let needs = match c {
            0x02 => 3,
            0x0D => 2,
            0x0E | 0x12 | 0x14 => 1,
            _ => 0,
        };
        if p.len() < needs {
            return self.error(now, 0x20);
        }
        let no_disc = self.disc.is_none() || self.shell && self.close_at != NEVER;
        if no_disc && matches!(c, 0x02..=0x09 | 0x0B..=0x0D | 0x10..=0x16 | 0x1A | 0x1B | 0x1D | 0x1E) {
            if c == 0x1A && !self.shell {
                self.ok(now);
                return self.later(now, 20_000, 5, vec![0x08, 0x40, 0, 0, 0, 0, 0, 0]);
            }
            return self.error(now, 0x80);
        }
        match c {
            0x01 => {
                self.ok(now);
                if self.close_at == NEVER {
                    self.shell = false;
                }
            }
            0x02 => {
                let [m, s, f] = [unbcd(p[0]), unbcd(p[1]), unbcd(p[2])];
                if p.iter().take(3).any(|b| b & 15 > 9) || s > 59 || f > 74 {
                    return self.error(now, 0x10);
                }
                self.setloc = (m as i32 * 60 + s as i32) * 75 + f as i32 - 150;
                self.setloc_pending = true;
                self.ok(now);
            }
            0x03 => {
                self.ok(now);
                let track = p.first().copied().unwrap_or(0);
                let disc = self.disc.clone().unwrap();
                if track != 0 {
                    let n = unbcd(track);
                    let i = disc.tracks.iter().position(|t| t.number == n).unwrap_or(disc.track_at(self.position));
                    self.setloc = disc.tracks[i].start;
                    self.setloc_pending = true;
                }
                if self.drive != Drive::Playing as u8 || self.setloc_pending {
                    self.begin(Drive::Playing, now);
                }
            }
            0x04 | 0x05 => {
                if self.drive != Drive::Playing as u8 {
                    return self.error(now, 0x80);
                }
                self.position = (self.position + if c == 4 { 150 } else { -150 }).max(0);
                self.ok(now);
            }
            0x06 | 0x1B => {
                self.ok(now);
                if self.drive != Drive::Reading as u8 || self.setloc_pending {
                    self.begin(Drive::Reading, now);
                }
            }
            0x07 => {
                self.motor = true;
                self.ok(now);
                self.later(now, 400_000, 2, vec![0]);
            }
            0x08 => {
                self.ok(now);
                self.stop();
                self.motor = false;
                self.later(now, if self.mode & 0x80 != 0 { 25_000_000 } else { 13_000_000 } / 4, 2, vec![0]);
            }
            0x09 => {
                self.ok(now);
                let busy = self.busy();
                self.stop();
                // Stopping takes a couple of sectors' time.
                self.later(now, if busy { self.sector_cycles() * 2 } else { 7_000 }, 2, vec![0]);
            }
            0x0A => {
                self.stop();
                self.motor = self.disc.is_some();
                self.mode = 0x20;
                self.muted = false;
                self.setloc_pending = false;
                self.ok(now);
                self.later(now, 4_000_000, 2, vec![0]);
            }
            0x0B => {
                self.muted = true;
                self.ok(now);
            }
            0x0C => {
                self.muted = false;
                self.ok(now);
            }
            0x0D => {
                self.filter = [p[0], p[1]];
                self.ok(now);
            }
            0x0E => {
                self.mode = p[0];
                self.ok(now);
            }
            0x0F => {
                let r = vec![self.stat(), self.mode, 0, self.filter[0], self.filter[1]];
                self.push(now, 3, r);
            }
            0x10 => {
                if !self.header_valid || self.drive == Drive::Seeking as u8 {
                    return self.error(now, 0x80);
                }
                let h = self.header.to_vec();
                self.push(now, 3, h);
            }
            0x11 if !self.motor => self.error(now, 0x80),
            0x11 => {
                let q = self.subq;
                self.push(now, 3, vec![q[1], q[2], q[3], q[4], q[5], q[7], q[8], q[9]]);
            }
            0x12 => {
                self.ok(now);
                if p[0] == 1 {
                    self.later(now, 4_000_000, 2, vec![0]);
                } else {
                    let s = self.stat() | 4;
                    self.later(now, 4_000_000, 5, vec![s, 0x40]);
                }
            }
            0x13 => {
                let d = self.disc.as_ref().unwrap();
                let r = vec![self.stat(), bcd(d.tracks[0].number), bcd(d.tracks.last().unwrap().number)];
                self.push(now, 3, r);
            }
            0x14 => {
                let d = self.disc.as_ref().unwrap();
                let n = unbcd(p[0]);
                let at = if n == 0 { Some(d.end()) } else { d.tracks.iter().find(|t| t.number == n).map(|t| t.start) };
                match at {
                    Some(at) => {
                        let t = msf(at);
                        let r = vec![self.stat(), bcd(t[0]), bcd(t[1])];
                        self.push(now, 3, r);
                    }
                    None => self.error(now, 0x10),
                }
            }
            0x15 | 0x16 => {
                self.ok(now);
                self.begin(Drive::Idle, now);
                self.seek_answers = true;
                self.seek_logical = c == 0x15;
            }
            0x19 => match p.first() {
                Some(0x20) => self.push(now, 3, vec![0x94, 0x09, 0x19, 0xC0]),
                Some(0x22) => {
                    let r: &[u8] = match self.region {
                        b'E' => b"for Europe",
                        b'I' => b"for Japan",
                        _ => b"for U/C",
                    };
                    self.push(now, 3, r.to_vec());
                }
                Some(0x04) => self.ok(now),
                Some(0x05) => self.push(now, 3, vec![1, 1]),
                _ => self.error(now, 0x10),
            },
            0x1A => {
                self.ok(now);
                let d = self.disc.as_ref().unwrap();
                if d.is_audio(0) {
                    self.later(now, 33_000, 5, vec![0x0A, 0x90, 0, 0, 0, 0, 0, 0]);
                } else {
                    // Every disc is one of ours: as a modified console would say.
                    self.later(now, 33_000, 2, vec![2, 0, 0x20, 0, b'S', b'C', b'E', self.region]);
                }
            }
            0x1C => {
                self.ok(now);
                let (disc, speed, region) = (self.disc.take(), self.speed, self.region);
                let queue = std::mem::take(&mut self.queue);
                let at = self.deliver_at;
                *self = CdRom { disc, speed, region, queue, deliver_at: at, enable: self.enable, ..Default::default() };
            }
            0x1D => {
                self.ok(now);
                let q = self.subq;
                self.later(now, 33_000, 2, q.to_vec());
            }
            0x1E => {
                self.ok(now);
                self.later(now, CPU_HZ / 2, 2, vec![0]);
            }
            _ => self.error(now, 0x40),
        }
    }

    // MARK: The drive

    fn stop(&mut self) {
        self.drive = Drive::Idle as u8;
        self.drive_at = NEVER;
        self.seek_answers = false;
        self.audio.clear();
        self.xa = Default::default();
        self.queue.retain(|q| q.int != 1);
    }

    fn sector_cycles(&self) -> u64 {
        let c = CPU_HZ / if self.mode & 0x80 != 0 { 150 } else { 75 };
        // Sound has to keep time, so only plain reading can be hurried.
        let sound = self.drive == Drive::Playing as u8 || self.mode & 0x40 != 0;
        if sound { c } else { c / self.speed.max(1) as u64 }
    }

    /// Seeks to where Setloc said (or not at all), then does `next`.
    fn begin(&mut self, next: Drive, now: u64) {
        let from = self.position;
        self.audio.clear();
        self.xa = Default::default();
        self.queue.retain(|q| q.int != 1);
        self.second = None;
        self.second_at = NEVER;
        self.play_track = 0;
        self.seek_answers = false;
        if self.setloc_pending {
            self.position = self.setloc;
        }
        self.setloc_pending = false;
        self.after = next as u8;
        self.drive = Drive::Seeking as u8;
        let distance = (self.position - from).unsigned_abs() as u64;
        let mut cycles = match distance {
            0 => 20_000,
            1..=4 => self.sector_cycles() * distance,
            // A short hop, or a longer sweep: up to about half a second across the disc.
            5..=1000 => CPU_HZ / 30,
            _ => CPU_HZ / 15 + CPU_HZ * distance / 750_000,
        };
        if !self.motor {
            self.motor = true;
            cycles += CPU_HZ;
        }
        self.drive_at = now + cycles / self.speed.max(1) as u64;
    }

    fn drive_event(&mut self, now: u64) {
        let Some(disc) = self.disc.clone() else {
            self.drive_at = NEVER;
            return;
        };
        match self.drive {
            1 => {
                self.drive = self.after;
                self.drive_at = if self.after == 0 { NEVER } else { now + self.sector_cycles() };
                self.subq = disc.subq(self.position);
                if self.seek_answers {
                    self.seek_answers = false;
                    if self.position >= disc.end() || self.seek_logical && disc.is_audio(self.position) {
                        // Lost: the drive gives up and stops.
                        self.motor = false;
                        self.header_valid = false;
                        self.push(now, 5, vec![4, 4]);
                    } else {
                        let mut s: Sector = [0; SECTOR];
                        if self.seek_logical && disc.read(self.position, &mut s) {
                            self.header.copy_from_slice(&s[12..20]);
                            self.header_valid = true;
                        }
                        let s = self.stat();
                        self.push(now, 2, vec![s]);
                    }
                }
            }
            2 => {
                self.drive_at = self.drive_at + self.sector_cycles();
                self.read_sector(&disc, now);
            }
            3 => {
                self.drive_at = self.drive_at + self.sector_cycles();
                self.play_sector(&disc, now);
            }
            _ => self.drive_at = NEVER,
        }
    }

    fn at_end(&mut self, now: u64) {
        self.stop();
        self.motor = false;
        let s = self.stat();
        self.push(now, 4, vec![s]);
    }

    fn read_sector(&mut self, disc: &Disc, now: u64) {
        let mut s: Sector = [0; SECTOR];
        if self.position >= disc.end() || !disc.read(self.position, &mut s) {
            return self.at_end(now);
        }
        self.sectors_read += 1;
        self.subq = disc.subq(self.position);
        let audio = disc.is_audio(self.position);
        self.position += 1;
        if audio {
            if self.mode & 1 != 0 {
                self.queue_cd_audio(&s);
            } else {
                // No header to find: a read error.
                let stat = self.stat() | 4;
                self.stop();
                self.push(now, 5, vec![stat, 4]);
            }
            return;
        }
        self.header.copy_from_slice(&s[12..20]);
        self.header_valid = true;
        let mode2 = s[15] == 2;
        let (file, channel, submode) = (s[16], s[17], s[18]);
        let realtime_audio = mode2 && submode & 0x44 == 0x44;
        let filtered = self.mode & 8 != 0;
        let matches = [file, channel] == self.filter;
        if self.mode & 0x40 != 0 && realtime_audio {
            if !filtered || matches {
                self.decode_xa(&s);
            }
            return;
        }
        if filtered && realtime_audio {
            return;
        }
        self.sector.copy_from_slice(&s);
        let stat = self.stat();
        self.push(now, 1, vec![stat]);
    }

    fn play_sector(&mut self, disc: &Disc, now: u64) {
        if self.position >= disc.end() {
            return self.at_end(now);
        }
        let q = disc.subq(self.position);
        self.subq = q;
        if self.play_track == 0 {
            self.play_track = q[1];
        } else if self.mode & 2 != 0 && q[1] != self.play_track {
            // AutoPause: the end of the track.
            self.stop();
            let s = self.stat();
            return self.push(now, 4, vec![s]);
        }
        let mut s: Sector = [0; SECTOR];
        disc.read(self.position, &mut s);
        if disc.is_audio(self.position) {
            self.queue_cd_audio(&s);
        } else {
            self.queue_cd_audio(&[0; SECTOR]);
        }
        self.position += 1;
        if self.mode & 4 != 0 && q[9] & 15 == 0 {
            let stat = self.stat();
            let r = if q[9] & 0x10 == 0 {
                vec![stat, q[1], q[2], q[7], q[8], q[9], 0, 0]
            } else {
                vec![stat, q[1], q[2], q[3], q[4] | 0x80, q[5], 0, 0]
            };
            self.push(now, 1, r);
        }
    }

    // MARK: Sound

    fn queue_cd_audio(&mut self, s: &Sector) {
        if self.audio.len() < 588 * 8 {
            self.audio.extend(s.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())));
        }
    }

    /// The next sample for the SPU, mixed as the drive's volumes say.
    pub fn audio_sample(&mut self) -> [i16; 2] {
        let Some(s) = self.audio.pop_front() else { return [0; 2] };
        if self.muted || self.adp_muted && self.mode & 0x40 != 0 && self.drive != Drive::Playing as u8 {
            return [0; 2];
        }
        let (l, r) = (s as i16 as i32, (s >> 16) as i16 as i32);
        let v = self.volume.map(|v| v as i32);
        let mix = |a: i32, b: i32| (a + b >> 7).clamp(-0x8000, 0x7FFF) as i16;
        [mix(l * v[0], r * v[3]), mix(l * v[1], r * v[2])]
    }

    fn decode_xa(&mut self, s: &Sector) {
        let coding = s[19];
        let stereo = coding & 1 != 0;
        let slow = coding & 4 != 0;
        let eight = coding & 0x10 != 0;
        let mut out: [Vec<i16>; 2] = Default::default();
        for group in s[24..24 + 18 * 128].chunks_exact(128) {
            for unit in 0..if eight { 4 } else { 8 } {
                let h = group[4 + unit];
                let shift = match h & 15 {
                    n if n > 12 => 9,
                    n => n as i32,
                };
                let (f0, f1) = [(0, 0), (60, 0), (115, -52), (98, -55)][(h >> 4 & 3) as usize];
                let c = if stereo { unit & 1 } else { 0 };
                for i in 0..28 {
                    let t = if eight {
                        ((group[16 + i * 4 + unit] as i8 as i32) << 8) >> shift
                    } else {
                        let n = group[16 + i * 4 + unit / 2] >> (unit % 2 * 4) & 15;
                        (((n as i16) << 12) as i32) >> shift
                    };
                    let [old, older] = self.xa.old[c];
                    let v = (t + (old * f0 + older * f1 + 32 >> 6)).clamp(-0x8000, 0x7FFF);
                    self.xa.old[c] = [v, old];
                    out[c].push(v as i16);
                }
            }
        }
        if !stereo {
            out[1] = out[0].clone();
        }
        if self.audio.len() > 44100 {
            return;
        }
        // To 44.1kHz: 6 samples in are 7 out (or 3, at the lower rate).
        let step = if slow { 3u32 } else { 6 };
        for i in 0..out[0].len() {
            for c in 0..2 {
                let t = &mut self.xa.tail[c];
                *t = [t[1], t[2], t[3], out[c][i]];
            }
            while self.xa.phase < 7 {
                let f = self.xa.phase as f32 / 7.0;
                let [l, r] = self.xa.tail.map(|t| cubic(t, f) as u16 as u32);
                self.audio.push_back(l | r << 16);
                self.xa.phase += step;
            }
            self.xa.phase -= 7;
        }
    }
}

/// Between the middle two of four samples.
fn cubic(t: [i16; 4], f: f32) -> i16 {
    let [a, b, c, d] = t.map(|v| v as f32);
    let v = b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)));
    v.clamp(-32768.0, 32767.0) as i16
}

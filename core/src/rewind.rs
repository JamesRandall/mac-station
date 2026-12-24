//! The last minute: snapshots that share the memory that didn't change,
//! and the controllers' inputs between them. The machine is deterministic,
//! so replaying from a snapshot reaches any instruction exactly.

use crate::bus::CPU_HZ;
use crate::console::Console;
use crate::disc::Disc;
use std::collections::VecDeque;
use std::sync::Arc;

const PAGE: usize = 4096;

pub struct Snapshot {
    pub at: u64,
    pages: Vec<Arc<[u8]>>,
    disc: Option<Arc<Disc>>,
    /// A small picture: 80 x 60, RGBA.
    pub thumbnail: Vec<u32>,
}

/// A controller, as the host set it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Input {
    pub at: u64,
    pub port: usize,
    pub kind: u8,
    pub buttons: u16,
    pub sticks: [u8; 4],
}

pub struct Rewinder {
    pub snapshots: VecDeque<Snapshot>,
    inputs: VecDeque<Input>,
    pub interval: u64,
    pub keep: usize,
    pub enabled: bool,
}

impl Default for Rewinder {
    fn default() -> Self {
        Rewinder { snapshots: VecDeque::new(), inputs: VecDeque::new(), interval: CPU_HZ / 2, keep: 120, enabled: true }
    }
}

pub const THUMB: (usize, usize) = (80, 60);

impl Rewinder {
    pub fn reset(&mut self) {
        self.snapshots.clear();
        self.inputs.clear();
    }

    pub fn capture_if_due(&mut self, c: &mut Console) {
        let due = self.snapshots.back().is_none_or(|s| c.bus.now >= s.at + self.interval);
        if self.enabled && due {
            self.capture(c);
        }
    }

    /// Takes a snapshot now: also needed after anything from outside that isn't an input.
    pub fn capture(&mut self, c: &mut Console) {
        if !self.enabled {
            return;
        }
        let state = c.save_state();
        let last = self.snapshots.back();
        let pages = state
            .chunks(PAGE)
            .enumerate()
            .map(|(i, p)| match last.and_then(|l| l.pages.get(i)) {
                Some(old) if **old == *p => old.clone(),
                _ => p.into(),
            })
            .collect();
        let f = &c.bus.gpu.frame;
        let (w, h) = THUMB;
        let thumbnail = (0..w * h)
            .map(|i| f.pixels.get(i / w * f.height / h * f.width + i % w * f.width / w).copied().unwrap_or(0xFF00_0000))
            .collect();
        self.snapshots.push_back(Snapshot { at: c.bus.now, pages, disc: c.bus.cdrom.disc.clone(), thumbnail });
        while self.snapshots.len() > self.keep {
            self.snapshots.pop_front();
            let first = self.snapshots[0].at;
            while self.inputs.front().is_some_and(|i| i.at < first) {
                self.inputs.pop_front();
            }
        }
    }

    /// Sets a controller, remembering when.
    pub fn input(&mut self, c: &mut Console, mut i: Input) {
        i.at = c.bus.now;
        let p = &c.bus.sio.pads[i.port];
        if (p.kind, p.buttons, p.sticks) == (i.kind, i.buttons, i.sticks) {
            return;
        }
        apply(c, &i);
        if self.enabled {
            self.inputs.push_back(i);
        }
    }

    /// The oldest moment there is to go back to.
    pub fn oldest(&self) -> Option<u64> {
        self.snapshots.front().map(|s| s.at)
    }

    fn restore(&self, c: &mut Console, i: usize) {
        let s = &self.snapshots[i];
        let bytes: Vec<u8> = s.pages.iter().flat_map(|p| p.iter().copied()).collect();
        c.bus.cdrom.disc = s.disc.clone();
        let _ = c.load_state(&bytes);
    }

    /// The snapshot to start from to be somewhere before `at`.
    pub fn before(&self, at: u64) -> Option<usize> {
        self.snapshots.iter().rposition(|s| s.at < at)
    }

    /// Restores a snapshot and replays from it, an instruction at a time,
    /// until `done` says so (it's asked before each).
    pub fn replay(&self, c: &mut Console, from: usize, mut done: impl FnMut(&mut Console) -> bool) {
        self.restore(c, from);
        let start = self.snapshots[from].at;
        let mut inputs = self.inputs.iter().filter(|i| i.at >= start).peekable();
        // (What's printed was printed the first time.)
        let (tty, total) = (std::mem::take(&mut c.tty), c.tty_total);
        loop {
            c.catch_up();
            while let Some(i) = inputs.next_if(|i| i.at <= c.bus.now) {
                apply(c, i);
            }
            if done(c) {
                break;
            }
            c.step();
        }
        c.tty = tty;
        c.tty_total = total;
        c.bus.spu.output.clear();
        c.bus.gpu.frame_ready = false;
    }

    /// Goes to a moment in the past, exactly. What came after stays until
    /// the machine runs on: see `truncate`.
    pub fn go_to(&self, c: &mut Console, at: u64) -> bool {
        match self.snapshots.iter().rposition(|s| s.at <= at) {
            Some(i) => {
                self.replay(c, i, |c| c.bus.now >= at);
                true
            }
            None => false,
        }
    }

    /// Forgets what was to come: the past has changed.
    pub fn truncate(&mut self, now: u64) {
        while self.snapshots.back().is_some_and(|s| s.at > now) {
            self.snapshots.pop_back();
        }
        while self.inputs.back().is_some_and(|i| i.at > now) {
            self.inputs.pop_back();
        }
    }

    /// Memory used, counting shared pages once.
    pub fn bytes(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        self.snapshots.iter().flat_map(|s| &s.pages).filter(|p| seen.insert(p.as_ptr())).map(|p| p.len()).sum()
    }
}

fn apply(c: &mut Console, i: &Input) {
    let p = &mut c.bus.sio.pads[i.port];
    p.kind = i.kind;
    p.buttons = i.buttons;
    p.sticks = i.sticks;
}

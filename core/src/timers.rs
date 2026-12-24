//! The three root counters.

use crate::bus::{Irq, IrqController, NEVER};
use crate::sync_fields;

#[derive(Default, Clone)]
pub struct Timer {
    pub counter: u32,
    pub mode: u32,
    pub target: u32,
    /// In one-shot mode, the interrupt has happened.
    fired: bool,
    /// Held by its sync mode.
    stopped: bool,
    /// Part of a tick, in the clock's own units.
    fraction: u64,
}
sync_fields!(Timer { counter, mode, target, fired, stopped, fraction });

pub struct Timers {
    pub timers: [Timer; 3],
    synced: u64,
    dot_divider: u64,
    pending: u32,
    pub next_event: u64,
}
sync_fields!(Timers { timers, synced, dot_divider, pending, next_event });

impl Default for Timers {
    fn default() -> Self {
        Timers { timers: Default::default(), synced: 0, dot_divider: 10, pending: 0, next_event: NEVER }
    }
}

impl Timers {
    /// A timer's tick as `mul / div` per CPU cycle; None for the one that counts scanlines.
    fn rate(&self, i: usize) -> Option<(u64, u64)> {
        let source = self.timers[i].mode >> 8 & 3;
        match i {
            0 if source & 1 != 0 => Some((11, 7 * self.dot_divider)),
            1 if source & 1 != 0 => None,
            2 if source & 2 != 0 => Some((1, 8)),
            _ => Some((1, 1)),
        }
    }

    fn sync(&mut self, now: u64) {
        let elapsed = now.saturating_sub(self.synced);
        self.synced = self.synced.max(now);
        if elapsed == 0 {
            return;
        }
        for i in 0..3 {
            if self.timers[i].stopped {
                continue;
            }
            if let Some((mul, div)) = self.rate(i) {
                let t = &mut self.timers[i];
                let units = t.fraction + elapsed * mul;
                t.fraction = units % div;
                self.advance(i, (units / div) as u32);
            }
        }
    }

    fn advance(&mut self, i: usize, ticks: u32) {
        if ticks == 0 {
            return;
        }
        let t = &mut self.timers[i];
        let old = t.counter;
        t.counter = t.counter.wrapping_add(ticks);
        let mut interrupt = false;
        if t.counter >= t.target && (old < t.target || t.target == 0) {
            t.mode |= 1 << 11;
            interrupt |= t.mode & 1 << 4 != 0;
            if t.mode & 8 != 0 && t.target > 0 {
                t.counter %= t.target;
            }
        }
        if t.counter > 0xFFFF {
            t.mode |= 1 << 12;
            interrupt |= t.mode & 1 << 5 != 0;
            t.counter &= 0xFFFF;
        }
        if interrupt {
            if t.mode & 1 << 7 == 0 {
                // Pulse: bit 10 dips too briefly to see.
                if t.mode & 1 << 6 != 0 || !t.fired {
                    self.pending |= 1 << i;
                }
            } else if t.mode & 1 << 6 != 0 || !t.fired {
                t.mode ^= 1 << 10;
                if t.mode & 1 << 10 == 0 {
                    self.pending |= 1 << i;
                }
            }
            t.fired = true;
        }
    }

    pub fn take_irqs(&mut self, irq: &mut IrqController) {
        for (i, line) in [Irq::Timer0, Irq::Timer1, Irq::Timer2].into_iter().enumerate() {
            if self.pending & 1 << i != 0 {
                irq.raise(line);
            }
        }
        self.pending = 0;
    }

    fn schedule(&mut self, now: u64) {
        let mut next = if self.pending != 0 { now } else { NEVER };
        for i in 0..3 {
            let t = &self.timers[i];
            if t.stopped || t.mode & 0x30 == 0 || t.fired && t.mode & 1 << 6 == 0 {
                continue;
            }
            if let Some((mul, div)) = self.rate(i) {
                let mut ticks = 0x1_0000 - t.counter;
                if t.mode & 1 << 4 != 0 && t.target > t.counter {
                    ticks = t.target - t.counter;
                }
                let units = ticks as u64 * div - t.fraction;
                next = next.min(now + units.div_ceil(mul));
            }
        }
        self.next_event = next;
    }

    pub fn run(&mut self, now: u64) {
        self.sync(now);
        self.schedule(now);
    }

    pub fn set_dot_divider(&mut self, d: u32, now: u64) {
        if d as u64 != self.dot_divider {
            self.sync(now);
            self.dot_divider = d as u64;
            self.schedule(now);
        }
    }

    /// The start of a horizontal blank.
    pub fn hblank(&mut self, now: u64) {
        let m0 = self.timers[0].mode;
        if m0 & 1 != 0 {
            self.sync(now);
            match m0 >> 1 & 3 {
                1 | 2 => self.timers[0].counter = 0,
                3 => self.timers[0].stopped = false,
                _ => {}
            }
            self.schedule(now);
        }
        if self.rate(1).is_none() && !self.timers[1].stopped {
            self.advance(1, 1);
        }
    }

    pub fn vblank(&mut self, now: u64, starting: bool) {
        let m1 = self.timers[1].mode;
        if m1 & 1 == 0 {
            return;
        }
        self.sync(now);
        let t = &mut self.timers[1];
        match m1 >> 1 & 3 {
            0 => t.stopped = starting,
            1 if starting => t.counter = 0,
            2 => {
                if starting {
                    t.counter = 0;
                }
                t.stopped = !starting;
            }
            3 if starting => t.stopped = false,
            _ => {}
        }
        self.schedule(now);
    }

    pub fn read(&mut self, i: u32, r: u32, now: u64) -> u32 {
        if i > 2 {
            return 0;
        }
        self.sync(now);
        self.schedule(now);
        let t = &mut self.timers[i as usize];
        match r {
            0 => t.counter,
            4 => {
                let v = t.mode;
                t.mode &= !0x1800;
                v
            }
            8 => t.target,
            _ => 0,
        }
    }

    pub fn write(&mut self, i: u32, r: u32, v: u32, now: u64) {
        if i > 2 {
            return;
        }
        self.sync(now);
        let t = &mut self.timers[i as usize];
        match r {
            0 => {
                t.counter = v & 0xFFFF;
                t.fired = false;
            }
            4 => {
                t.mode = v & 0x3FF | 1 << 10;
                t.counter = 0;
                t.fraction = 0;
                t.fired = false;
                let sync = v >> 1 & 3;
                t.stopped = v & 1 != 0
                    && match i {
                        2 => sync == 0 || sync == 3,
                        1 => sync >= 2,
                        _ => sync == 3,
                    };
            }
            8 => {
                t.target = v & 0xFFFF;
                t.fired = false;
            }
            _ => {}
        }
        self.schedule(now);
    }
}

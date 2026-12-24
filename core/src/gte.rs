//! The Geometry Transformation Engine (COP2): fixed-point vectors, matrices,
//! perspective and lighting, with the saturation flags games rely on.

use crate::sync_fields;

#[derive(Default, Clone)]
pub struct Gte {
    v: [[i16; 3]; 3],
    rgbc: [u8; 4],
    otz: u16,
    ir: [i16; 4],
    sxy: [[i16; 2]; 3],
    sz: [u16; 4],
    rgb: [u32; 3],
    res1: u32,
    mac: [i32; 4],
    lzcs: u32,
    lzcr: u32,
    /// Rotation, light and light-colour matrices.
    m: [[[i16; 3]; 3]; 3],
    /// Translation, background colour and far colour.
    t: [[i32; 3]; 3],
    of: [i32; 2],
    h: u16,
    dqa: i16,
    dqb: i32,
    zsf3: i16,
    zsf4: i16,
    flag: u32,
}

sync_fields!(Gte { v, rgbc, otz, ir, sxy, sz, rgb, res1, mac, lzcs, lzcr, m, t, of, h, dqa, dqb, zsf3, zsf4, flag });

/// The hardware's table of reciprocals.
const UNR: [u8; 257] = {
    let mut t = [0u8; 257];
    let mut i = 0;
    while i < 257 {
        let v = (0x40000 / (i as i32 + 0x100) + 1) / 2 - 0x101;
        t[i] = if v < 0 { 0 } else { v as u8 };
        i += 1;
    }
    t
};

fn lzcnt(v: u32) -> u32 {
    if v >> 31 != 0 { v.leading_ones() } else { v.leading_zeros() }
}

const ROT: usize = 0;
const LIGHT: usize = 1;
const COLOUR: usize = 2;
const TR: usize = 0;
const BK: usize = 1;
const FC: usize = 2;

impl Gte {
    pub fn read_data(&self, r: usize) -> u32 {
        let pair = |a: i16, b: i16| a as u16 as u32 | (b as u16 as u32) << 16;
        match r {
            0 | 2 | 4 => pair(self.v[r / 2][0], self.v[r / 2][1]),
            1 | 3 | 5 => self.v[r / 2][2] as i32 as u32,
            6 => u32::from_le_bytes(self.rgbc),
            7 => self.otz as u32,
            8..=11 => self.ir[r - 8] as i32 as u32,
            12..=14 => pair(self.sxy[r - 12][0], self.sxy[r - 12][1]),
            15 => pair(self.sxy[2][0], self.sxy[2][1]),
            16..=19 => self.sz[r - 16] as u32,
            20..=22 => self.rgb[r - 20],
            23 => self.res1,
            24..=27 => self.mac[r - 24] as u32,
            28 | 29 => {
                let c = |v: i16| (v as i32 / 0x80).clamp(0, 31) as u32;
                // (IR is shifted, so negatives saturate to nothing either way.)
                c(self.ir[1]) | c(self.ir[2]) << 5 | c(self.ir[3]) << 10
            }
            30 => self.lzcs,
            _ => self.lzcr,
        }
    }

    pub fn write_data(&mut self, r: usize, x: u32) {
        match r {
            0 | 2 | 4 => {
                self.v[r / 2][0] = x as i16;
                self.v[r / 2][1] = (x >> 16) as i16;
            }
            1 | 3 | 5 => self.v[r / 2][2] = x as i16,
            6 => self.rgbc = x.to_le_bytes(),
            7 => self.otz = x as u16,
            8..=11 => self.ir[r - 8] = x as i16,
            12..=14 => self.sxy[r - 12] = [x as i16, (x >> 16) as i16],
            15 => {
                self.sxy[0] = self.sxy[1];
                self.sxy[1] = self.sxy[2];
                self.sxy[2] = [x as i16, (x >> 16) as i16];
            }
            16..=19 => self.sz[r - 16] = x as u16,
            20..=22 => self.rgb[r - 20] = x,
            23 => self.res1 = x,
            24..=27 => self.mac[r - 24] = x as i32,
            28 => {
                for i in 0..3 {
                    self.ir[i + 1] = ((x >> (5 * i) & 31) * 0x80) as i16;
                }
            }
            29 | 31 => {}
            _ => {
                self.lzcs = x;
                self.lzcr = lzcnt(x);
            }
        }
    }

    pub fn read_control(&self, r: usize) -> u32 {
        let bank = r / 8;
        match r {
            0..=4 | 8..=12 | 16..=20 => {
                let m = &self.m[bank];
                let e = |i: usize| m[i / 3][i % 3];
                match r % 8 {
                    4 => e(8) as i32 as u32,
                    n => e(n * 2) as u16 as u32 | (e(n * 2 + 1) as u16 as u32) << 16,
                }
            }
            5..=7 | 13..=15 | 21..=23 => self.t[bank][r % 8 - 5] as u32,
            24 | 25 => self.of[r - 24] as u32,
            26 => self.h as i16 as i32 as u32, // (A quirk: H reads back sign-extended.)
            27 => self.dqa as i32 as u32,
            28 => self.dqb as u32,
            29 => self.zsf3 as i32 as u32,
            30 => self.zsf4 as i32 as u32,
            _ => self.flag,
        }
    }

    pub fn write_control(&mut self, r: usize, x: u32) {
        let bank = r / 8;
        match r {
            0..=4 | 8..=12 | 16..=20 => {
                let n = (r % 8) * 2;
                let m = &mut self.m[bank];
                m[n / 3][n % 3] = x as i16;
                if n < 8 {
                    m[(n + 1) / 3][(n + 1) % 3] = (x >> 16) as i16;
                }
            }
            5..=7 | 13..=15 | 21..=23 => self.t[bank][r % 8 - 5] = x as i32,
            24 | 25 => self.of[r - 24] = x as i32,
            26 => self.h = x as u16,
            27 => self.dqa = x as i16,
            28 => self.dqb = x as i32,
            29 => self.zsf3 = x as i16,
            30 => self.zsf4 = x as i16,
            _ => {
                self.flag = x & 0x7FFF_F000;
                self.finish_flag();
            }
        }
    }

    fn finish_flag(&mut self) {
        if self.flag & 0x7F87_E000 != 0 {
            self.flag |= 1 << 31;
        }
    }

    // MARK: Saturation

    /// MAC1-3 overflow at 44 bits, and wrap there between additions.
    #[inline(always)]
    fn a(&mut self, i: usize, v: i64) -> i64 {
        if v > 0x7FF_FFFF_FFFF {
            self.flag |= 1 << (31 - i);
        } else if v < -0x800_0000_0000 {
            self.flag |= 1 << (28 - i);
        }
        v << 20 >> 20
    }

    #[inline(always)]
    fn set_mac(&mut self, i: usize, v: i64, sf: u32) {
        let v = self.a(i, v);
        self.mac[i] = (v >> sf) as i32;
    }

    #[inline(always)]
    fn set_mac0(&mut self, v: i64) {
        self.check_mac0(v);
        self.mac[0] = v as i32;
    }

    #[inline(always)]
    fn check_mac0(&mut self, v: i64) {
        if v > 0x7FFF_FFFF {
            self.flag |= 1 << 16;
        } else if v < -0x8000_0000 {
            self.flag |= 1 << 15;
        }
    }

    #[inline(always)]
    fn set_ir(&mut self, i: usize, v: i32, lm: bool) {
        let min = if lm { 0 } else { -0x8000 };
        let c = v.clamp(min, 0x7FFF);
        if c != v {
            self.flag |= 1 << (25 - i);
        }
        self.ir[i] = c as i16;
    }

    fn mac_to_ir(&mut self, lm: bool) {
        for i in 1..4 {
            self.set_ir(i, self.mac[i], lm);
        }
    }

    fn set_ir0(&mut self, v: i32) {
        let c = v.clamp(0, 0x1000);
        if c != v {
            self.flag |= 1 << 12;
        }
        self.ir[0] = c as i16;
    }

    fn push_sz(&mut self, v: i32) {
        let c = self.sat_z(v);
        self.sz = [self.sz[1], self.sz[2], self.sz[3], c];
    }

    fn sat_z(&mut self, v: i32) -> u16 {
        let c = v.clamp(0, 0xFFFF);
        if c != v {
            self.flag |= 1 << 18;
        }
        c as u16
    }

    fn push_sxy(&mut self, x: i32, y: i32) {
        let cx = x.clamp(-0x400, 0x3FF);
        let cy = y.clamp(-0x400, 0x3FF);
        if cx != x {
            self.flag |= 1 << 14;
        }
        if cy != y {
            self.flag |= 1 << 13;
        }
        self.sxy = [self.sxy[1], self.sxy[2], [cx as i16, cy as i16]];
    }

    fn push_rgb(&mut self) {
        let mut out = (self.rgbc[3] as u32) << 24;
        for i in 0..3 {
            let v = self.mac[i + 1] >> 4;
            let c = v.clamp(0, 255);
            if c != v {
                self.flag |= 1 << (21 - i);
            }
            out |= (c as u32) << (8 * i);
        }
        self.rgb = [self.rgb[1], self.rgb[2], out];
    }

    // MARK: Pieces

    /// T * 1000h + M * V, for one row, with the overflow checks in between.
    #[inline(always)]
    fn row(&mut self, m: usize, t: Option<usize>, v: [i16; 3], i: usize) -> i64 {
        let r = self.m[m][i];
        let mut acc = match t {
            Some(t) => (self.t[t][i] as i64) << 12,
            None => 0,
        };
        for k in 0..3 {
            acc = self.a(i + 1, acc + r[k] as i64 * v[k] as i64);
        }
        acc
    }

    fn mul(&mut self, m: usize, t: Option<usize>, v: [i16; 3], sf: u32, lm: bool) {
        for i in 0..3 {
            let x = self.row(m, t, v, i);
            self.mac[i + 1] = (x >> sf) as i32;
        }
        self.mac_to_ir(lm);
    }

    fn irs(&self) -> [i16; 3] {
        [self.ir[1], self.ir[2], self.ir[3]]
    }

    fn divide(&mut self) -> i64 {
        let (h, z) = (self.h as u32, self.sz[3] as u32);
        if h < z * 2 {
            let shift = (z as u16).leading_zeros();
            let n = (h as u64) << shift;
            let d = z << shift;
            let u = UNR[((d - 0x7FC0) >> 7) as usize] as i64 + 0x101;
            let d = (0x200_0080 - d as i64 * u) >> 8;
            let d = (0x80 + d * u) >> 8;
            (((n as i64 * d) + 0x8000) >> 16).min(0x1FFFF)
        } else {
            self.flag |= 1 << 17;
            0x1FFFF
        }
    }

    fn rtp(&mut self, v: [i16; 3], sf: u32, lm: bool, last: bool) {
        let x = self.row(ROT, Some(TR), v, 0);
        let y = self.row(ROT, Some(TR), v, 1);
        let z = self.row(ROT, Some(TR), v, 2);
        self.mac[1] = (x >> sf) as i32;
        self.mac[2] = (y >> sf) as i32;
        self.mac[3] = (z >> sf) as i32;
        self.set_ir(1, self.mac[1], lm);
        self.set_ir(2, self.mac[2], lm);
        // IR3's flag looks at the value shifted by 12 whatever sf is, without lm; the value itself saturates as usual.
        let zs = (z >> 12) as i32;
        if !(-0x8000..=0x7FFF).contains(&zs) {
            self.flag |= 1 << 22;
        }
        self.ir[3] = self.mac[3].clamp(if lm { 0 } else { -0x8000 }, 0x7FFF) as i16;
        self.push_sz(zs);
        let q = self.divide();
        let sx = q * self.ir[1] as i64 + self.of[0] as i64;
        let sy = q * self.ir[2] as i64 + self.of[1] as i64;
        self.check_mac0(sx);
        self.check_mac0(sy);
        self.push_sxy((sx >> 16) as i32, (sy >> 16) as i32);
        if last {
            let d = q * self.dqa as i64 + self.dqb as i64;
            self.set_mac0(d);
            self.set_ir0((d >> 12) as i32);
        } else {
            self.mac[0] = sy as i32;
        }
    }

    /// Colour towards the far colour by IR0: MAC = in + (FC - in) * IR0.
    fn depth_cue(&mut self, input: [i64; 3], sf: u32, lm: bool) {
        for i in 0..3 {
            self.set_mac(i + 1, ((self.t[FC][i] as i64) << 12) - input[i], sf);
        }
        self.mac_to_ir(false);
        for i in 0..3 {
            self.set_mac(i + 1, self.ir[i + 1] as i64 * self.ir[0] as i64 + input[i], sf);
        }
        self.mac_to_ir(lm);
        self.push_rgb();
    }

    fn rgb_times_ir(&self) -> [i64; 3] {
        std::array::from_fn(|i| (self.rgbc[i] as i64 * self.ir[i + 1] as i64) << 4)
    }

    /// Normal colour, and the variants that go on to use the vertex colour and depth.
    fn light(&mut self, v: usize, kind: Light, sf: u32, lm: bool) {
        self.mul(LIGHT, None, self.v[v], sf, lm);
        self.mul(COLOUR, Some(BK), self.irs(), sf, lm);
        self.light_finish(kind, sf, lm);
    }

    fn light_finish(&mut self, kind: Light, sf: u32, lm: bool) {
        match kind {
            Light::Normal => self.push_rgb(),
            Light::Colour => {
                let c = self.rgb_times_ir();
                for i in 0..3 {
                    self.set_mac(i + 1, c[i], sf);
                }
                self.mac_to_ir(lm);
                self.push_rgb();
            }
            Light::Depth => {
                let c = self.rgb_times_ir();
                self.depth_cue(c, sf, lm);
            }
        }
    }

    fn mvmva(&mut self, op: u32, sf: u32, lm: bool) {
        let v = match op >> 15 & 3 {
            3 => self.irs(),
            n => self.v[n as usize],
        };
        let mx = (op >> 17 & 3) as usize;
        let saved = self.m[ROT];
        let m = if mx == 3 {
            // There's no fourth matrix: the hardware reads this instead.
            let r = (self.rgbc[0] as i16) << 4;
            let (a, b) = (saved[0][2], saved[1][1]);
            self.m[ROT] = [[-r, r, self.ir[0]], [a; 3], [b; 3]];
            ROT
        } else {
            mx
        };
        match op >> 13 & 3 {
            2 => {
                // With the far colour, a bug loses the translation and the first column (but not their flags).
                for i in 0..3 {
                    let r = self.m[m][i];
                    let x = self.a(i + 1, ((self.t[FC][i] as i64) << 12) + r[0] as i64 * v[0] as i64);
                    self.set_ir(i + 1, (x >> sf) as i32, false);
                    let y = self.a(i + 1, r[1] as i64 * v[1] as i64);
                    let z = self.a(i + 1, y + r[2] as i64 * v[2] as i64);
                    self.mac[i + 1] = (z >> sf) as i32;
                }
                self.mac_to_ir(lm);
            }
            3 => self.mul(m, None, v, sf, lm),
            t => self.mul(m, Some(t as usize), v, sf, lm),
        }
        self.m[ROT] = saved;
    }

    /// Runs a command, and returns how many cycles it takes.
    pub fn command(&mut self, op: u32) -> u32 {
        self.flag = 0;
        let sf = if op & 1 << 19 != 0 { 12 } else { 0 };
        let lm = op & 1 << 10 != 0;
        let cycles = match op & 63 {
            0x01 => {
                self.rtp(self.v[0], sf, lm, true);
                15
            }
            0x30 => {
                for i in 0..3 {
                    self.rtp(self.v[i], sf, lm, i == 2);
                }
                23
            }
            0x06 => {
                let [a, b, c] = self.sxy.map(|p| [p[0] as i64, p[1] as i64]);
                self.set_mac0(a[0] * b[1] + b[0] * c[1] + c[0] * a[1] - a[0] * c[1] - b[0] * a[1] - c[0] * b[1]);
                8
            }
            0x0C => {
                let d = [self.m[ROT][0][0] as i64, self.m[ROT][1][1] as i64, self.m[ROT][2][2] as i64];
                let ir = self.irs().map(|x| x as i64);
                self.set_mac(1, d[1] * ir[2] - d[2] * ir[1], sf);
                self.set_mac(2, d[2] * ir[0] - d[0] * ir[2], sf);
                self.set_mac(3, d[0] * ir[1] - d[1] * ir[0], sf);
                self.mac_to_ir(lm);
                6
            }
            0x10 => {
                let c = std::array::from_fn(|i| (self.rgbc[i] as i64) << 16);
                self.depth_cue(c, sf, lm);
                8
            }
            0x2A => {
                for _ in 0..3 {
                    let rgb = self.rgb[0].to_le_bytes();
                    let c = std::array::from_fn(|i| (rgb[i] as i64) << 16);
                    self.depth_cue(c, sf, lm);
                }
                17
            }
            0x11 => {
                let c = std::array::from_fn(|i| (self.ir[i + 1] as i64) << 12);
                self.depth_cue(c, sf, lm);
                8
            }
            0x29 => {
                let c = self.rgb_times_ir();
                self.depth_cue(c, sf, lm);
                8
            }
            0x12 => {
                self.mvmva(op, sf, lm);
                8
            }
            0x13 => {
                self.light(0, Light::Depth, sf, lm);
                19
            }
            0x16 => {
                (0..3).for_each(|i| self.light(i, Light::Depth, sf, lm));
                44
            }
            0x1B => {
                self.light(0, Light::Colour, sf, lm);
                17
            }
            0x3F => {
                (0..3).for_each(|i| self.light(i, Light::Colour, sf, lm));
                39
            }
            0x1E => {
                self.light(0, Light::Normal, sf, lm);
                14
            }
            0x20 => {
                (0..3).for_each(|i| self.light(i, Light::Normal, sf, lm));
                30
            }
            0x1C => {
                self.mul(COLOUR, Some(BK), self.irs(), sf, lm);
                self.light_finish(Light::Colour, sf, lm);
                11
            }
            0x14 => {
                self.mul(COLOUR, Some(BK), self.irs(), sf, lm);
                self.light_finish(Light::Depth, sf, lm);
                13
            }
            0x28 => {
                for i in 1..4 {
                    self.set_mac(i, self.ir[i] as i64 * self.ir[i] as i64, sf);
                }
                self.mac_to_ir(lm);
                5
            }
            0x2D => {
                let s = self.sz[1] as i64 + self.sz[2] as i64 + self.sz[3] as i64;
                self.average(self.zsf3 as i64 * s);
                5
            }
            0x2E => {
                let s = self.sz.iter().map(|&z| z as i64).sum::<i64>();
                self.average(self.zsf4 as i64 * s);
                6
            }
            0x3D | 0x3E => {
                // General interpolation: IR0 * IR, plus MAC for GPL.
                for i in 1..4 {
                    let base = if op & 63 == 0x3E { (self.mac[i] as i64) << sf } else { 0 };
                    self.set_mac(i, base + self.ir[0] as i64 * self.ir[i] as i64, sf);
                }
                self.mac_to_ir(lm);
                self.push_rgb();
                5
            }
            _ => 1,
        };
        self.finish_flag();
        cycles
    }

    fn average(&mut self, v: i64) {
        self.set_mac0(v);
        self.otz = self.sat_z((v >> 12) as i32);
    }
}

#[derive(Clone, Copy)]
enum Light {
    Normal,
    Colour,
    Depth,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reciprocal_table_matches_the_documented_ends() {
        assert_eq!(&UNR[..8], &[0xFF, 0xFD, 0xFB, 0xF9, 0xF7, 0xF5, 0xF3, 0xF1]);
        assert_eq!(UNR[256], 0);
        assert_eq!(UNR[255], 0);
    }

    #[test]
    fn perspective() {
        let mut g = Gte::default();
        for (i, v) in [(0, 0x1000), (2, 0x1000), (4, 0x1000)] {
            g.write_control(i, v); // identity
        }
        g.write_control(7, 1000); // TRZ
        g.write_control(24, 160 << 16);
        g.write_control(25, 120 << 16);
        g.write_control(26, 500); // H
        g.write_data(0, (50u32) << 16 | 100);
        g.write_data(1, 0);
        g.command(0x4A18_0001);
        // 100 * 500 / 1000 + 160
        assert_eq!(g.read_data(14) & 0xFFFF, 210);
        assert_eq!(g.read_data(14) >> 16, 145);
        assert_eq!(g.read_data(19), 1000);
        assert_eq!(g.read_control(31), 0);
    }

    #[test]
    fn dividing_by_nothing_saturates() {
        let mut g = Gte::default();
        g.write_control(26, 500);
        g.command(0x4A18_0001);
        assert!(g.read_control(31) & 1 << 17 != 0);
        assert!(g.read_control(31) & 1 << 31 != 0);
    }

    #[test]
    fn leading_zeros() {
        let mut g = Gte::default();
        for (v, n) in [(0, 32), (u32::MAX, 32), (1, 31), (0x7FFF_FFFF, 1), (0xF000_0000, 4)] {
            g.write_data(30, v);
            assert_eq!(g.read_data(31), n);
        }
    }
}

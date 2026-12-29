//! The SSTV modes: each line (a "frame": PD modes send two image lines in one) as a list of tones and scans.

/// What a scan carries: RGB for Martin and Scottie; luma and the two colour differences (BT.601, studio swing,
/// as MMSSTV) for Robot and PD. `Y2`: a PD frame's second line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chan {
    R,
    G,
    B,
    Y,
    Y2,
    /// R-Y (Cr).
    Ry,
    /// B-Y (Cb).
    By,
}

/// One part of a frame: a fixed tone, or a scan of one channel across the image, each with its length in µs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seg {
    Tone(u16, u32),
    Scan(Chan, u32),
}

impl Seg {
    pub const fn us(self) -> u32 {
        match self {
            Seg::Tone(_, us) | Seg::Scan(_, us) => us,
        }
    }
}

/// How a mode's frames make image lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// One RGB line a frame.
    Rgb,
    /// Robot 36: Y and one colour difference a frame, R-Y on even frames and B-Y on odd; each pair of frames makes
    /// two lines sharing both.
    Robot,
    /// PD: Y, R-Y, B-Y, Y2 a frame: two lines sharing the colour.
    Pd,
    /// Robot 72 and 24: Y, R-Y and B-Y every frame, one line.
    Yuv,
}

/// Frequencies (Hz): sync, black and white; VIS bits.
pub const SYNC_HZ: u16 = 1200;
pub const BLACK_HZ: u16 = 1500;
pub const WHITE_HZ: u16 = 2300;
pub const LEADER_HZ: u16 = 1900;
pub const VIS_ONE_HZ: u16 = 1100;
pub const VIS_ZERO_HZ: u16 = 1300;

/// Every image this crate gives out is this wide; a wider scan (PD120's 640) is averaged into it.
pub const WIDTH: usize = 320;
/// And at most this tall.
pub const MAX_LINES: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub struct Mode {
    pub name: &'static str,
    /// The VIS code (7 bits).
    pub vis: u8,
    /// Frames sent after the VIS.
    pub frames: u16,
    /// Image lines given out: `frames`, or `2 * frames` for PD90, or `frames` again for PD120 (its two lines a
    /// frame are averaged into one, 496 into 248). Fewer than `frames` for a mode taller than [`MAX_LINES`]
    /// (Pasokon's 496, PD290's 308 frames): frames are skipped evenly, one line given for each of `lines` (SpaceOdyssey950).
    pub lines: u16,
    pub layout: Layout,
    /// Sent once before the first frame (Scottie's starting sync).
    pub lead: &'static [Seg],
    /// A frame; Robot 36's odd frames use `odd`.
    pub even: &'static [Seg],
    pub odd: &'static [Seg],
}

use Chan::*;
use Seg::*;

const R36_EVEN: [Seg; 6] = [Tone(SYNC_HZ, 9000), Tone(BLACK_HZ, 3000), Scan(Y, 88_000), Tone(BLACK_HZ, 4500), Tone(LEADER_HZ, 1500), Scan(Ry, 44_000)];
const R36_ODD: [Seg; 6] = [Tone(SYNC_HZ, 9000), Tone(BLACK_HZ, 3000), Scan(Y, 88_000), Tone(WHITE_HZ, 4500), Tone(LEADER_HZ, 1500), Scan(By, 44_000)];
const M1: [Seg; 8] = [
    Tone(SYNC_HZ, 4862),
    Tone(BLACK_HZ, 572),
    Scan(G, 146_432),
    Tone(BLACK_HZ, 572),
    Scan(B, 146_432),
    Tone(BLACK_HZ, 572),
    Scan(R, 146_432),
    Tone(BLACK_HZ, 572),
];
const S1_LEAD: [Seg; 1] = [Tone(SYNC_HZ, 9000)];
const S1: [Seg; 7] = [Tone(BLACK_HZ, 1500), Scan(G, 138_240), Tone(BLACK_HZ, 1500), Scan(B, 138_240), Tone(SYNC_HZ, 9000), Tone(BLACK_HZ, 1500), Scan(R, 138_240)];
const PD90: [Seg; 6] = [Tone(SYNC_HZ, 20_000), Tone(BLACK_HZ, 2080), Scan(Y, 170_240), Scan(Ry, 170_240), Scan(By, 170_240), Scan(Y2, 170_240)];
const PD120: [Seg; 6] = [Tone(SYNC_HZ, 20_000), Tone(BLACK_HZ, 2080), Scan(Y, 121_600), Scan(Ry, 121_600), Scan(By, 121_600), Scan(Y2, 121_600)];


// SpaceOdyssey950: the other common modes, timings as MMSSTV and QSSTV send them (VIS codes checked against QSSTV's
// table, image times within 0.1 % of its).
const M2: [Seg; 8] = [
    Tone(SYNC_HZ, 4862),
    Tone(BLACK_HZ, 572),
    Scan(G, 73_216),
    Tone(BLACK_HZ, 572),
    Scan(B, 73_216),
    Tone(BLACK_HZ, 572),
    Scan(R, 73_216),
    Tone(BLACK_HZ, 572),
];
const S2: [Seg; 7] = [Tone(BLACK_HZ, 1500), Scan(G, 88_064), Tone(BLACK_HZ, 1500), Scan(B, 88_064), Tone(SYNC_HZ, 9000), Tone(BLACK_HZ, 1500), Scan(R, 88_064)];
const SDX: [Seg; 7] = [Tone(BLACK_HZ, 1500), Scan(G, 345_600), Tone(BLACK_HZ, 1500), Scan(B, 345_600), Tone(SYNC_HZ, 9000), Tone(BLACK_HZ, 1500), Scan(R, 345_600)];
const R72: [Seg; 9] = [
    Tone(SYNC_HZ, 9000),
    Tone(BLACK_HZ, 3000),
    Scan(Y, 138_000),
    Tone(BLACK_HZ, 4500),
    Tone(LEADER_HZ, 1500),
    Scan(Ry, 69_000),
    Tone(WHITE_HZ, 4500),
    Tone(LEADER_HZ, 1500),
    Scan(By, 69_000),
];
const R24: [Seg; 9] = [
    Tone(SYNC_HZ, 6000),
    Tone(BLACK_HZ, 2000),
    Scan(Y, 92_000),
    Tone(BLACK_HZ, 3000),
    Tone(LEADER_HZ, 1000),
    Scan(Ry, 46_000),
    Tone(WHITE_HZ, 3000),
    Tone(LEADER_HZ, 1000),
    Scan(By, 46_000),
];
const fn pd(scan: u32) -> [Seg; 6] {
    [Tone(SYNC_HZ, 20_000), Tone(BLACK_HZ, 2080), Scan(Y, scan), Scan(Ry, scan), Scan(By, scan), Scan(Y2, scan)]
}
const PD50: [Seg; 6] = pd(91_520);
const PD160: [Seg; 6] = pd(195_584);
const PD180: [Seg; 6] = pd(183_040);
const PD240: [Seg; 6] = pd(244_480);
const PD290: [Seg; 6] = pd(228_800);
/// Wraase SC2: sync, porch, then red, green, blue straight on.
const fn sc2(scan: u32) -> [Seg; 5] {
    [Tone(SYNC_HZ, 5522), Tone(BLACK_HZ, 500), Scan(R, scan), Scan(G, scan), Scan(B, scan)]
}
const SC2_60: [Seg; 5] = sc2(78_128);
const SC2_120: [Seg; 5] = sc2(156_500);
const SC2_180: [Seg; 5] = sc2(235_000);
/// Pasokon: sync, then red, green, blue, each after a gap; P5 and P7 are P3 slowed 1.5 and 2 times.
const fn pasokon(sync: u32, gap: u32, scan: u32) -> [Seg; 8] {
    [Tone(SYNC_HZ, sync), Tone(BLACK_HZ, gap), Scan(R, scan), Tone(BLACK_HZ, gap), Scan(G, scan), Tone(BLACK_HZ, gap), Scan(B, scan), Tone(BLACK_HZ, gap)]
}
const P3: [Seg; 8] = pasokon(5208, 1042, 133_333);
const P5: [Seg; 8] = pasokon(7813, 1563, 200_000);
const P7: [Seg; 8] = pasokon(10_417, 2083, 266_667);

pub static ROBOT36: Mode = Mode { name: "Robot 36", vis: 8, frames: 240, lines: 240, layout: Layout::Robot, lead: &[], even: &R36_EVEN, odd: &R36_ODD };
pub static MARTIN1: Mode = Mode { name: "Martin M1", vis: 44, frames: 256, lines: 256, layout: Layout::Rgb, lead: &[], even: &M1, odd: &M1 };
pub static SCOTTIE1: Mode = Mode { name: "Scottie S1", vis: 60, frames: 256, lines: 256, layout: Layout::Rgb, lead: &S1_LEAD, even: &S1, odd: &S1 };
pub static PD90_MODE: Mode = Mode { name: "PD90", vis: 99, frames: 128, lines: 256, layout: Layout::Pd, lead: &[], even: &PD90, odd: &PD90 };
pub static PD120_MODE: Mode = Mode { name: "PD120", vis: 95, frames: 248, lines: 248, layout: Layout::Pd, lead: &[], even: &PD120, odd: &PD120 };

pub static MARTIN2: Mode = Mode { name: "Martin M2", vis: 40, frames: 256, lines: 256, layout: Layout::Rgb, lead: &[], even: &M2, odd: &M2 };
pub static SCOTTIE2: Mode = Mode { name: "Scottie S2", vis: 56, frames: 256, lines: 256, layout: Layout::Rgb, lead: &S1_LEAD, even: &S2, odd: &S2 };
pub static SCOTTIE_DX: Mode = Mode { name: "Scottie DX", vis: 76, frames: 256, lines: 256, layout: Layout::Rgb, lead: &S1_LEAD, even: &SDX, odd: &SDX };
pub static ROBOT72: Mode = Mode { name: "Robot 72", vis: 12, frames: 240, lines: 240, layout: Layout::Yuv, lead: &[], even: &R72, odd: &R72 };
pub static ROBOT24: Mode = Mode { name: "Robot 24", vis: 4, frames: 120, lines: 120, layout: Layout::Yuv, lead: &[], even: &R24, odd: &R24 };
pub static PD50_MODE: Mode = Mode { name: "PD50", vis: 93, frames: 128, lines: 256, layout: Layout::Pd, lead: &[], even: &PD50, odd: &PD50 };
pub static PD160_MODE: Mode = Mode { name: "PD160", vis: 98, frames: 200, lines: 200, layout: Layout::Pd, lead: &[], even: &PD160, odd: &PD160 };
pub static PD180_MODE: Mode = Mode { name: "PD180", vis: 96, frames: 248, lines: 248, layout: Layout::Pd, lead: &[], even: &PD180, odd: &PD180 };
pub static PD240_MODE: Mode = Mode { name: "PD240", vis: 97, frames: 248, lines: 248, layout: Layout::Pd, lead: &[], even: &PD240, odd: &PD240 };
pub static PD290_MODE: Mode = Mode { name: "PD290", vis: 94, frames: 308, lines: 256, layout: Layout::Pd, lead: &[], even: &PD290, odd: &PD290 };
pub static WRAASE60: Mode = Mode { name: "SC2-60", vis: 59, frames: 256, lines: 256, layout: Layout::Rgb, lead: &[], even: &SC2_60, odd: &SC2_60 };
pub static WRAASE120: Mode = Mode { name: "SC2-120", vis: 63, frames: 256, lines: 256, layout: Layout::Rgb, lead: &[], even: &SC2_120, odd: &SC2_120 };
pub static WRAASE180: Mode = Mode { name: "SC2-180", vis: 55, frames: 256, lines: 256, layout: Layout::Rgb, lead: &[], even: &SC2_180, odd: &SC2_180 };
pub static PASOKON3: Mode = Mode { name: "Pasokon P3", vis: 113, frames: 496, lines: 248, layout: Layout::Rgb, lead: &[], even: &P3, odd: &P3 };
pub static PASOKON5: Mode = Mode { name: "Pasokon P5", vis: 114, frames: 496, lines: 248, layout: Layout::Rgb, lead: &[], even: &P5, odd: &P5 };
pub static PASOKON7: Mode = Mode { name: "Pasokon P7", vis: 115, frames: 496, lines: 248, layout: Layout::Rgb, lead: &[], even: &P7, odd: &P7 };

/// Every mode, in the order the radio lists them: Ferrite's five first (their places kept), then SpaceOdyssey950's.
pub static MODES: [&Mode; 21] = [
    &ROBOT36,
    &MARTIN1,
    &SCOTTIE1,
    &PD90_MODE,
    &PD120_MODE,
    &PD180_MODE,
    &ROBOT72,
    &ROBOT24,
    &MARTIN2,
    &SCOTTIE2,
    &SCOTTIE_DX,
    &PD50_MODE,
    &PD160_MODE,
    &PD240_MODE,
    &PD290_MODE,
    &WRAASE60,
    &WRAASE120,
    &WRAASE180,
    &PASOKON3,
    &PASOKON5,
    &PASOKON7,
];

impl Mode {
    pub fn by_vis(vis: u8) -> Option<&'static Mode> {
        MODES.iter().copied().find(|m| m.vis == vis)
    }

    pub fn frame(&self, f: u16) -> &'static [Seg] {
        if f % 2 == 1 { self.odd } else { self.even }
    }

    /// One frame's length, µs (even and odd are the same length).
    pub fn frame_us(&self) -> u32 {
        self.even.iter().map(|s| s.us()).sum()
    }

    pub fn lead_us(&self) -> u32 {
        self.lead.iter().map(|s| s.us()).sum()
    }

    /// The whole transmission after the VIS, µs.
    pub fn image_us(&self) -> u32 {
        self.lead_us() + self.frame_us() * self.frames as u32
    }

    /// The sync in a frame: its start, µs from the frame's start, and its length.
    pub fn sync(&self) -> (u32, u32) {
        let mut at = 0;
        for s in self.even {
            if let Tone(SYNC_HZ, us) = *s {
                return (at, us);
            }
            at += s.us();
        }
        (0, 0)
    }

    /// The image lines frame `f` gives (PD90: two; Robot 36: two on odd frames, none on even; a mode taller than
    /// its lines: one on the frames kept, none on the others).
    pub fn lines_of(&self, f: u16) -> core::ops::Range<u16> {
        match self.layout {
            Layout::Robot if f % 2 == 1 => f - 1..f + 1,
            Layout::Robot => f..f,
            Layout::Rgb | Layout::Yuv | Layout::Pd if self.lines < self.frames => {
                // frame f gives line y when the next frame starts a new line: lines spread evenly over frames
                let (l, n) = (self.lines as u32, self.frames as u32);
                let (a, b) = (f as u32 * l / n, (f as u32 + 1) * l / n);
                if b > a { a as u16..a as u16 + 1 } else { a as u16..a as u16 }
            }
            Layout::Rgb | Layout::Yuv => f..f + 1,
            Layout::Pd if self.lines == self.frames => f..f + 1,
            Layout::Pd => 2 * f..2 * f + 2,
        }
    }

    /// The picture's height as sent: PD modes send two lines a frame, the others one.
    pub fn sent_lines(&self) -> u16 {
        match self.layout {
            Layout::Pd => 2 * self.frames,
            _ => self.frames,
        }
    }

    /// The sent lines that make image line `y` (the receiver averages them): one, or two for PD120's kind.
    pub fn rows_of(&self, y: u16) -> (u16, u16) {
        match self.layout {
            Layout::Pd if self.lines == 2 * self.frames => (y, y),
            Layout::Pd | Layout::Rgb | Layout::Yuv => {
                // the frame that gives line y
                let f = if self.lines < self.frames {
                    ((y as u32 + 1) * self.frames as u32).div_ceil(self.lines as u32) as u16 - 1
                } else {
                    y
                };
                if self.layout == Layout::Pd { (2 * f, 2 * f + 1) } else { (f, f) }
            }
            Layout::Robot => (y, y),
        }
    }
}

/// The VIS header (leader, break, leader, start bit, 7 data bits LSB first, even parity, stop bit) as tones.
pub fn vis_tones(vis: u8) -> [Seg; 13] {
    let mut t = [Tone(LEADER_HZ, 300_000), Tone(SYNC_HZ, 10_000), Tone(LEADER_HZ, 300_000), Tone(SYNC_HZ, 30_000), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(0, 0), Tone(SYNC_HZ, 30_000)];
    let bit = |b: bool| Tone(if b { VIS_ONE_HZ } else { VIS_ZERO_HZ }, 30_000);
    for k in 0..7 {
        t[4 + k] = bit(vis >> k & 1 != 0);
    }
    t[11] = bit((vis & 0x7F).count_ones() % 2 == 1);
    t
}

/// The VIS header's length, µs: from the first leader to the end of the stop bit.
pub const VIS_US: u32 = 300_000 + 10_000 + 300_000 + 30_000 * 10;

//! The SSTV auto start. Two ways a picture starts a recording:
//!
//! 1. The decoder reads its VIS header ([`usstv::Decoder::receiving`] turns to the mode): the usual way.
//! 2. The VIS was missed (the satellite low and noisy as it started, or tuned in mid-picture): [`SyncTrain`] watches
//!    the line syncs, 1200 Hz pulses of the mode's length at the mode's line period. Five of them in step (four
//!    intervals, a missed pulse allowed) name the mode; the caller then starts the decoder on it
//!    ([`usstv::Decoder::force`]) and records. Noise doesn't make evenly spaced pulses of one length, so an open
//!    squelch doesn't start it.
//!
//! The recording stops a second after the decoder's picture ends (complete, or the signal gone), when no line sync
//! has been heard for three of the mode's lines (the satellite gone, or a forced picture's end: a picture started
//! by its syncs mid-way has fewer lines left than the decoder counts on), or at the mode's length and ten seconds
//! past, whichever comes first.

use usstv::mode::{Mode, MODES, SYNC_HZ};

/// A bin's frequency this close to 1200 Hz is sync.
const NEAR_HZ: f32 = 150.0;
/// Pulse lengths that can be a line sync (ms): Martin M1's 4.9 to PD's 20; the VIS start and stop bits (30) can't.
const MIN_PULSE: u16 = 3;
const MAX_PULSE: u16 = 25;
/// Intervals in step that name a mode.
const NEED: usize = 4;
/// Pulses kept.
const KEEP: usize = 8;

/// Line syncs in step: fed the frequency of each 1 ms (the decoder's VIS bins).
pub struct SyncTrain {
    ms: u32,
    run: u16,
    run_start: u32,
    /// Pulses as (start ms, length ms), newest last.
    pulses: [(u32, u16); KEEP],
    n: usize,
    /// When the last pulse that could be a sync ended, and its length.
    last: u32,
    last_len: u16,
}

impl Default for SyncTrain {
    fn default() -> Self {
        SyncTrain::new()
    }
}

impl SyncTrain {
    pub const fn new() -> SyncTrain {
        SyncTrain { ms: 0, run: 0, run_start: 0, pulses: [(0, 0); KEEP], n: 0, last: 0, last_len: 0 }
    }

    pub fn reset(&mut self) {
        *self = SyncTrain { ms: self.ms, last: self.ms, ..SyncTrain::new() };
    }

    /// One millisecond's frequency (Hz). Returns the mode when a train of its syncs is found.
    pub fn bin(&mut self, hz: f32) -> Option<&'static Mode> {
        let sync = (hz - SYNC_HZ as f32).abs() < NEAR_HZ;
        let mut found = None;
        if sync {
            if self.run == 0 {
                self.run_start = self.ms;
            }
            self.run = self.run.saturating_add(1);
        } else if self.run > 0 {
            let len = self.run;
            self.run = 0;
            if (MIN_PULSE..=MAX_PULSE).contains(&len) {
                (self.last, self.last_len) = (self.ms, len);
                found = self.pulse(self.run_start, len);
            }
        }
        self.ms = self.ms.wrapping_add(1);
        found
    }

    /// The pulse that ended this millisecond, if one did: its length (ms).
    pub fn just_ended(&self) -> Option<u16> {
        (self.ms.wrapping_sub(self.last) == 1).then_some(self.last_len)
    }

    fn pulse(&mut self, start: u32, len: u16) -> Option<&'static Mode> {
        if self.n == KEEP {
            self.pulses.copy_within(1.., 0);
            self.n -= 1;
        }
        self.pulses[self.n] = (start, len);
        self.n += 1;
        let found = self.check();
        if found.is_some() {
            self.n = 0;
        }
        found
    }

    /// The mode whose period and sync length the newest pulses keep to, the closest if more than one does.
    fn check(&self) -> Option<&'static Mode> {
        if self.n < NEED + 1 {
            return None;
        }
        // the best: fewest pulses missed (Robot 72's syncs are Robot 36's every other), then the closest
        let mut best: Option<(&'static Mode, u32, f32)> = None;
        'modes: for &m in MODES.iter() {
            let period = m.frame_us() as f32 / 1000.0;
            let tol = (0.01 * period).max(3.0);
            let p = &self.pulses[self.n - NEED - 1..self.n];
            let (mut err, mut missed) = (0.0, 0u32);
            for w in p.windows(2) {
                let (a, b) = (w[0], w[1]);
                if !sync_len_ok(m, a.1) || !sync_len_ok(m, b.1) {
                    continue 'modes;
                }
                let d = b.0.wrapping_sub(a.0) as f32;
                // rounded to the nearest whole number of lines (no `round` in core)
                let k = ((d / period + 0.5) as u32) as f32;
                if !(1.0..=2.0).contains(&k) {
                    continue 'modes;
                }
                let e = (d - k * period).abs();
                if e > tol * k {
                    continue 'modes;
                }
                err += e / period;
                missed += k as u32 - 1;
            }
            if best.is_none_or(|(_, bm, be)| (missed, err) < (bm, be)) {
                best = Some((m, missed, err));
            }
        }
        best.map(|(m, _, _)| m)
    }
}

/// A pulse `len` ms long can be `m`'s line sync.
fn sync_len_ok(m: &Mode, len: u16) -> bool {
    let sync_ms = m.sync().1 as f32 / 1000.0;
    (len as f32 - sync_ms).abs() <= (0.4 * sync_ms).max(2.0)
}

/// What the caller does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The decoder read a VIS: start recording `mode`.
    Start(&'static Mode),
    /// A train of syncs named `mode` with no VIS: start the decoder on it (`force`) and record.
    Force(&'static Mode),
    /// The picture is over: finish the recording.
    Stop,
}

/// A second of no picture ends a recording.
pub const TAIL_MS: u32 = 1000;
/// Past the mode's length, this much more and it stops anyway.
pub const OVER_MS: u32 = 10_000;

/// The auto start's state, stepped every millisecond.
#[derive(Default)]
pub struct SstvAuto {
    train: SyncTrain,
    /// The mode being recorded and the ms it has run.
    rec: Option<(&'static Mode, u32)>,
    quiet: u32,
    /// The decoder's picture seen during this recording (a forced one shows up a moment later).
    seen: bool,
    /// Milliseconds since the last pulse of the mode's sync length.
    since_sync: u32,
}

impl SstvAuto {
    pub const fn new() -> SstvAuto {
        SstvAuto { train: SyncTrain::new(), rec: None, quiet: 0, seen: false, since_sync: 0 }
    }

    pub fn recording(&self) -> Option<&'static Mode> {
        self.rec.map(|(m, _)| m)
    }

    /// One millisecond: what the decoder is receiving now, and this ms's frequency.
    pub fn tick(&mut self, receiving: Option<&'static Mode>, hz: f32) -> Option<Action> {
        match self.rec {
            None => {
                if let Some(m) = receiving {
                    self.begin(m, true);
                    return Some(Action::Start(m));
                }
                if let Some(m) = self.train.bin(hz) {
                    self.begin(m, false);
                    return Some(Action::Force(m));
                }
                None
            }
            Some((m, ms)) => {
                self.rec = Some((m, ms + 1));
                let _ = self.train.bin(hz);
                self.since_sync += 1;
                if self.train.just_ended().is_some_and(|len| sync_len_ok(m, len)) {
                    self.since_sync = 0;
                }
                if receiving.is_some() {
                    self.seen = true;
                    self.quiet = 0;
                } else {
                    self.quiet += 1;
                }
                let over = ms + 1 > m.image_us() / 1000 + OVER_MS;
                // no syncs for three lines (and the tail's second): the picture has gone
                let lost = self.since_sync >= 3 * m.frame_us() / 1000 + TAIL_MS;
                if self.quiet >= TAIL_MS || over || lost {
                    self.rec = None;
                    self.train.reset();
                    return Some(Action::Stop);
                }
                None
            }
        }
    }

    fn begin(&mut self, m: &'static Mode, vis: bool) {
        self.rec = Some((m, 0));
        self.quiet = 0;
        self.since_sync = 0;
        self.seen = vis;
        self.train.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use usstv::mode::{MARTIN1, PD120_MODE, PD90_MODE, ROBOT36, SCOTTIE1, VIS_US};
    use usstv::rx::Demod;
    use usstv::tx::{Encoder, Picture};

    struct Bars;
    impl Picture for Bars {
        fn rgb(&mut self, x: usize, y: usize) -> (u8, u8, u8) {
            ((x * 255 / 320) as u8, (y * 255 / 256) as u8, ((x + y) % 256) as u8)
        }
    }

    /// A mode's picture at 24 kHz with its VIS cut off, from `skip_s` seconds into the picture.
    fn no_vis(mode: &'static Mode, skip_s: f32) -> Vec<i16> {
        let mut e = Encoder::new(mode, 24_000, 12_000);
        let cut = (VIS_US as u64 * 24 / 1000) as usize + (skip_s * 24_000.0) as usize;
        let mut v = vec![];
        while let Some(x) = e.next(&mut Bars) {
            v.push(x);
        }
        v.split_off(cut.min(v.len()))
    }

    /// Feeds samples through a discriminator in 1 ms bins; the first mode found and when (s).
    fn find(x: &[i16]) -> Option<(&'static Mode, f32)> {
        let mut d = Demod::new(24_000);
        let mut t = SyncTrain::new();
        let (mut acc, mut n) = (0.0, 0);
        for (i, &s) in x.iter().enumerate() {
            acc += d.step(s);
            n += 1;
            if n == 24 {
                if let Some(m) = t.bin(acc / 24.0) {
                    return Some((m, i as f32 / 24_000.0));
                }
                (acc, n) = (0.0, 0);
            }
        }
        None
    }

    #[test]
    fn each_mode_is_found_from_its_syncs() {
        let _ = (&MARTIN1, &SCOTTIE1, &PD90_MODE, &PD120_MODE);
        for &m in MODES.iter() {
            let (found, at) = find(&no_vis(m, 3.0)).unwrap_or_else(|| panic!("{} not found", m.name));
            assert_eq!(found.name, m.name);
            // five syncs (a missed one allowed): about 5 frames, 6 s for Scottie DX's second-long frames
            assert!(at < 3.0 + 6.0 * m.frame_us() as f32 / 1e6, "{}: {at} s", m.name);
        }
    }

    /// White noise, as an open squelch gives.
    fn noise(secs: f32, seed: u32) -> Vec<i16> {
        let mut s = seed;
        (0..(24_000.0 * secs) as usize)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as i32 >> 18) as i16
            })
            .collect()
    }

    #[test]
    fn noise_never_starts_it() {
        for seed in [1, 7, 12345, 99] {
            assert_eq!(find(&noise(60.0, seed)), None, "seed {seed}");
        }
    }

    #[test]
    fn a_noisy_picture_is_still_found() {
        let mut x = no_vis(&ROBOT36, 2.0);
        for (a, b) in x.iter_mut().zip(noise(40.0, 3)) {
            *a = a.saturating_add(b / 2);
        }
        assert_eq!(find(&x).map(|f| f.0.name), Some("Robot 36"));
    }

    /// Robot 36's frequency at `ms`: a 9 ms sync every 150 ms, picture between.
    fn r36(ms: u32) -> f32 {
        if ms % 150 < 9 { 1200.0 } else { 1500.0 + (ms % 7) as f32 * 100.0 }
    }

    #[test]
    fn the_auto_start_starts_and_stops() {
        let mut a = SstvAuto::new();
        // the decoder reads a VIS
        assert_eq!(a.tick(Some(&ROBOT36), 1900.0), Some(Action::Start(&ROBOT36)));
        for ms in 0..36_000 {
            assert_eq!(a.tick(Some(&ROBOT36), r36(ms)), None);
        }
        // the picture ends: a second later it stops
        for _ in 0..TAIL_MS - 1 {
            assert_eq!(a.tick(None, 1900.0), None);
        }
        assert_eq!(a.tick(None, 1900.0), Some(Action::Stop));
        assert_eq!(a.recording(), None);
    }

    #[test]
    fn a_stuck_picture_stops_at_its_length() {
        let mut a = SstvAuto::new();
        a.tick(Some(&ROBOT36), 1900.0);
        let limit = ROBOT36.image_us() / 1000 + OVER_MS;
        let mut stopped = None;
        for ms in 0..limit + 5 {
            if a.tick(Some(&ROBOT36), r36(ms)) == Some(Action::Stop) {
                stopped = Some(ms);
                break;
            }
        }
        assert_eq!(stopped, Some(limit));
    }

    /// A discriminator's reading on noise: anywhere 500 to 2600 Hz, a new value each ms.
    fn rand_hz(ms: u32) -> f32 {
        let mut x = ms.wrapping_mul(2_654_435_761) ^ 0x9E37_79B9;
        x ^= x >> 15;
        x = x.wrapping_mul(0x2C1B_3C6D);
        x ^= x >> 12;
        500.0 + (x % 2100) as f32
    }

    #[test]
    fn the_signal_going_stops_it() {
        let mut a = SstvAuto::new();
        a.tick(Some(&ROBOT36), 1900.0);
        for ms in 0..10_000 {
            assert_eq!(a.tick(Some(&ROBOT36), r36(ms)), None);
        }
        // the satellite sets: noise, and the decoder still counting lines
        let mut stopped = None;
        for ms in 0..5000 {
            if a.tick(Some(&ROBOT36), rand_hz(ms)) == Some(Action::Stop) {
                stopped = Some(ms);
                break;
            }
        }
        // three lines (450 ms) and the tail's second, from the last sync (91 ms before the noise began)
        assert_eq!(stopped, Some(450 + TAIL_MS - 91));
    }
}

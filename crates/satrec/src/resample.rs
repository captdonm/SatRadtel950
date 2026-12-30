//! The decoders' 24 kHz samples to a recording's rate: a polyphase FIR (up by L, low-pass, down by M) with the
//! taps from [`crate::fir`]. 24 kHz to 8 kHz is a plain 3:1 decimation (L = 1); to 5 kHz, 5/24.
//!
//! Cost on the radio: 48 taps at 8 kHz (384 k multiply-adds a second), or 96 at 5 kHz (480 k): well under 1 % of the
//! Cortex-M4 at 240 MHz.

use crate::fir;
use crate::Codec;

/// The rate the decoders run at, and so the recorder's input.
pub const IN_RATE: u32 = 24_000;

/// The most taps a phase has (the history's length).
const MAX_TAPS: usize = {
    let a = if fir::TO_5K_TAPS > fir::TO_8K_TAPS { fir::TO_5K_TAPS } else { fir::TO_8K_TAPS };
    if fir::TO_4K_TAPS > a { fir::TO_4K_TAPS } else { a }
};

pub struct Resampler {
    /// Phase-major taps (`fir`'s layout).
    taps: &'static [i16],
    n: usize,
    l: i32,
    m: i32,
    /// The history, written twice (at `i` and `i + n`) so a phase's dot product reads it straight.
    hist: [i16; 2 * MAX_TAPS],
    i: usize,
    /// Where the next output falls, in up-sampled steps past the newest input.
    pos: i32,
}

impl Resampler {
    /// The resampler for a coding's rate.
    pub fn new(codec: Codec) -> Resampler {
        let (taps, n, l, m): (&'static [i16], _, _, _) = match codec.rate() {
            8000 => (&fir::TO_8K, fir::TO_8K_TAPS, fir::TO_8K_L, fir::TO_8K_M),
            4000 => (&fir::TO_4K, fir::TO_4K_TAPS, fir::TO_4K_L, fir::TO_4K_M),
            _ => (&fir::TO_5K, fir::TO_5K_TAPS, fir::TO_5K_L, fir::TO_5K_M),
        };
        Resampler { taps, n, l: l as i32, m: m as i32, hist: [0; 2 * MAX_TAPS], i: 0, pos: 0 }
    }

    /// The rate it gives.
    pub fn out_rate(&self) -> u32 {
        IN_RATE * self.l as u32 / self.m as u32
    }

    /// One input sample; `out` gets each output sample it makes (none or one here, as M > L).
    #[inline]
    pub fn push(&mut self, x: i16, mut out: impl FnMut(i16)) {
        // newest first: hist[i] is x[n], hist[i + 1] x[n - 1], ...
        self.i = if self.i == 0 { self.n - 1 } else { self.i - 1 };
        self.hist[self.i] = x;
        self.hist[self.i + self.n] = x;
        while self.pos < self.l {
            let p = self.pos as usize;
            let h = &self.hist[self.i..self.i + self.n];
            let c = &self.taps[p * self.n..(p + 1) * self.n];
            let acc: i64 = c.iter().zip(h).map(|(&c, &v)| c as i64 * v as i64).sum();
            out(((acc + (1 << 14)) >> 15).clamp(i16::MIN as i64, i16::MAX as i64) as i16);
            self.pos += self.m;
        }
        self.pos -= self.l;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(codec: Codec, hz: f32, secs: f32) -> Vec<i16> {
        let mut r = Resampler::new(codec);
        let n = (IN_RATE as f32 * secs) as usize;
        let mut out = vec![];
        for i in 0..n {
            let x = (12000.0 * (core::f32::consts::TAU * hz * i as f32 / IN_RATE as f32).sin()) as i16;
            r.push(x, |y| out.push(y));
        }
        out
    }

    /// The level (RMS) past the filter's start-up.
    fn rms(v: &[i16]) -> f32 {
        let v = &v[v.len() / 4..];
        (v.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt() as f32
    }

    /// The strongest frequency, by a coarse DFT scan.
    fn peak_hz(v: &[i16], rate: f32) -> f32 {
        let v = &v[v.len() / 4..];
        let mut best = (0.0, 0.0);
        for f in (100..(rate as i32 / 2)).step_by(10) {
            let w = core::f32::consts::TAU * f as f32 / rate;
            let (mut re, mut im) = (0f32, 0f32);
            for (i, &x) in v.iter().enumerate() {
                re += x as f32 * (w * i as f32).cos();
                im += x as f32 * (w * i as f32).sin();
            }
            let p = re * re + im * im;
            if p > best.1 {
                best = (f as f32, p);
            }
        }
        best.0
    }

    #[test]
    fn rates_are_right() {
        assert_eq!(Resampler::new(Codec::Ulaw8k).out_rate(), 8000);
        assert_eq!(Resampler::new(Codec::Adpcm8k).out_rate(), 8000);
        assert_eq!(Resampler::new(Codec::Adpcm5k).out_rate(), 5000);
        assert_eq!(Resampler::new(Codec::Adpcm4k).out_rate(), 4000);
        assert_eq!(run(Codec::Adpcm4k, 1000.0, 1.0).len(), 4000);
        // R10: voice at 4 kHz keeps speech (1 kHz, 1.5 kHz at full level) and keeps out what would fold back
        let lvl = |hz| rms(&run(Codec::Adpcm4k, hz, 0.5));
        let full = lvl(1000.0);
        assert!(lvl(1500.0) > full * 0.95, "1.5 kHz kept");
        assert!(lvl(2600.0) < full * 0.01, "2.6 kHz (folding to 1.4 kHz) under -40 dB");
        assert!(lvl(3500.0) < full * 0.01, "3.5 kHz (folding to 500 Hz) under -40 dB");
        assert_eq!(run(Codec::Adpcm8k, 1000.0, 1.0).len(), 8000);
        assert_eq!(run(Codec::Adpcm5k, 1000.0, 1.0).len(), 5000);
    }

    #[test]
    fn sstv_tones_pass_at_8k() {
        // sync, black, white, leader and the VIS bits
        for hz in [1100.0, 1200.0, 1300.0, 1500.0, 1900.0, 2300.0] {
            let y = run(Codec::Ulaw8k, hz, 0.5);
            let level = rms(&y) / (12000.0 / 2f32.sqrt());
            assert!((0.95..1.05).contains(&level), "{hz} Hz: level {level}");
            assert!((peak_hz(&y, 8000.0) - hz).abs() <= 10.0, "{hz} Hz");
        }
    }

    #[test]
    fn voice_passes_at_5k() {
        for hz in [300.0, 1000.0, 2000.0] {
            let y = run(Codec::Adpcm5k, hz, 0.5);
            let level = rms(&y) / (12000.0 / 2f32.sqrt());
            assert!((0.88..1.12).contains(&level), "{hz} Hz: level {level}");
            assert!((peak_hz(&y, 5000.0) - hz).abs() <= 10.0, "{hz} Hz");
        }
    }

    #[test]
    fn what_would_fold_back_is_cut() {
        // above the new rate's half: it would land on top of the wanted audio
        let y = run(Codec::Ulaw8k, 5000.0, 0.5);
        assert!(rms(&y) < 12000.0 * 0.0015, "5 kHz into 8 kHz: {}", rms(&y));
        let y = run(Codec::Adpcm5k, 3200.0, 0.5);
        assert!(rms(&y) < 12000.0 * 0.003, "3.2 kHz into 5 kHz: {}", rms(&y));
    }
}

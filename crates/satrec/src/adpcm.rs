//! IMA ADPCM, 4 bits a sample, in blocks of one flash page: a block's first 4 bytes are its starting predictor
//! (i16, little end) and step index, so every block decodes on its own (a lost or cut block costs only itself);
//! the other 252 bytes hold 504 samples, the low nibble first.

use crate::PAGE;

/// The block's head: predictor (2), step index (1), zero (1).
pub const BLOCK_HEAD: usize = 4;
/// Samples a block.
pub const SAMPLES_PER_BLOCK: usize = (PAGE as usize - BLOCK_HEAD) * 2;

const INDEX: [i8; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

pub(crate) const STEP: [i16; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209,
    230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749,
    3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385,
    24623, 27086, 29794, 32767,
];

/// The highest step index: a block head with more is not a block (an erased page reads 0xFF).
pub const MAX_INDEX: u8 = 88;

/// The coder's state, the same on both sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub pred: i16,
    pub index: u8,
}

impl State {
    /// One sample to its 4-bit code, the state stepped as the decoder will.
    pub fn encode(&mut self, x: i16) -> u8 {
        let step = STEP[self.index as usize] as i32;
        let mut diff = x as i32 - self.pred as i32;
        let mut code = 0u8;
        if diff < 0 {
            code = 8;
            diff = -diff;
        }
        // the decoder's reconstruction, built bit by bit as it will build it
        let mut delta = step >> 3;
        if diff >= step {
            code |= 4;
            diff -= step;
            delta += step;
        }
        if diff >= step >> 1 {
            code |= 2;
            diff -= step >> 1;
            delta += step >> 1;
        }
        if diff >= step >> 2 {
            code |= 1;
            delta += step >> 2;
        }
        self.apply(code, delta);
        code
    }

    /// One 4-bit code back to a sample.
    pub fn decode(&mut self, code: u8) -> i16 {
        let step = STEP[self.index as usize] as i32;
        let mut delta = step >> 3;
        if code & 4 != 0 {
            delta += step;
        }
        if code & 2 != 0 {
            delta += step >> 1;
        }
        if code & 1 != 0 {
            delta += step >> 2;
        }
        self.apply(code, delta);
        self.pred
    }

    fn apply(&mut self, code: u8, delta: i32) {
        let p = if code & 8 != 0 { self.pred as i32 - delta } else { self.pred as i32 + delta };
        self.pred = p.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        self.index = (self.index as i32 + INDEX[(code & 15) as usize] as i32).clamp(0, MAX_INDEX as i32) as u8;
    }

    /// A block's head.
    pub fn head(&self) -> [u8; BLOCK_HEAD] {
        let p = self.pred.to_le_bytes();
        [p[0], p[1], self.index, 0]
    }

    /// The state a block starts from, if its head is one.
    pub fn from_head(h: &[u8]) -> Option<State> {
        let index = h[2];
        (index <= MAX_INDEX && h[3] == 0).then(|| State { pred: i16::from_le_bytes([h[0], h[1]]), index })
    }
}

/// Decodes one block (a page) into `out`, `n` samples (a block may be the last, part full).
pub fn decode_block(block: &[u8], n: usize, out: &mut [i16]) -> Option<usize> {
    let mut s = State::from_head(&block[..BLOCK_HEAD])?;
    let n = n.min(SAMPLES_PER_BLOCK).min(out.len());
    for (i, o) in out.iter_mut().take(n).enumerate() {
        let b = block[BLOCK_HEAD + i / 2];
        let code = if i % 2 == 0 { b & 15 } else { b >> 4 };
        *o = s.decode(code);
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, rate: f32, n: usize, amp: f32) -> Vec<i16> {
        (0..n).map(|i| (amp * (core::f32::consts::TAU * hz * i as f32 / rate).sin()) as i16).collect()
    }

    fn snr_db(a: &[i16], b: &[i16]) -> f32 {
        let (mut s, mut e) = (0f64, 0f64);
        for (&x, &y) in a.iter().zip(b) {
            s += (x as f64).powi(2);
            e += (x as f64 - y as f64).powi(2);
        }
        (10.0 * (s / e.max(1.0)).log10()) as f32
    }

    #[test]
    fn a_tone_comes_back_clean() {
        let x = sine(1700.0, 8000.0, 8000, 12000.0);
        let mut enc = State::default();
        let codes: Vec<u8> = x.iter().map(|&s| enc.encode(s)).collect();
        let mut dec = State::default();
        let y: Vec<i16> = codes.iter().map(|&c| dec.decode(c)).collect();
        // the first few ms settle the step size; 4-bit ADPCM on a pure tone this high gives about 18 dB (2300 Hz
        // about 16.5, 1200 Hz about 21): SSTV is FM, read from the tone's frequency, so it decodes cleanly at that
        // (the play tests decode PD120 recorded this way)
        let snr = snr_db(&x[200..], &y[200..]);
        assert!(snr > 17.5, "SNR {snr} dB");
    }

    #[test]
    fn a_block_decodes_on_its_own() {
        let x = sine(900.0, 5000.0, SAMPLES_PER_BLOCK * 3, 9000.0);
        let mut enc = State::default();
        let mut blocks = vec![];
        for chunk in x.chunks(SAMPLES_PER_BLOCK) {
            let mut b = vec![0xFFu8; PAGE as usize];
            b[..BLOCK_HEAD].copy_from_slice(&enc.head());
            for (i, &s) in chunk.iter().enumerate() {
                let c = enc.encode(s);
                let byte = &mut b[BLOCK_HEAD + i / 2];
                *byte = if i % 2 == 0 { (*byte & 0xF0) | c } else { (*byte & 0x0F) | (c << 4) };
            }
            blocks.push(b);
        }
        // the third block alone
        let mut out = [0i16; SAMPLES_PER_BLOCK];
        assert_eq!(decode_block(&blocks[2], SAMPLES_PER_BLOCK, &mut out), Some(SAMPLES_PER_BLOCK));
        assert!(snr_db(&x[SAMPLES_PER_BLOCK * 2..], &out) > 17.5);
    }

    #[test]
    fn an_erased_page_is_no_block() {
        assert_eq!(State::from_head(&[0xFF; 4]), None);
        let mut out = [0i16; 8];
        assert_eq!(decode_block(&[0xFF; 256], 8, &mut out), None);
    }

    #[test]
    fn full_scale_does_not_wrap() {
        let x: Vec<i16> = (0..2000).map(|i| if (i / 20) % 2 == 0 { i16::MAX } else { i16::MIN }).collect();
        let (mut e, mut d) = (State::default(), State::default());
        for &s in &x {
            let y = d.decode(e.encode(s));
            assert_eq!(e, d);
            let _ = y;
        }
    }
}


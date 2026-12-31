//! W8CPT-SpaceOdyssey950 (R16): IMA-style ADPCM at 3 bits a sample, for voice: a third more recording time than
//! 4 bits for a little more hiss. Blocks of one flash page as [`crate::adpcm`]'s: the same 4-byte head (predictor,
//! step index, zero), then 252 bytes of 3-bit codes, low bits first, one after another across byte boundaries: 672
//! samples. A code: bit 2 the sign, bits 1 and 0 the size (step, half a step), a quarter step always added.

use crate::adpcm::{State, BLOCK_HEAD, STEP};
use crate::PAGE;

/// Samples a block.
pub const SAMPLES_PER_BLOCK: usize = (PAGE as usize - BLOCK_HEAD) * 8 / 3;

const INDEX: [i8; 4] = [-1, -1, 1, 2];
const MAX_INDEX: i32 = STEP.len() as i32 - 1;

/// One sample to its 3-bit code, the state stepped as the decoder will.
pub fn encode(s: &mut State, x: i16) -> u8 {
    let step = STEP[s.index as usize] as i32;
    let mut diff = x as i32 - s.pred as i32;
    let mut code = 0u8;
    if diff < 0 {
        code = 4;
        diff = -diff;
    }
    let mut delta = step >> 2;
    if diff >= step {
        code |= 2;
        diff -= step;
        delta += step;
    }
    if diff >= step >> 1 {
        code |= 1;
        delta += step >> 1;
    }
    apply(s, code, delta);
    code
}

/// One 3-bit code back to a sample.
pub fn decode(s: &mut State, code: u8) -> i16 {
    let step = STEP[s.index as usize] as i32;
    let mut delta = step >> 2;
    if code & 2 != 0 {
        delta += step;
    }
    if code & 1 != 0 {
        delta += step >> 1;
    }
    apply(s, code, delta);
    s.pred
}

fn apply(s: &mut State, code: u8, delta: i32) {
    let p = if code & 4 != 0 { s.pred as i32 - delta } else { s.pred as i32 + delta };
    s.pred = p.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    s.index = (s.index as i32 + INDEX[(code & 3) as usize] as i32).clamp(0, MAX_INDEX) as u8;
}

/// Code `i` of a block's data (after the head) set to `code` (the page starts erased, all ones).
pub fn put(data: &mut [u8], i: usize, code: u8) {
    for b in 0..3 {
        let bit = i * 3 + b;
        let (byte, m) = (bit / 8, 1u8 << (bit % 8));
        if code >> b & 1 != 0 { data[byte] |= m } else { data[byte] &= !m }
    }
}

/// Code `i` of a block's data.
pub fn get(data: &[u8], i: usize) -> u8 {
    (0..3).fold(0, |c, b| {
        let bit = i * 3 + b;
        c | (data[bit / 8] >> (bit % 8) & 1) << b
    })
}

/// Decodes one block (a page) into `out`, `n` samples (a block may be the last, part full).
pub fn decode_block(block: &[u8], n: usize, out: &mut [i16]) -> Option<usize> {
    let mut s = State::from_head(&block[..BLOCK_HEAD])?;
    let n = n.min(SAMPLES_PER_BLOCK).min(out.len());
    for (i, o) in out.iter_mut().take(n).enumerate() {
        *o = decode(&mut s, get(&block[BLOCK_HEAD..], i));
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snr_db(a: &[i16], b: &[i16]) -> f32 {
        let (mut s, mut e) = (0f64, 0f64);
        for (&x, &y) in a.iter().zip(b) {
            s += (x as f64).powi(2);
            e += (x as f64 - y as f64).powi(2);
        }
        (10.0 * (s / e.max(1.0)).log10()) as f32
    }

    #[test]
    fn a_page_holds_672() {
        assert_eq!(SAMPLES_PER_BLOCK, 672);
        assert_eq!(SAMPLES_PER_BLOCK * 3 / 8, PAGE as usize - BLOCK_HEAD);
    }

    #[test]
    fn codes_pack_and_unpack() {
        let mut d = [0xFFu8; 252];
        for i in 0..SAMPLES_PER_BLOCK {
            put(&mut d, i, (i * 5 % 8) as u8);
        }
        for i in 0..SAMPLES_PER_BLOCK {
            assert_eq!(get(&d, i), (i * 5 % 8) as u8, "code {i}");
        }
    }

    /// Voice-band tones through a block and back: 3 bits keep speech's shape (about 10 dB on a tone, a bit under
    /// 4 bits' 17); the decoder follows the encoder exactly.
    #[test]
    fn a_block_comes_back() {
        let x: Vec<i16> = (0..SAMPLES_PER_BLOCK)
            .map(|i| {
                let t = i as f32 / 4000.0;
                (6000.0 * (core::f32::consts::TAU * 440.0 * t).sin() + 3000.0 * (core::f32::consts::TAU * 1100.0 * t).sin()) as i16
            })
            .collect();
        let mut enc = State::default();
        let mut block = [0xFFu8; PAGE as usize];
        block[..BLOCK_HEAD].copy_from_slice(&enc.head());
        let mut want = State::default();
        let mine: Vec<i16> = x.iter().enumerate().map(|(i, &v)| {
            let c = encode(&mut enc, v);
            put(&mut block[BLOCK_HEAD..], i, c);
            decode(&mut want, c)
        }).collect();
        let mut out = [0i16; SAMPLES_PER_BLOCK];
        assert_eq!(decode_block(&block, SAMPLES_PER_BLOCK, &mut out), Some(SAMPLES_PER_BLOCK));
        assert_eq!(&out[..], &mine[..], "the decoder follows the encoder");
        let snr = snr_db(&x[100..], &out[100..]);
        assert!(snr > 9.0, "SNR {snr} dB");
        assert_eq!(decode_block(&[0xFF; 256], 8, &mut out), None, "an erased page is no block");
    }
}

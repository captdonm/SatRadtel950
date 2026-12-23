//! G.711 u-law, 8 bits a sample: Ferrite's own coder (the cable's receive audio, `ferrite_core::rxaudio`), so the
//! radio, the simulator and Console decode recordings exactly as they decode that stream.

pub use ferrite_core::rxaudio::{ulaw_decode as decode, ulaw_encode as encode};

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip_is_close() {
        for x in (-32000i32..32000).step_by(97) {
            let y = super::decode(super::encode(x as i16)) as i32;
            // u-law keeps about 3 % of the level, at least a step near zero
            assert!((x - y).abs() <= (x.abs() / 16).max(8) , "{x} -> {y}");
        }
    }
}

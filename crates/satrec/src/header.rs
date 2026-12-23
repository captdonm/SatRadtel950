//! A recording's header: the first 64 bytes of its first page. What is known at the start is written then, with its
//! CRC; the length and the deleted mark stay erased (0xFF) until the end, or a delete, programs them, so nothing is
//! ever rewritten in place.
//!
//! | bytes | field |
//! | --- | --- |
//! | 0-3 | magic `SREC` |
//! | 4 | format (1) |
//! | 5 | coding ([`Codec`]) |
//! | 6 | kind ([`Kind`]) |
//! | 7 | SSTV mode's VIS code (0: none) |
//! | 8 | flags: bit 0 the VIS was heard (else the line syncs started it) |
//! | 9-24 | satellite, ASCII, 0-padded |
//! | 25-28 | start, UTC seconds since 1970 (0xFFFFFFFF: no GPS time) |
//! | 29-32 | CRC-32 of bytes 0-28 |
//! | 33-39 | erased |
//! | 40-43 | samples (0xFFFFFFFF until the end: a cut recording) |
//! | 44 | 0xFF kept, 0x00 deleted |

use crate::{Codec, Kind};

pub const LEN: usize = 64;
pub const MAGIC: [u8; 4] = *b"SREC";
pub const FORMAT: u8 = 1;
/// Where the samples count goes at the end.
pub const SAMPLES_AT: u32 = 40;
/// Where the deleted mark goes.
pub const DELETED_AT: u32 = 44;
/// No GPS time when it started.
pub const NO_TIME: u32 = u32::MAX;

pub const FLAG_VIS_HEARD: u8 = 1;

/// What a recording is, known when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub codec: Codec,
    pub kind: Kind,
    /// The SSTV mode's VIS code (0 for voice).
    pub vis: u8,
    pub flags: u8,
    pub sat: [u8; 16],
    pub utc: u32,
}

impl Meta {
    /// A voice recording of `sat` (its name as the satellite list shows it), started at `utc`.
    pub fn voice(sat: &str, utc: u32) -> Meta {
        Meta { codec: Codec::Adpcm5k, kind: Kind::Voice, vis: 0, flags: 0, sat: name16(sat), utc }
    }

    /// An SSTV picture in `mode`, with the coding the mode gets ([`crate::sstv_codec`]).
    pub fn sstv(mode: &usstv::Mode, vis_heard: bool, sat: &str, utc: u32) -> Meta {
        Meta {
            codec: crate::sstv_codec(mode),
            kind: Kind::Sstv,
            vis: mode.vis,
            flags: if vis_heard { FLAG_VIS_HEARD } else { 0 },
            sat: name16(sat),
            utc,
        }
    }

    /// The satellite's name.
    pub fn sat_name(&self) -> &str {
        let n = self.sat.iter().position(|&b| b == 0).unwrap_or(16);
        core::str::from_utf8(&self.sat[..n]).unwrap_or("")
    }

    /// The SSTV mode, if it is a picture.
    pub fn mode(&self) -> Option<&'static usstv::Mode> {
        (self.kind == Kind::Sstv).then(|| usstv::Mode::by_vis(self.vis)).flatten()
    }

    /// The header's first page, as programmed at the start.
    pub fn to_bytes(&self) -> [u8; LEN] {
        let mut b = [0xFFu8; LEN];
        b[0..4].copy_from_slice(&MAGIC);
        b[4] = FORMAT;
        b[5] = self.codec as u8;
        b[6] = self.kind as u8;
        b[7] = self.vis;
        b[8] = self.flags;
        b[9..25].copy_from_slice(&self.sat);
        b[25..29].copy_from_slice(&self.utc.to_le_bytes());
        let crc = ferrite_core::part::crc32(0, &b[0..29]);
        b[29..33].copy_from_slice(&crc.to_le_bytes());
        b
    }

    /// Reads a header back: `None` if it isn't one (erased, old data, a cut write).
    pub fn from_bytes(b: &[u8]) -> Option<(Meta, Tail)> {
        if b.len() < LEN || b[0..4] != MAGIC || b[4] != FORMAT {
            return None;
        }
        let crc = u32::from_le_bytes([b[29], b[30], b[31], b[32]]);
        if ferrite_core::part::crc32(0, &b[0..29]) != crc {
            return None;
        }
        let codec = Codec::from_u8(b[5])?;
        let kind = match b[6] {
            1 => Kind::Voice,
            2 => Kind::Sstv,
            _ => return None,
        };
        let mut sat = [0u8; 16];
        sat.copy_from_slice(&b[9..25]);
        let meta = Meta { codec, kind, vis: b[7], flags: b[8], sat, utc: u32::from_le_bytes([b[25], b[26], b[27], b[28]]) };
        let samples = u32::from_le_bytes([b[40], b[41], b[42], b[43]]);
        let tail = Tail { samples: (samples != u32::MAX).then_some(samples), deleted: b[44] != 0xFF };
        Some((meta, tail))
    }
}

/// What the end of a recording, or a delete, programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    /// `None`: the recording was cut (power off) before its end was written.
    pub samples: Option<u32>,
    pub deleted: bool,
}

/// A name in 16 bytes: ASCII printable kept, the rest dropped, 0-padded.
pub fn name16(s: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (o, c) in out.iter_mut().zip(s.bytes().filter(|c| (0x20..0x7F).contains(c))) {
        *o = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let m = Meta::sstv(&usstv::mode::PD120_MODE, true, "ISS", 1_798_000_000);
        let (back, tail) = Meta::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!(back, m);
        assert_eq!(tail, Tail { samples: None, deleted: false });
        assert_eq!(back.mode().unwrap().name, "PD120");
        assert_eq!(back.codec, Codec::Adpcm8k);
        assert_eq!(back.sat_name(), "ISS");
        let r = Meta::sstv(&usstv::mode::ROBOT36, false, "ISS", NO_TIME);
        assert_eq!(r.codec, Codec::Ulaw8k);
        let v = Meta::voice("SO-50 a very long satellite name", 5);
        assert_eq!(v.sat_name(), "SO-50 a very lon");
        assert_eq!(v.codec, Codec::Adpcm5k);
    }

    #[test]
    fn junk_is_no_header() {
        assert!(Meta::from_bytes(&[0xFF; LEN]).is_none());
        let mut b = Meta::voice("AO-91", 7).to_bytes();
        b[12] ^= 1;
        assert!(Meta::from_bytes(&b).is_none(), "a flipped bit fails the CRC");
    }

    #[test]
    fn the_end_and_the_delete_only_clear_bits() {
        let mut b = Meta::voice("SO-50", 9).to_bytes();
        for (i, v) in 1234u32.to_le_bytes().iter().enumerate() {
            b[SAMPLES_AT as usize + i] &= v;
        }
        b[DELETED_AT as usize] &= 0;
        let (_, t) = Meta::from_bytes(&b).unwrap();
        assert_eq!(t, Tail { samples: Some(1234), deleted: true });
    }
}

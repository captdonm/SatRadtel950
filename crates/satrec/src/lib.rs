//! # satrec: SpaceOdyssey950's pass recorder
//!
//! Records satellite passes into the SPI flash so they can be played back on the radio later (into the Robot36 app
//! for SSTV, or by ear for voice QSOs) or copied to a PC as WAV files.
//!
//! - [`resample`]: the decoders' 24 kHz audio down to 8 kHz (SSTV) or 5 kHz (voice), polyphase FIR.
//! - [`adpcm`], [`ulaw`]: the codings. SSTV short modes (Robot 36) keep 8-bit u-law at 8 kHz; long modes (PD120,
//!   PD90, Martin, Scottie) 4-bit IMA ADPCM at 8 kHz; voice 4-bit IMA ADPCM at 5 kHz.
//! - [`area`]: where recordings live: the flash regions this build gives up, joined into one space.
//! - [`header`], [`store`]: a recording is a header page (satellite, UTC, kind, coding, SSTV mode) and data pages;
//!   recordings follow each other a sector apart; deleting one marks it, Delete all erases; the recorder stops when
//!   full.
//! - [`trigger`]: the SSTV auto start: the decoder's VIS, or (the VIS missed) a train of line syncs at a mode's
//!   period.
//! - [`play`]: a recording back as samples, an SSTV one led by a made-up VIS header for its mode, and a WAV file's
//!   header for copying it to a PC.
//!
//! Everything here is plain logic over a [`flash::Flash`]: the tests run it on the PC against a simulated NOR chip.

#![cfg_attr(not(feature = "std"), no_std)]

pub mod adpcm;
pub mod adpcm3;
pub mod area;
pub mod fir;
pub mod flash;
pub mod header;
pub mod play;
pub mod resample;
pub mod store;
pub mod trigger;
pub mod ulaw;

/// A flash page: the most one program writes, and a data block's size.
pub const PAGE: u32 = 256;
/// A flash sector: the smallest erase. Recordings start on one.
pub const SECTOR: u32 = 4096;

/// How a recording's samples are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    /// 8-bit u-law at 8 kHz, 256 samples a page: SSTV's short modes (about 8 KB/s).
    Ulaw8k = 1,
    /// 4-bit IMA ADPCM at 8 kHz, 504 samples a page: SSTV's long modes (about 4 KB/s).
    Adpcm8k = 2,
    /// 4-bit IMA ADPCM at 5 kHz, 504 samples a page: voice (about 2.5 KB/s).
    Adpcm5k = 3,
    /// 4-bit IMA ADPCM at 4 kHz, 504 samples a page: voice from R10 (about 2 KB/s, about 12 minutes in all).
    Adpcm4k = 4,
    /// 3-bit ADPCM at 4 kHz, 672 samples a page: voice from R16 (about 1.5 KB/s, a third longer than 4 bits).
    Adpcm3k4 = 5,
}

impl Codec {
    pub fn from_u8(v: u8) -> Option<Codec> {
        match v {
            1 => Some(Codec::Ulaw8k),
            2 => Some(Codec::Adpcm8k),
            3 => Some(Codec::Adpcm5k),
            4 => Some(Codec::Adpcm4k),
            5 => Some(Codec::Adpcm3k4),
            _ => None,
        }
    }

    /// Samples a second.
    pub const fn rate(self) -> u32 {
        match self {
            Codec::Ulaw8k | Codec::Adpcm8k => 8000,
            Codec::Adpcm5k => 5000,
            Codec::Adpcm4k | Codec::Adpcm3k4 => 4000,
        }
    }

    /// Samples one data page holds.
    pub const fn per_page(self) -> u32 {
        match self {
            Codec::Ulaw8k => PAGE,
            Codec::Adpcm8k | Codec::Adpcm5k | Codec::Adpcm4k => adpcm::SAMPLES_PER_BLOCK as u32,
            Codec::Adpcm3k4 => adpcm3::SAMPLES_PER_BLOCK as u32,
        }
    }

    /// Flash bytes a minute, for the screen's "time left".
    pub const fn bytes_per_min(self) -> u32 {
        // whole pages: samples a minute over samples a page, times a page
        (self.rate() * 60).div_ceil(self.per_page()) * PAGE
    }
}

/// What was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Voice = 1,
    Sstv = 2,
}

/// The coding an SSTV mode gets: 8-bit u-law for a picture under a minute (Robot 36), else 4-bit ADPCM so a pass of
/// two-minute pictures (PD120) fits.
pub fn sstv_codec(mode: &usstv::Mode) -> Codec {
    if mode.image_us() <= 60_000_000 { Codec::Ulaw8k } else { Codec::Adpcm8k }
}

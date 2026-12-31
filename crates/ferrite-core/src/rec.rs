//! W8CPT-SpaceOdyssey950's pass recorder, the parts the tasks share (the recording logic is `satrec`'s):
//!
//! - [`SAMPLES`]: the DSP task's receive audio, already at the recording's rate (5 or 8 kHz), to the UI task, which
//!   codes it into pages (`satrec::store::Writer`). One producer (the DSP task, an interrupt executor) and one
//!   consumer (thread mode).
//! - [`PAGES`]: the pages (and the header's bytes) the UI task's writer hands to the store, each held until the
//!   store's job has programmed it ([`crate::layout`]'s writable ranges only, as every store write). Thread mode only
//!   (the UI task fills, the main loop's store work programs and frees).

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU16, AtomicU8, Ordering::{Acquire, Relaxed, Release}};

/// Samples the ring holds: about 0.8 s at 5 kHz, 0.5 s at 8 kHz.
/// The ring's length: half a second at 8 kHz. A bench build (its test commands use more stack) keeps a small one:
/// the recorder isn't for use there, and the RAM goes to the stack (stackcheck).
pub const RING: usize = if cfg!(feature = "bench") { 512 } else { 4096 };

/// The DSP task's samples on their way to the UI task.
pub struct Samples {
    buf: UnsafeCell<[i16; RING]>,
    /// Next to write (the DSP task's) and next to read (thread mode's), modulo [`RING`].
    head: AtomicU16,
    tail: AtomicU16,
    /// Samples dropped because the ring was full (the UI task fell behind).
    pub lost: core::sync::atomic::AtomicU32,
}

// SAFETY: one writer (the DSP task) owns the slots from `head` up to `tail`, one reader (thread mode) those from
// `tail` up to `head`; each index is published with release and read with acquire.
unsafe impl Sync for Samples {}

pub static SAMPLES: Samples = Samples::new();

impl Samples {
    pub const fn new() -> Self {
        Samples { buf: UnsafeCell::new([0; RING]), head: AtomicU16::new(0), tail: AtomicU16::new(0), lost: core::sync::atomic::AtomicU32::new(0) }
    }

    /// The DSP task: one sample in; false (and counted lost) when the ring is full.
    pub fn push(&self, x: i16) -> bool {
        let h = self.head.load(Relaxed);
        let t = self.tail.load(Acquire);
        let next = (h as usize + 1) % RING;
        if next == t as usize {
            self.lost.fetch_add(1, Relaxed);
            return false;
        }
        // SAFETY: slot `h` is the writer's (between head and tail, the free side).
        unsafe { (*self.buf.get())[h as usize] = x };
        self.head.store(next as u16, Release);
        true
    }

    /// Thread mode: the next sample, if any.
    pub fn pop(&self) -> Option<i16> {
        let t = self.tail.load(Relaxed);
        let h = self.head.load(Acquire);
        if t == h {
            return None;
        }
        // SAFETY: slot `t` is the reader's (published by the writer's release).
        let x = unsafe { (*self.buf.get())[t as usize] };
        self.tail.store(((t as usize + 1) % RING) as u16, Release);
        Some(x)
    }

    /// Thread mode, while the DSP task isn't recording: empty.
    /// Samples waiting (the consumer's view).
    pub fn len(&self) -> usize {
        let t = self.tail.load(Relaxed) as usize;
        let h = self.head.load(Acquire) as usize;
        (h + RING - t) % RING
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops the oldest until at most `keep` wait (the recorder armed: a short lead kept for the picture's start).
    pub fn keep_last(&self, keep: usize) {
        while self.len() > keep {
            if self.pop().is_none() {
                break;
            }
        }
    }

    pub fn clear(&self) {
        self.tail.store(self.head.load(Acquire), Release);
    }
}

impl Default for Samples {
    fn default() -> Self {
        Self::new()
    }
}

/// Pages held for the store: at 5 kHz a page is about 0.1 s of voice, at 8 kHz µ-law 32 ms.
pub const PAGES_N: usize = if cfg!(feature = "bench") { 4 } else { 16 };
pub const PAGE: usize = 256;

/// The pages on their way to the store's program jobs.
pub struct Pages {
    data: [UnsafeCell<[u8; PAGE]>; PAGES_N],
    len: [AtomicU16; PAGES_N],
    /// Bit i: place i holds bytes waiting for their job.
    held: AtomicU16,
}

// SAFETY: thread mode only (the UI task and the main loop's store work, which never run at once: SAFE-8.6); the
// `held` bits say whose a place is all the same.
unsafe impl Sync for Pages {}

pub static PAGES: Pages = Pages::new();

impl Pages {
    pub const fn new() -> Self {
        Pages {
            data: [const { UnsafeCell::new([0xFF; PAGE]) }; PAGES_N],
            len: [const { AtomicU16::new(0) }; PAGES_N],
            held: AtomicU16::new(0),
        }
    }

    /// Places free.
    pub fn free_places(&self) -> u32 {
        PAGES_N as u32 - self.held.load(Acquire).count_ones()
    }

    /// `bytes` (at most a page) kept in a free place, now the store job's; None: none free.
    pub fn put(&self, bytes: &[u8]) -> Option<u8> {
        if bytes.len() > PAGE {
            return None;
        }
        let held = self.held.load(Acquire);
        let i = (0..PAGES_N as u8).find(|&i| held & 1 << i == 0)?;
        // SAFETY: not held: the filler's.
        unsafe { (&mut *self.data[i as usize].get())[..bytes.len()].copy_from_slice(bytes) };
        self.len[i as usize].store(bytes.len() as u16, Relaxed);
        self.held.fetch_or(1 << i, Release);
        Some(i)
    }

    /// The bytes held at `i`, for the store's program.
    pub fn bytes<R>(&self, i: u8, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        if i as usize >= PAGES_N || self.held.load(Acquire) & 1 << i == 0 {
            return None;
        }
        let n = self.len[i as usize].load(Relaxed) as usize;
        // SAFETY: held: the store's until `free`.
        Some(f(unsafe { &(&*self.data[i as usize].get())[..n] }))
    }

    /// Done with place `i`.
    pub fn free(&self, i: u8) {
        if (i as usize) < PAGES_N {
            self.held.fetch_and(!(1 << i), Release);
        }
    }
}

impl Default for Pages {
    fn default() -> Self {
        Self::new()
    }
}

/// The rate the DSP task records at: 0 off, else kHz (5 voice, 8 SSTV). Set by the UI task.
pub static RATE_KHZ: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    #[test]
    fn samples_in_order_and_full() {
        let s = Samples::new();
        for i in 0..(RING - 1) as i16 {
            assert!(s.push(i));
        }
        assert!(!s.push(0), "full");
        for i in 0..(RING - 1) as i16 {
            assert_eq!(s.pop(), Some(i));
        }
        assert_eq!(s.pop(), None);
        assert_eq!(s.lost.load(Relaxed), 1);
    }

    #[test]
    fn pages_held_and_freed() {
        let p = Pages::new();
        let a = p.put(&[1, 2, 3]).unwrap();
        assert_eq!(p.bytes(a, |b| b.to_vec()), Some(vec![1, 2, 3]));
        for _ in 1..PAGES_N {
            p.put(&[0; PAGE]).unwrap();
        }
        assert!(p.put(&[0]).is_none());
        p.free(a);
        assert_eq!(p.free_places(), 1);
        assert!(p.bytes(a, |_| ()).is_none());
    }
}

// ---- W8CPT-SpaceOdyssey950: where the recorder (and the last known position) may write ----

use crate::layout::{FONTS, FREE, LANGUAGES, MAILBOX, SCREENS};
use core::ops::Range;

/// The boot screens' first 64 KB (the logo's slot, the custom screens' pages): kept.
pub const SCREENS_KEPT: u32 = 0x1_0000;
/// The fonts' first 64 KB (the channel-name font and the APRS symbols): kept.
pub const FONTS_KEPT: u32 = 0x1_0000;
/// R9: the last known position's sector, the mailbox's last 4 KB (out of the recorder's area).
pub const POS_SECTOR: u32 = MAILBOX.end - 0x1000;
/// R16: the English text pack's sectors (text-en.bin, about 33 KB): its region past them is the recorder's. The
/// installers erase and write only a part's own sectors (ffw.py write_parts, update.html), and mkbtf.sh refuses a
/// build whose part would reach past these.
pub const TEXT_KEPT: u32 = 0x9000;
/// R16: the English word list's sector (words-en.bin, about 3 KB); its region past it is the recorder's.
pub const DICT_KEPT: u32 = 0x1000;
const _: () = assert!(crate::layout::TEXT_PACK.end == MAILBOX.start, "one run, the text pack's tail and the mailbox");

/// The recorder's extents, in the order recordings fill them (satrec's area).
pub static EXTENTS: [Range<u32>; 6] = [
    // R14: SSTV's picture slots are Ferrite's again; R15: five of them (the fifth past Ferrite's four, into the
    // language packs); the rest of the language packs (English only) is the recorder's: 88 KB
    crate::sstv::slot_addr(crate::sstv::SLOTS)..LANGUAGES.end,
    // the boot screens past the logo's and the old terminal pages' slots: 192 KB
    SCREENS.start + SCREENS_KEPT..SCREENS.end,
    // the fonts past the name font and the APRS symbols: 192 KB
    FONTS.start + FONTS_KEPT..FONTS.end,
    // what layout 3 left free: 96 KB
    FREE,
    // R16: the text pack past English's 36 KB (28 KB) and on into the room held for the packet mailbox (never
    // built), but its last sector (the position): 88 KB
    crate::layout::TEXT_PACK.start + TEXT_KEPT..POS_SECTOR,
    // R16: the word list past English's sector: 60 KB
    crate::layout::DICTIONARY.start + DICT_KEPT..crate::layout::DICTIONARY.end,
];

/// The store writes the recorder's pages and erases only here: inside one extent, or the position's sector.
pub fn writable(addr: u32, len: u32) -> bool {
    let end = addr.saturating_add(len);
    EXTENTS.iter().any(|r| r.start <= addr && end <= r.end) || (POS_SECTOR <= addr && end <= POS_SECTOR + 0x1000)
}

//! Where recordings live: the SPI flash regions SpaceOdyssey950 gives up, joined end to end into one space so a
//! recording can run from one region into the next. Every extent is whole sectors and inside
//! `layout::WRITABLE`; none touches factory calibration, the stock bootloader's fonts, the scratch ring or the update
//! area.
//!
//! Phase 1 takes only regions no record format or Ferrite Console write uses on this build: nothing Console writes
//! (channels, waypoints, APRS lists, the event log) changes meaning, so the stock Console still installs and backs
//! up the radio safely. Phase 2 (with SpaceOdyssey950's own Console) adds the trimmed channels, waypoints, heard list
//! and event log, the airline table and the dictionary's spare room.

use core::ops::Range;
use ferrite_core::layout::{FONTS, FREE, LANGUAGES, MAILBOX, SCREENS, SSTV};

/// The boot screens region's first 64 KB: the logo's slot (32 KB) and the old terminal pages' slot an older .ffw
/// still writes (32 KB, UPD-21). Kept.
const SCREENS_KEPT: u32 = 0x1_0000;
/// The fonts region's first 64 KB: the channel-name font (32 KB) and the APRS symbols (32 KB). Kept.
const FONTS_KEPT: u32 = 0x1_0000;

/// Phase 1's extents, in the order recordings fill them.
pub static PHASE1: [Range<u32>; 5] = [
    // SSTV's picture slots (pictures now shown live only) and the language packs (English only), side by side:
    // 908 KB in one run
    SSTV.start..LANGUAGES.end,
    // the boot screens past the logo's and the old terminal pages' slots: 192 KB
    SCREENS.start + SCREENS_KEPT..SCREENS.end,
    // the fonts past the name font and the APRS symbols: 192 KB
    FONTS.start + FONTS_KEPT..FONTS.end,
    // what layout 3 left free: 96 KB
    FREE,
    // held for the packet mailbox (never built): 64 KB
    MAILBOX,
];

/// The extents joined into one space, offsets from 0.
#[derive(Clone, Copy)]
pub struct Area {
    pub extents: &'static [Range<u32>],
}

impl Area {
    pub const fn new(extents: &'static [Range<u32>]) -> Area {
        Area { extents }
    }

    /// Bytes in all.
    pub fn len(&self) -> u32 {
        self.extents.iter().map(|e| e.end - e.start).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The chip address of offset `at` (inside the area).
    pub fn addr(&self, mut at: u32) -> u32 {
        for e in self.extents {
            let n = e.end - e.start;
            if at < n {
                return e.start + at;
            }
            at -= n;
        }
        panic!("past the area's end");
    }
}

/// The area this build records into.
pub const AREA: Area = Area::new(&PHASE1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PAGE, SECTOR};
    use ferrite_core::layout::{writable, BOOT_FONTS, CALIBRATION, SCRATCH_RING, UPDATE_AREA};

    #[test]
    fn whole_sectors_and_writable() {
        for e in AREA.extents {
            assert!(e.start % SECTOR == 0 && e.end % SECTOR == 0, "{e:x?}");
            assert!(writable(e.start, e.end - e.start), "{e:x?} not writable");
            for keep in [CALIBRATION, BOOT_FONTS, SCRATCH_RING, UPDATE_AREA] {
                assert!(e.end <= keep.start || e.start >= keep.end, "{e:x?} overlaps {keep:x?}");
            }
        }
    }

    #[test]
    fn extents_dont_overlap_each_other_or_the_parts() {
        for (i, a) in AREA.extents.iter().enumerate() {
            for b in &AREA.extents[i + 1..] {
                assert!(a.end <= b.start || b.end <= a.start, "{a:x?} {b:x?}");
            }
            for k in &ferrite_core::part::KINDS {
                assert!(a.end <= k.slot.start || k.slot.end <= a.start, "{a:x?} overlaps part {}", k.file);
            }
        }
    }

    #[test]
    fn size_and_mapping() {
        // 908 + 192 + 192 + 96 + 64 KB
        assert_eq!(AREA.len(), 1452 * 1024);
        assert_eq!(AREA.addr(0), SSTV.start);
        let first = SSTV.end.max(LANGUAGES.end) - SSTV.start;
        assert_eq!(AREA.addr(first - 1), LANGUAGES.end - 1);
        assert_eq!(AREA.addr(first), SCREENS.start + SCREENS_KEPT);
        // a page never spans two extents
        let mut at = 0;
        for e in AREA.extents {
            at += e.end - e.start;
            assert_eq!(at % PAGE, 0);
        }
    }
}

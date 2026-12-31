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

/// The boot screens region's first 64 KB: the logo's slot (32 KB) and the old terminal pages' slot an older .ffw
/// still writes (32 KB, UPD-21). Kept.
#[cfg(test)]
const SCREENS_KEPT: u32 = ferrite_core::rec::SCREENS_KEPT;
/// The fonts region's first 64 KB: the channel-name font (32 KB) and the APRS symbols (32 KB). Kept.
#[allow(dead_code)]
const FONTS_KEPT: u32 = ferrite_core::rec::FONTS_KEPT;

/// Phase 1's extents, in the order recordings fill them (ferrite_core::rec::EXTENTS: the store writes only there).
pub static PHASE1: &[Range<u32>; 6] = &ferrite_core::rec::EXTENTS;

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
pub const AREA: Area = Area::new(PHASE1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PAGE, SECTOR};
    use ferrite_core::layout::{LANGUAGES, MAILBOX, SCREENS, SSTV};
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
                // R16: the English text pack and word list keep only their own sectors (mkbtf.sh checks the parts fit)
                let end = if k.slot == ferrite_core::layout::TEXT_PACK {
                    k.slot.start + ferrite_core::rec::TEXT_KEPT
                } else if k.slot == ferrite_core::layout::DICTIONARY {
                    k.slot.start + ferrite_core::rec::DICT_KEPT
                } else {
                    k.slot.end
                };
                assert!(a.end <= k.slot.start || end <= a.start, "{a:x?} overlaps part {}", k.file);
            }
        }
    }

    #[test]
    fn size_and_mapping() {
        // R16: 88 + 192 + 192 + 96 + (28 + 60) + 60 KB (R15: SSTV's five picture slots before the first; the text
        // pack's tail and the word list's, R16; R9: the mailbox's last 4 KB
        // is the last known position's)
        assert_eq!(AREA.len(), 716 * 1024);
        assert!(AREA.extents.iter().all(|e| e.end <= ferrite_core::rec::POS_SECTOR || e.start >= ferrite_core::rec::POS_SECTOR + SECTOR));
        assert_eq!(ferrite_core::rec::POS_SECTOR + SECTOR, MAILBOX.end);
        // the store's check takes the whole area and the position's sector, nothing beside them
        for e in AREA.extents {
            assert!(ferrite_core::rec::writable(e.start, e.end - e.start));
            assert!(!ferrite_core::rec::writable(e.start - PAGE, PAGE) || AREA.extents.iter().any(|f| f.end == e.start));
            assert!(!ferrite_core::rec::writable(e.end, PAGE) || AREA.extents.iter().any(|f| f.start == e.end) || e.end == ferrite_core::rec::POS_SECTOR);
        }
        assert!(ferrite_core::rec::writable(ferrite_core::rec::POS_SECTOR, SECTOR));
        assert!(!ferrite_core::rec::writable(0, PAGE));
        // R14: SSTV's picture slots are Ferrite's: the area starts at the language packs, past them
        let past = ferrite_core::sstv::slot_addr(ferrite_core::sstv::SLOTS);
        assert_eq!(AREA.addr(0), past);
        assert!(!ferrite_core::rec::writable(SSTV.start, PAGE) && !ferrite_core::rec::writable(past - PAGE, PAGE), "no picture slot");
        assert!(past > SSTV.end && SSTV.end == LANGUAGES.start && past < LANGUAGES.end, "the fifth slot in the language packs");
        let first = LANGUAGES.end - past;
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

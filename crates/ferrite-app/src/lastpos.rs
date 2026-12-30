//! W8CPT-SpaceOdyssey950 (R9): the last known position. A fix is saved to its own flash sector
//! ([`POS_SECTOR`]) once a power-on and again after moving about a kilometre; read back at start, it stands in for a
//! fix (after the fixed position, MENU 0 6 9) until the GPS finds a new one, so passes and the pointing page work
//! from the moment the radio is on.
//!
//! The sector holds 16 records, one a page: "LPOS", latitude and longitude (1e-7 degree), height (m), a CRC-32 of
//! those. The newest is the last good one; with all 16 used the sector is erased and the next goes first.

use crate::data::Pos;
use crate::gpsdata::FIXED_AGE;
use crate::App;
use ferrite_core::rec::{PAGE, PAGES, POS_SECTOR};
use crate::chan::ChannelStore;

/// Records in the sector, one a page.
pub const RECORDS: u32 = 4096 / PAGE as u32;
/// A record's bytes that count (the rest of its page stays erased).
pub const LEN: usize = 18;
const MAGIC: &[u8; 4] = b"LPOS";
/// Moving this far (1e-7 degree: about a kilometre north-south) saves the position again.
pub const MOVE: i32 = 90_000;
/// A fix this fresh (s) is saved.
const FRESH_S: u16 = 10;

/// The state in the App.
#[derive(Clone, Copy, Debug, Default)]
pub struct LastPos {
    /// Read back from the sector (or found empty).
    read: bool,
    /// The position saved last (this power-on or before).
    saved: Option<(Pos, i16)>,
    /// Saved since power-on.
    this_run: bool,
    /// The next record's place in the sector (RECORDS: full, erase first).
    next: u32,
}

impl LastPos {
    pub const fn new() -> Self {
        LastPos { read: false, saved: None, this_run: false, next: 0 }
    }
}

/// A record's bytes.
pub fn encode(p: Pos, alt_m: i16) -> [u8; LEN] {
    let mut b = [0u8; LEN];
    b[..4].copy_from_slice(MAGIC);
    b[4..8].copy_from_slice(&p.lat.to_le_bytes());
    b[8..12].copy_from_slice(&p.lon.to_le_bytes());
    b[12..14].copy_from_slice(&alt_m.to_le_bytes());
    let c = ferrite_core::part::crc32(0, &b[..14]);
    b[14..].copy_from_slice(&c.to_le_bytes());
    b
}

/// A record read back, if it is one (on the globe, its CRC right).
pub fn decode(b: &[u8]) -> Option<(Pos, i16)> {
    if b.len() < LEN || &b[..4] != MAGIC || ferrite_core::part::crc32(0, &b[..14]).to_le_bytes() != b[14..LEN] {
        return None;
    }
    let lat = i32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let lon = i32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let alt = i16::from_le_bytes([b[12], b[13]]);
    (lat.abs() <= 900_000_000 && lon.abs() <= 1_800_000_000).then_some((Pos { lat, lon }, alt))
}

/// Far enough from `a` to save `b` again.
pub fn moved(a: Pos, b: Pos) -> bool {
    (a.lat - b.lat).abs() > MOVE || (a.lon.wrapping_sub(b.lon)).abs() > MOVE
}

impl App {
    /// The last known position saved, if any (R9).
    pub fn last_pos(&self) -> Option<Pos> {
        self.lastpos.saved.map(|(p, _)| p)
    }

    /// Every turn of the UI task: the sector read back once the store is up; then a fresh fix saved once this
    /// power-on and again after moving.
    pub fn lastpos_tick(&mut self, st: &impl ChannelStore) {
        let d = st.data();
        if !self.lastpos.read {
            let mut got = None;
            let mut next = 0;
            for k in 0..RECORDS {
                let mut b = [0u8; LEN];
                if !d.data_read(POS_SECTOR + k * PAGE as u32, &mut b) {
                    return; // no flash yet: tried again next turn
                }
                if b.iter().all(|&x| x == 0xFF) {
                    break;
                }
                next = k + 1;
                if let Some(r) = decode(&b) {
                    got = Some(r);
                }
            }
            self.lastpos = LastPos { read: true, saved: got, this_run: false, next };
            d.last_position(got.map(|(p, _)| p));
            return;
        }
        // the radio's own fresh fix (not the phone's, not a stand-in)
        let Some(f) = d.fix().filter(|f| !f.phone && f.age_s != FIXED_AGE && f.age_s <= FRESH_S) else { return };
        let due = match self.lastpos.saved {
            None => true,
            Some((p, _)) => !self.lastpos.this_run || moved(p, f.pos),
        };
        if !due {
            return;
        }
        let alt = f.alt_m.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        if self.lastpos.next >= RECORDS {
            // full: erased, the next record first (the erase runs before the page: the store's queue keeps order)
            if !d.rec_erase(POS_SECTOR) {
                return;
            }
            self.lastpos.next = 0;
        }
        let mut page = [0xFFu8; PAGE];
        page[..LEN].copy_from_slice(&encode(f.pos, alt));
        let Some(i) = PAGES.put(&page) else { return }; // the recorder's pages all waiting: next turn
        if !d.rec_page(POS_SECTOR + self.lastpos.next * PAGE as u32, i) {
            PAGES.free(i);
            return;
        }
        self.lastpos.next += 1;
        self.lastpos.saved = Some((f.pos, alt));
        self.lastpos.this_run = true;
        d.last_position(Some(f.pos));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back() {
        let p = Pos { lat: 425_123_456, lon: -830_654_321 };
        let b = encode(p, 280);
        assert_eq!(decode(&b), Some((p, 280)));
        let mut bad = b;
        bad[6] ^= 1;
        assert_eq!(decode(&bad), None, "a changed byte fails its CRC");
        assert_eq!(decode(&[0xFF; LEN]), None);
        assert_eq!(RECORDS, 16);
    }

    #[test]
    fn about_a_kilometre() {
        let a = Pos { lat: 425_000_000, lon: -830_000_000 };
        assert!(!moved(a, Pos { lat: a.lat + 80_000, lon: a.lon }));
        assert!(moved(a, Pos { lat: a.lat + 100_000, lon: a.lon }));
        assert!(moved(a, Pos { lat: a.lat, lon: a.lon - 100_000 }));
    }
}

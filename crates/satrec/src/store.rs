//! Recordings in the [`Area`]: each starts on a sector with its header page, its data pages after; the next starts
//! on the sector after the last page. [`scan`] finds them at power-on; a [`Writer`] adds one (erasing each sector
//! just before it is first written, so the old data there needs no erase in advance); [`delete`] marks one; a
//! deleted recording's space comes back when every recording after it is deleted too, or with [`delete_all`].
//!
//! A power cut at any point loses at most what was being written: a recording cut before its end has no samples
//! count, and [`scan`] finds its end from its pages instead.

use crate::adpcm;
use crate::area::Area;
use crate::flash::{Flash, FlashError};
use crate::header::{self, Meta, Tail};
use crate::{Codec, PAGE, SECTOR};

/// The most recordings kept track of (a recording is at least one sector; 24 keeps the index under 1 KB of the
/// radio's RAM).
pub const MAX: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its offset in the area (sector aligned).
    pub at: u32,
    pub meta: Meta,
    pub samples: u32,
    pub deleted: bool,
    /// Its end was written (false: cut by a power-off, `samples` found from its pages).
    pub finished: bool,
}

impl Entry {
    /// Data pages it holds.
    pub fn pages(&self) -> u32 {
        self.samples.div_ceil(self.meta.codec.per_page())
    }

    /// Where the next recording may start.
    pub fn end(&self) -> u32 {
        (self.at + PAGE + self.pages() * PAGE).next_multiple_of(SECTOR)
    }

    /// Its length, ms.
    pub fn ms(&self) -> u32 {
        (self.samples as u64 * 1000 / self.meta.codec.rate() as u64) as u32
    }
}

/// What [`scan`] finds.
#[derive(Clone, Copy, Debug)]
pub struct Index {
    pub entries: [Option<Entry>; MAX],
    pub n: usize,
    /// Where the next recording starts: past the last one not deleted.
    pub next: u32,
    /// Past the last recording of any kind (what [`delete_all`] erases).
    pub used: u32,
}

impl Index {
    /// The recordings not deleted, oldest first.
    pub fn live(&self) -> impl Iterator<Item = &Entry> {
        self.entries[..self.n].iter().flatten().filter(|e| !e.deleted)
    }

    /// Bytes left for recording.
    pub fn free(&self, area: &Area) -> u32 {
        area.len().saturating_sub(self.next)
    }

    /// Minutes and seconds left in a coding, for the screen.
    pub fn secs_left(&self, area: &Area, codec: Codec) -> u32 {
        // the header page and the sector rounding a recording costs
        let room = self.free(area).saturating_sub(SECTOR);
        (room as u64 * 60 / codec.bytes_per_min() as u64) as u32
    }
}

fn read_header(f: &mut impl Flash, area: &Area, at: u32) -> Result<Option<(Meta, Tail)>, FlashError> {
    let mut b = [0u8; header::LEN];
    f.read(area.addr(at), &mut b)?;
    Ok(Meta::from_bytes(&b))
}

/// A cut recording's samples, from its pages: data pages up to the first that isn't one (erased, or an ADPCM page
/// without a block head), all counted full.
fn samples_from_pages(f: &mut impl Flash, area: &Area, at: u32, codec: Codec) -> Result<u32, FlashError> {
    let mut pages = 0u32;
    let mut p = at + PAGE;
    let mut buf = [0u8; PAGE as usize];
    while p + PAGE <= area.len() {
        f.read(area.addr(p), &mut buf)?;
        let erased = buf.iter().all(|&b| b == 0xFF);
        let block = match codec {
            Codec::Ulaw8k => !erased,
            _ => !erased && adpcm::State::from_head(&buf[..adpcm::BLOCK_HEAD]).is_some(),
        };
        if !block {
            break;
        }
        pages += 1;
        p += PAGE;
    }
    Ok(pages * codec.per_page())
}

/// Finds the recordings: from the area's start, header after header, until a sector holds none.
pub fn scan(f: &mut impl Flash, area: &Area) -> Result<Index, FlashError> {
    let mut ix = Index { entries: [None; MAX], n: 0, next: 0, used: 0 };
    let mut at = 0;
    while at < area.len() && ix.n < MAX {
        let Some((meta, tail)) = read_header(f, area, at)? else { break };
        let samples = match tail.samples {
            Some(s) => s,
            None => samples_from_pages(f, area, at, meta.codec)?,
        };
        let e = Entry { at, meta, samples, deleted: tail.deleted, finished: tail.samples.is_some() };
        // a cut header with no pages at all still takes its sector
        let end = e.end().max(at + SECTOR).min(area.len());
        ix.entries[ix.n] = Some(e);
        ix.n += 1;
        ix.used = end;
        if !e.deleted {
            ix.next = end;
        }
        at = end;
    }
    Ok(ix)
}

/// Why a recording can't start or go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The area is full (or the index is): what was recorded is kept.
    Full,
    Flash(FlashError),
}

impl From<FlashError> for Stop {
    fn from(e: FlashError) -> Self {
        Stop::Flash(e)
    }
}

/// A recording being written.
pub struct Writer {
    at: u32,
    meta: Meta,
    /// The next page's offset.
    page: u32,
    buf: [u8; PAGE as usize],
    /// Samples in `buf`.
    fill: u32,
    adpcm: adpcm::State,
    samples: u32,
    limit: u32,
}

impl Writer {
    /// Starts a recording at the index's next place: erases its first sector and writes the header.
    pub fn begin(f: &mut impl Flash, area: &Area, ix: &Index, meta: Meta) -> Result<Writer, Stop> {
        let at = ix.next;
        // room for the header and at least one page, and a place in the index
        if at + 2 * PAGE > area.len() || ix.live().count() >= MAX {
            return Err(Stop::Full);
        }
        f.erase_sector(area.addr(at))?;
        f.program(area.addr(at), &meta.to_bytes())?;
        Ok(Writer { at, meta, page: at + PAGE, buf: [0xFF; PAGE as usize], fill: 0, adpcm: adpcm::State::default(), samples: 0, limit: area.len() })
    }

    pub fn meta(&self) -> &Meta {
        &self.meta
    }

    /// Samples written so far (the screen's time: `samples / rate`).
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// One sample at the coding's rate. `Err(Full)`: the area is full; the recording is finished and kept.
    pub fn push(&mut self, f: &mut impl Flash, area: &Area, x: i16) -> Result<(), Stop> {
        match self.meta.codec {
            Codec::Ulaw8k => self.buf[self.fill as usize] = crate::ulaw::encode(x),
            Codec::Adpcm8k | Codec::Adpcm5k | Codec::Adpcm4k => {
                if self.fill == 0 {
                    self.buf[..adpcm::BLOCK_HEAD].copy_from_slice(&self.adpcm.head());
                }
                let code = self.adpcm.encode(x);
                let i = adpcm::BLOCK_HEAD + self.fill as usize / 2;
                self.buf[i] = if self.fill.is_multiple_of(2) { 0xF0 | code } else { (self.buf[i] & 0x0F) | (code << 4) };
            }
            Codec::Adpcm3k4 => {
                if self.fill == 0 {
                    self.buf[..adpcm::BLOCK_HEAD].copy_from_slice(&self.adpcm.head());
                }
                let code = crate::adpcm3::encode(&mut self.adpcm, x);
                crate::adpcm3::put(&mut self.buf[adpcm::BLOCK_HEAD..], self.fill as usize, code);
            }
        }
        self.fill += 1;
        self.samples += 1;
        if self.fill == self.meta.codec.per_page() {
            self.flush(f, area)?;
            if self.page + PAGE > self.limit {
                self.close(f, area)?;
                return Err(Stop::Full);
            }
        }
        Ok(())
    }

    /// Writes the page in hand, erasing its sector first if it is the sector's first page.
    fn flush(&mut self, f: &mut impl Flash, area: &Area) -> Result<(), Stop> {
        if self.fill == 0 {
            return Ok(());
        }
        if self.page.is_multiple_of(SECTOR) {
            f.erase_sector(area.addr(self.page))?;
        }
        f.program(area.addr(self.page), &self.buf)?;
        self.page += PAGE;
        self.buf = [0xFF; PAGE as usize];
        self.fill = 0;
        Ok(())
    }

    fn close(&mut self, f: &mut impl Flash, area: &Area) -> Result<(), Stop> {
        f.program(area.addr(self.at + header::SAMPLES_AT), &self.samples.to_le_bytes())?;
        Ok(())
    }

    /// Ends the recording: the last page and the samples count written. Returns its entry.
    pub fn finish(mut self, f: &mut impl Flash, area: &Area) -> Result<Entry, Stop> {
        self.flush(f, area)?;
        self.close(f, area)?;
        Ok(Entry { at: self.at, meta: self.meta, samples: self.samples, deleted: false, finished: true })
    }
}

/// Marks a recording deleted (one byte programmed); `scan` again for the space it frees.
pub fn delete(f: &mut impl Flash, area: &Area, e: &Entry) -> Result<(), FlashError> {
    f.program(area.addr(e.at + header::DELETED_AT), &[0])
}

/// Erases every sector recordings have used: all space back. On the radio this runs a sector a step (about 45 ms
/// each, about 16 s for a full area) with the screen showing its progress.
pub fn delete_all(f: &mut impl Flash, area: &Area, ix: &Index) -> Result<(), FlashError> {
    // the first sector last: until it goes, a power cut leaves a scan that still finds what wasn't erased yet
    let mut at = ix.used;
    while at > SECTOR {
        at -= SECTOR;
        f.erase_sector(area.addr(at))?;
    }
    if ix.used > 0 {
        f.erase_sector(area.addr(0))?;
    }
    Ok(())
}

/// Reads a recording back, a page at a time.
pub struct Reader {
    e: Entry,
    page: u32,
    buf: [i16; crate::adpcm3::SAMPLES_PER_BLOCK], // R16: the largest block (3 bits: 672)
    n: usize,
    i: usize,
    left: u32,
}

impl Reader {
    pub fn new(e: &Entry) -> Reader {
        Reader { e: *e, page: e.at + PAGE, buf: [0; crate::adpcm3::SAMPLES_PER_BLOCK], n: 0, i: 0, left: e.samples }
    }

    pub fn entry(&self) -> &Entry {
        &self.e
    }

    /// The next sample, or `None` at the end.
    pub fn next(&mut self, f: &mut impl Flash, area: &Area) -> Result<Option<i16>, FlashError> {
        if self.left == 0 {
            return Ok(None);
        }
        if self.i == self.n {
            let mut page = [0u8; PAGE as usize];
            f.read(area.addr(self.page), &mut page)?;
            self.page += PAGE;
            let want = self.left.min(self.e.meta.codec.per_page()) as usize;
            self.n = match self.e.meta.codec {
                Codec::Ulaw8k => {
                    for (o, &u) in self.buf.iter_mut().zip(&page[..want]) {
                        *o = crate::ulaw::decode(u);
                    }
                    want
                }
                // a damaged block plays as silence, its length kept
                Codec::Adpcm3k4 => crate::adpcm3::decode_block(&page, want, &mut self.buf).unwrap_or_else(|| {
                    self.buf[..want].fill(0);
                    want
                }),
                _ => adpcm::decode_block(&page, want, &mut self.buf).unwrap_or_else(|| {
                    self.buf[..want].fill(0);
                    want
                }),
            };
            self.i = 0;
        }
        let x = self.buf[self.i];
        self.i += 1;
        self.left -= 1;
        Ok(Some(x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::area::AREA;
    use crate::flash::SimFlash;

    fn tone(n: usize, hz: f32, rate: f32) -> Vec<i16> {
        (0..n).map(|i| (8000.0 * (core::f32::consts::TAU * hz * i as f32 / rate).sin()) as i16).collect()
    }

    fn record(f: &mut SimFlash, meta: Meta, x: &[i16]) -> Result<Entry, Stop> {
        let ix = scan(f, &AREA).unwrap();
        let mut w = Writer::begin(f, &AREA, &ix, meta)?;
        for &s in x {
            w.push(f, &AREA, s)?;
        }
        w.finish(f, &AREA)
    }

    fn read_all(f: &mut SimFlash, e: &Entry) -> Vec<i16> {
        let mut r = Reader::new(e);
        let mut out = vec![];
        while let Some(x) = r.next(f, &AREA).unwrap() {
            out.push(x);
        }
        out
    }

    #[test]
    fn a_fresh_area_holds_no_recordings() {
        // the old SSTV pictures and fonts there read as no header
        let mut f = SimFlash::new();
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!((ix.n, ix.next, ix.used), (0, 0, 0));
        // R14: the picture slots Ferrite's again; R15: five of them; R16: the text pack's and word list's tails
        assert_eq!(ix.secs_left(&AREA, Codec::Adpcm5k) / 60, 4, "about 4.8 minutes of voice at 5 kHz");
        assert_eq!(ix.secs_left(&AREA, Codec::Adpcm4k) / 60, 5, "about 6 minutes at 4 kHz (R10)");
        assert_eq!(ix.secs_left(&AREA, Codec::Adpcm3k4) / 60, 7, "about 8 minutes at 3 bits (R16): 477 s");
        assert!(ix.secs_left(&AREA, Codec::Adpcm3k4) > 470);
    }

    #[test]
    fn record_scan_and_play_back() {
        let mut f = SimFlash::new();
        let voice = tone(5000 * 3, 700.0, 5000.0);
        let a = record(&mut f, Meta::voice("SO-50", 100), &voice).unwrap();
        let pic = tone(8000 * 2, 1500.0, 8000.0);
        let b = record(&mut f, Meta::sstv(&usstv::mode::ROBOT36, true, "ISS", 200), &pic).unwrap();
        let ix = scan(&mut f, &AREA).unwrap();
        let live: Vec<_> = ix.live().copied().collect();
        assert_eq!(live, vec![a, b]);
        assert_eq!(b.at, a.end());
        assert_eq!(b.at % SECTOR, 0);
        assert_eq!(live[0].ms(), 3000);
        assert_eq!(live[1].meta.sat_name(), "ISS");
        // u-law and ADPCM both come back close
        let back = read_all(&mut f, &live[1]);
        assert_eq!(back.len(), pic.len());
        let err = pic.iter().zip(&back).map(|(&x, &y)| (x as i32 - y as i32).abs()).max().unwrap();
        assert!(err < 400, "u-law error {err}");
        let back = read_all(&mut f, &live[0]);
        assert_eq!(back.len(), voice.len());
        let (s, e): (f64, f64) = voice.iter().zip(&back).skip(500).fold((0.0, 0.0), |(s, e), (&x, &y)| (s + (x as f64).powi(2), e + (x as f64 - y as f64).powi(2)));
        assert!(10.0 * (s / e).log10() > 20.0);
    }

    #[test]
    fn delete_one_and_space_comes_back_from_the_end() {
        let mut f = SimFlash::new();
        let a = record(&mut f, Meta::voice("A", 1), &tone(20_000, 500.0, 5000.0)).unwrap();
        let b = record(&mut f, Meta::voice("B", 2), &tone(20_000, 500.0, 5000.0)).unwrap();
        // delete the first: hidden, but its space waits behind the second
        delete(&mut f, &AREA, &a).unwrap();
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!(ix.live().map(|e| e.meta.sat_name()).collect::<Vec<_>>(), ["B"]);
        assert_eq!(ix.next, b.end());
        // delete the second too: everything free again, and a new one starts at the area's start
        delete(&mut f, &AREA, &b).unwrap();
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!((ix.live().count(), ix.next), (0, 0));
        let c = record(&mut f, Meta::voice("C", 3), &tone(5000, 500.0, 5000.0)).unwrap();
        assert_eq!(c.at, 0);
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!(ix.live().map(|e| e.meta.sat_name()).collect::<Vec<_>>(), ["C"], "the old ones past it aren't seen");
    }

    #[test]
    fn delete_all_frees_everything() {
        let mut f = SimFlash::new();
        for i in 0..5 {
            record(&mut f, Meta::voice("X", i), &tone(9000, 400.0, 5000.0)).unwrap();
        }
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!(ix.live().count(), 5);
        delete_all(&mut f, &AREA, &ix).unwrap();
        let ix = scan(&mut f, &AREA).unwrap();
        assert_eq!((ix.n, ix.next), (0, 0));
    }

    #[test]
    fn it_stops_when_full_and_keeps_what_it_has() {
        let mut f = SimFlash::new();
        let ix = scan(&mut f, &AREA).unwrap();
        let mut w = Writer::begin(&mut f, &AREA, &ix, Meta::voice("LONG", 1)).unwrap();
        let mut n = 0u32;
        let r = loop {
            match w.push(&mut f, &AREA, ((n % 64) as i16 - 32) * 200) {
                Ok(()) => n += 1,
                Err(e) => break e,
            }
        };
        assert_eq!(r, Stop::Full);
        let ix = scan(&mut f, &AREA).unwrap();
        let e = ix.live().next().unwrap();
        assert!(e.finished);
        assert_eq!(e.samples, n + 1);
        // nearly the whole area, across all five regions
        let mins = e.ms() as f32 / 60_000.0;
        assert!(mins > 4.1, "{mins} minutes of voice (R15: 5 kHz in the smaller area)");
        assert!(matches!(Writer::begin(&mut f, &AREA, &ix, Meta::voice("MORE", 2)), Err(Stop::Full)));
    }

    #[test]
    fn a_power_cut_keeps_whats_written() {
        let mut f = SimFlash::new();
        record(&mut f, Meta::voice("FIRST", 1), &tone(6000, 600.0, 5000.0)).unwrap();
        let ix = scan(&mut f, &AREA).unwrap();
        let mut w = Writer::begin(&mut f, &AREA, &ix, Meta::voice("CUT", 2)).unwrap();
        let x = tone(5000 * 4, 600.0, 5000.0);
        for &s in &x[..5000 * 3] {
            w.push(&mut f, &AREA, s).unwrap();
        }
        // the power goes before the end is written: the writer is just never finished
        let _ = w;
        let ix = scan(&mut f, &AREA).unwrap();
        let cut = ix.live().nth(1).unwrap();
        assert!(!cut.finished);
        // the pages written so far (a page in hand when the power went is lost)
        let full = 5000 * 3 / adpcm::SAMPLES_PER_BLOCK as u32 * adpcm::SAMPLES_PER_BLOCK as u32;
        assert_eq!(cut.samples, full);
        assert_eq!(read_all(&mut f, cut).len() as u32, full);
        // and the next recording goes after it
        let n = record(&mut f, Meta::voice("NEXT", 3), &tone(1000, 600.0, 5000.0)).unwrap();
        assert_eq!(n.at, cut.end());
    }

    #[test]
    fn a_power_cut_during_any_write_never_loses_older_recordings() {
        for cut in [0, 1, 2, 3, 5, 9, 17, 40] {
            let mut f = SimFlash::new();
            let a = record(&mut f, Meta::voice("KEEP", 1), &tone(7000, 600.0, 5000.0)).unwrap();
            f.cut_after = Some(cut);
            let _ = record(&mut f, Meta::voice("LOST", 2), &tone(9000, 600.0, 5000.0));
            f.cut_after = None;
            let ix = scan(&mut f, &AREA).unwrap();
            assert_eq!(ix.live().next(), Some(&a), "cut after {cut}");
        }
    }

    #[test]
    fn writes_stay_in_the_area() {
        // the guard refuses any write outside WRITABLE; a full recording's pages, mapped, all land in an extent
        let mut f = SimFlash::new();
        let before = f.mem.clone();
        let ix = scan(&mut f, &AREA).unwrap();
        let mut w = Writer::begin(&mut f, &AREA, &ix, Meta::sstv(&usstv::mode::ROBOT36, true, "ISS", 9)).unwrap();
        let mut i = 0u32;
        while w.push(&mut f, &AREA, (i % 200) as i16).is_ok() {
            i += 1;
        }
        for (a, (x, y)) in before.iter().zip(&f.mem).enumerate() {
            if x != y {
                let a = a as u32;
                assert!(AREA.extents.iter().any(|e| e.contains(&a)), "{a:#x} changed outside the area");
            }
        }
    }
}

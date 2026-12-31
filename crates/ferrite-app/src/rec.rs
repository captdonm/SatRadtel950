//! W8CPT-SpaceOdyssey950's pass recorder, the App's side (R6): PF2 on a pass page starts and stops a recording of
//! the downlink; the Recordings page lists what is kept, deletes one or all.
//!
//! The work is `satrec`'s ([`satrec::store`]: a recording is a header page and data pages in the [`AREA`], a
//! sector apart): here its flash is the store's queue. A sector erase or a page program becomes a store job
//! ([`Data::rec_erase`], [`Data::rec_page`]: the page held in `ferrite_core::rec::PAGES` until it is written),
//! queued in order; what the queue can't take yet waits in [`Pending`] and goes on the next turn. Reads (the scan at
//! the start) go straight to the chip ([`Data::data_read`]). The DSP task gives the samples at the recording's rate
//! (`ferrite_core::rec::SAMPLES`, while [`App::rec_rate_khz`] says so).

use crate::chan::ChannelStore;
use crate::data::Data;
use crate::App;
use ferrite_core::rec::{PAGES, SAMPLES};
use satrec::area::AREA;
use satrec::flash::{Flash, FlashError};
use satrec::header::{Meta, NO_TIME};
use satrec::store::{self, Entry, Index, Stop, Writer};
use satrec::{Codec, Kind, SECTOR};

/// A flash operation waiting for room in the store's queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Erase(u32),
    Page(u32, u8),
}

const PEND: usize = 32;

/// The operations the store's queue hasn't taken yet, in order.
pub struct Pending {
    ops: [Option<Op>; PEND],
    head: u8,
    n: u8,
}

impl Pending {
    const fn new() -> Self {
        Pending { ops: [None; PEND], head: 0, n: 0 }
    }

    fn push(&mut self, op: Op) -> bool {
        if self.n as usize == PEND {
            return false;
        }
        self.ops[(self.head as usize + self.n as usize) % PEND] = Some(op);
        self.n += 1;
        true
    }

    fn front(&self) -> Option<Op> {
        if self.n == 0 { None } else { self.ops[self.head as usize] }
    }

    fn pop(&mut self) {
        if self.n > 0 {
            self.ops[self.head as usize] = None;
            self.head = ((self.head as usize + 1) % PEND) as u8;
            self.n -= 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    fn room(&self) -> usize {
        PEND - self.n as usize
    }

    /// Hands what it can to the store's queue, in order.
    fn send(&mut self, d: &dyn Data) {
        while let Some(op) = self.front() {
            let ok = match op {
                Op::Erase(a) => d.rec_erase(a),
                Op::Page(a, i) => d.rec_page(a, i),
            };
            if !ok {
                return;
            }
            self.pop();
        }
    }
}

/// The recorder's flash: the store's queue for writes, the chip for reads.
struct QFlash<'a> {
    d: &'a dyn Data,
    pend: &'a mut Pending,
}

impl Flash for QFlash<'_> {
    fn read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), FlashError> {
        if self.d.data_read(addr, buf) { Ok(()) } else { Err(FlashError::Refused) }
    }

    fn erase_sector(&mut self, addr: u32) -> Result<(), FlashError> {
        if self.pend.push(Op::Erase(addr)) { Ok(()) } else { Err(FlashError::Refused) }
    }

    fn program(&mut self, addr: u32, data: &[u8]) -> Result<(), FlashError> {
        let Some(i) = PAGES.put(data) else { return Err(FlashError::Refused) };
        if self.pend.push(Op::Page(addr, i)) {
            Ok(())
        } else {
            PAGES.free(i);
            Err(FlashError::Refused)
        }
    }
}

/// A start asked for: the satellite's name, SSTV or voice, the picture's VIS (0: not known), by a picture or PF2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ask {
    sat: [u8; 16],
    sstv: bool,
    vis: u8,
    auto: bool,
}

/// The lead kept while armed: about a quarter second at 8 kHz (the time between the VIS heard and the UI's turn).
const LEAD: usize = 2048;

/// SSTV modes up to this long record at 8-bit u-law (better pictures, twice the room), longer ones at 4-bit ADPCM.
const ULAW_MAX_S: u32 = 60;

/// The codec for an SSTV picture of `vis` (0: not known yet: ADPCM).
pub fn sstv_codec(vis: u8) -> Codec {
    match ferrite_core::usstv::Mode::by_vis(vis) {
        Some(m) if vis != 0 && m.image_us().div_ceil(1_000_000) <= ULAW_MAX_S => Codec::Ulaw8k,
        _ => Codec::Adpcm8k,
    }
}

/// What the screen shows of a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub sat: [u8; 16],
    /// UTC seconds at the start, or [`NO_TIME`].
    pub utc: u32,
    pub ms: u32,
    pub sstv: bool,
}

/// Why the last recording stopped, for the toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Asked,
    Full,
    /// The flash or its queue couldn't keep up, or failed: what was recorded up to there is kept.
    Flash,
    /// The pass page closed.
    Left,
    /// The SSTV picture it was recording ended.
    Picture,
}

/// The recorder's state in the App.
pub struct Rec {
    /// The recordings found (None until the first scan, after the store is up).
    ix: Option<Index>,
    writer: Option<Writer>,
    pend: Pending,
    /// PF2 pressed, or an SSTV picture's start or end: start or stop, on the next turn.
    ask: Option<Option<Ask>>,
    /// The recording running was started by an SSTV picture (it ends with the picture).
    auto: bool,
    /// Armed for SSTV (R8): an SSTV transponder's pass page open, nothing recording: the DSP task fills the
    /// ring, a short lead kept, so a picture's start is recorded from its first lines.
    armed: bool,
    /// Tests outside this crate: the pass page taken as an SSTV transponder's.
    test_sstv: bool,
    /// Delete all running: the next sector to erase, counting down (offsets in the area).
    wipe: Option<u32>,
    /// Bumped at every change the Recordings page shows.
    pub ver: u8,
    pub ended: Option<Ended>,
    /// R13: the DSP ring's lost count when the recording started (more at its end: the toast says audio was lost).
    lost0: u32,
}

impl Rec {
    pub const fn new() -> Self {
        Rec { ix: None, writer: None, pend: Pending::new(), ask: None, auto: false, armed: false, test_sstv: false, wipe: None, ver: 0, ended: None, lost0: 0 }
    }
}

impl Default for Rec {
    fn default() -> Self {
        Self::new()
    }
}

fn name16(b: &[u8]) -> [u8; 16] {
    let mut n = [0u8; 16];
    let k = b.len().min(16);
    n[..k].copy_from_slice(&b[..k]);
    n
}

impl App {
    /// A recording is running.
    pub fn rec_on(&self) -> bool {
        self.rec.writer.is_some()
    }

    /// Its length so far, seconds.
    pub fn rec_secs(&self) -> u32 {
        self.rec.writer.as_ref().map_or(0, |w| w.samples() / w.meta().codec.rate())
    }

    /// Seconds left in the area at voice's rate (the screen's "left"), None before the first scan.
    pub fn rec_left_secs(&self, sstv: bool) -> Option<u32> {
        let codec = if sstv { Codec::Adpcm8k } else { Codec::Adpcm3k4 }; // R16: voice at 3 bits
        let ix = self.rec.ix.as_ref()?;
        let used = self.rec.writer.as_ref().map_or(0, |w| w.samples() / codec.per_page() * satrec::PAGE);
        let secs = ix.secs_left(&AREA, codec);
        Some(secs.saturating_sub(used * 60 / codec.bytes_per_min().max(1)))
    }

    /// The rate the DSP task should record at: 0 off, else kHz.
    pub fn rec_rate_khz(&self) -> u8 {
        match &self.rec.writer {
            Some(w) => (w.meta().codec.rate() / 1000) as u8,
            None if self.rec.armed => 8,
            None => 0,
        }
    }

    /// Armed for SSTV pictures (R8).
    pub fn rec_armed(&self) -> bool {
        self.rec.armed
    }

    /// The running recording was started by an SSTV picture.
    pub fn rec_auto(&self) -> bool {
        self.rec.auto && self.rec_on()
    }

    /// The SSTV decoder's news (R8): a picture's start records it (when armed), its end stops that recording.
    pub(crate) fn rec_sstv(&mut self, start: Option<u8>) {
        match start {
            Some(vis) if self.rec.armed && !self.rec_on() => {
                let sat = self.rec_sat_name();
                self.rec.ask = Some(Some(Ask { sat, sstv: true, vis, auto: true }));
            }
            None if self.rec_auto() => {
                self.rec.ask = Some(None);
                self.rec.ended = Some(Ended::Picture);
            }
            _ => {}
        }
    }

    /// The pass page's satellite's name.
    fn rec_sat_name(&self) -> [u8; 16] {
        let mut name = [0u8; 16];
        if let crate::Screen::Sat(s) = self.screen {
            if let Some(x) = self.sat_data().sat(s.sat) {
                let n = x.name();
                let k = n.len().min(16);
                name[..k].copy_from_slice(&n[..k]);
            }
        }
        name
    }

    /// PF2 on a pass page: start a recording of satellite `sat` (its name), or stop the one running.
    pub fn rec_toggle(&mut self, sat: &[u8], sstv: bool) {
        self.rec.ask = Some(if self.rec_on() { None } else { Some(Ask { sat: name16(sat), sstv, vis: 0, auto: false }) });
    }

    /// The recordings kept, oldest first: up to `out.len()` of them, how many there are.
    pub fn rec_items(&self, out: &mut [Option<Item>]) -> usize {
        let Some(ix) = &self.rec.ix else { return 0 };
        let mut n = 0;
        for e in ix.live() {
            if n < out.len() {
                out[n] = Some(Item { sat: e.meta.sat, utc: e.meta.utc, ms: e.ms(), sstv: e.meta.kind == Kind::Sstv });
            }
            n += 1;
        }
        n
    }

    /// Delete the `k`th recording kept (oldest first).
    pub fn rec_delete(&mut self, k: usize, st: &impl ChannelStore) {
        let Some(ix) = self.rec.ix else { return };
        let Some(e) = ix.live().nth(k).copied() else { return };
        let mut f = QFlash { d: st.data(), pend: &mut self.rec.pend };
        if store::delete(&mut f, &AREA, &e).is_ok() {
            self.rec_forget(&e);
        }
    }

    /// R16: the recording whose header is at area offset `at` deleted (the Recordings page's Delete); false: none
    /// kept there.
    pub fn rec_delete_at(&mut self, at: u32, st: &impl ChannelStore) -> bool {
        let Some(ix) = self.rec.ix else { return false };
        let Some(k) = ix.live().position(|e| e.at == at) else { return false };
        self.rec_delete(k, st);
        true
    }

    /// Delete them all: a sector a turn (about 45 ms each) while the recorder is idle.
    pub fn rec_delete_all(&mut self) {
        if let Some(ix) = &self.rec.ix {
            if !self.rec_on() && ix.used > 0 {
                self.rec.wipe = Some(ix.used);
            }
        }
    }

    /// Deleting them all is under way.
    pub fn rec_wiping(&self) -> bool {
        self.rec.wipe.is_some()
    }

    fn rec_forget(&mut self, e: &Entry) {
        if let Some(ix) = &mut self.rec.ix {
            for x in ix.entries[..ix.n].iter_mut().flatten() {
                if x.at == e.at {
                    x.deleted = true;
                }
            }
            // the space after the last one kept is free again
            ix.next = ix.live().last().map_or(0, |l| l.end());
        }
        self.rec.ver = self.rec.ver.wrapping_add(1);
    }

    /// Every turn of the UI task: the scan once the store is up, a start or stop asked for, the samples into the
    /// recording, the delete all's next sector, and what waits handed to the store's queue.
    pub fn rec_tick(&mut self, st: &impl ChannelStore) {
        let d = st.data();
        if self.rec.ix.is_none() && self.rec.pend.is_empty() {
            let mut f = QFlash { d, pend: &mut self.rec.pend };
            match store::scan(&mut f, &AREA) {
                Ok(ix) => {
                    self.rec.ix = Some(ix);
                    self.rec.ver = self.rec.ver.wrapping_add(1);
                }
                Err(_) => return, // no flash yet (or here): tried again next turn
            }
        }
        // the pass page left while recording: the recording ends there
        if self.rec_on() && !matches!(self.screen, crate::Screen::Sat(s) if s.on_pass()) {
            self.rec.ask = Some(None);
            self.rec.ended = Some(Ended::Left);
        }
        // R8: armed on an SSTV transponder's pass page, nothing recording (the ring filled, a lead kept)
        // R14: SSTV pictures are Ferrite's again (saved in its picture slots, not recorded as audio): never armed on
        // the radio; the recorder's own tests still arm it by hand
        let on_sstv = matches!(self.screen, crate::Screen::Sat(s) if s.on_pass()) && self.rec.test_sstv;
        self.rec.armed = on_sstv && self.rec.writer.is_none() && self.rec.wipe.is_none() && self.rec.ix.is_some();
        match self.rec.ask.take() {
            Some(Some(a)) if self.rec.writer.is_none() && self.rec.wipe.is_none() => self.rec_start(d, a),
            Some(None) if self.rec.writer.is_some() => {
                let why = self.rec.ended.take().unwrap_or(Ended::Asked);
                self.rec_stop(d, why);
            }
            _ => {}
        }
        if self.rec.writer.is_some() {
            self.rec_feed(d);
        } else if self.rec.armed {
            SAMPLES.keep_last(LEAD);
        } else {
            SAMPLES.clear();
        }
        if let Some(at) = self.rec.wipe {
            if self.rec.pend.room() > 0 {
                let mut f = QFlash { d, pend: &mut self.rec.pend };
                let next = at.saturating_sub(SECTOR);
                if f.erase_sector(AREA.addr(next)).is_ok() {
                    if next == 0 {
                        self.rec.wipe = None;
                        self.rec.ix = Some(Index { entries: [None; store::MAX], n: 0, next: 0, used: 0 });
                        self.rec.ver = self.rec.ver.wrapping_add(1);
                        self.show_toast(b"Recordings", b"all deleted", false);
                    } else {
                        self.rec.wipe = Some(next);
                    }
                }
            }
        }
        self.rec.pend.send(d);
    }

    fn rec_start(&mut self, d: &dyn Data, a: Ask) {
        let Ask { sat, sstv, vis, auto } = a;
        let Some(ix) = self.rec.ix else {
            self.show_toast(b"Recording", b"storage not ready", false);
            return;
        };
        let utc = self.sat_now().unwrap_or(NO_TIME);
        let meta = if sstv {
            Meta { codec: sstv_codec(vis), kind: Kind::Sstv, vis, flags: auto as u8, sat, utc }
        } else {
            Meta { codec: Codec::Adpcm3k4, kind: Kind::Voice, vis: 0, flags: 0, sat, utc }
        };
        let mut f = QFlash { d, pend: &mut self.rec.pend };
        match Writer::begin(&mut f, &AREA, &ix, meta) {
            Ok(w) => {
                // a picture's start keeps the lead in the ring (its first lines); PF2 starts from now
                if !auto {
                    SAMPLES.clear();
                }
                self.rec.writer = Some(w);
                self.rec.lost0 = SAMPLES.lost.load(core::sync::atomic::Ordering::Relaxed);
                self.rec.auto = auto;
                self.rec.armed = false;
                self.rec.ended = None;
                if !auto {
                    self.show_toast(b"Recording", if sstv { b"SSTV: PF2 stops" } else { b"PF2 stops" }, false);
                }
            }
            Err(Stop::Full) => self.show_toast(b"Recorder full", b"delete some", false),
            Err(Stop::Flash(_)) => self.show_toast(b"Recorder busy", b"try again", false),
        }
    }

    fn rec_feed(&mut self, d: &dyn Data) {
        // at most half the pages' room a turn: what the queue takes drains them between turns
        let mut budget = 4096u32;
        loop {
            if self.rec.pend.room() < 4 || PAGES.free_places() < 2 || budget == 0 {
                break;
            }
            let Some(x) = SAMPLES.pop() else { break };
            budget -= 1;
            let Some(w) = self.rec.writer.as_mut() else { return };
            let mut f = QFlash { d, pend: &mut self.rec.pend };
            match w.push(&mut f, &AREA, x) {
                Ok(()) => {}
                Err(Stop::Full) => {
                    // the writer closed it: kept, as it was
                    self.rec.writer = None;
                    self.rec.ix = None; // scanned again once it is all written
                    self.rec.ver = self.rec.ver.wrapping_add(1);
                    self.show_toast(b"Recordings full", b"recording kept", false);
                    return;
                }
                Err(Stop::Flash(_)) => return self.rec_stop(d, Ended::Flash),
            }
        }
        // the queue fell behind for good: stop rather than lose the middle of a recording
        if self.rec_lost() > 0 && self.rec.pend.room() == 0 {
            self.rec_stop(d, Ended::Flash);
        }
    }

    /// R13: samples the DSP ring dropped since this recording started (the UI task fell behind).
    fn rec_lost(&self) -> u32 {
        SAMPLES.lost.load(core::sync::atomic::Ordering::Relaxed).wrapping_sub(self.rec.lost0)
    }

    fn rec_stop(&mut self, d: &dyn Data, why: Ended) {
        let lost = self.rec_lost();
        let Some(w) = self.rec.writer.take() else { return };
        self.rec.auto = false;
        let rate = w.meta().codec.rate();
        let secs = w.samples() / rate;
        let mut f = QFlash { d, pend: &mut self.rec.pend };
        match w.finish(&mut f, &AREA) {
            Ok(e) => {
                if let Some(ix) = &mut self.rec.ix {
                    if ix.n < store::MAX {
                        ix.entries[ix.n] = Some(e);
                        ix.n += 1;
                    }
                    ix.next = e.end();
                    ix.used = ix.used.max(e.end());
                }
            }
            Err(_) => self.rec.ix = None, // scanned again: its pages say how long it is
        }
        self.rec.ver = self.rec.ver.wrapping_add(1);
        let mut b = ferrite_ui::text::Buf::<24>::new();
        let _ = ufmt::uwrite!(b, "{}:{}{} kept", secs / 60, if secs % 60 < 10 { "0" } else { "" }, secs % 60);
        if lost > 0 {
            // R13: say so rather than keep a picture with gaps quietly (a tenth of a second or more)
            let mut b = ferrite_ui::text::Buf::<24>::new();
            let ms = (lost as u64 * 1000 / rate as u64) as u32;
            let _ = ufmt::uwrite!(b, "{}.{} s of audio lost", ms / 1000, ms % 1000 / 100);
            self.show_toast(b"Recording has gaps", b.as_bytes(), false);
            return;
        }
        let head: &[u8] = match why {
            Ended::Flash => b"Recording stopped: storage",
            Ended::Full => b"Recordings full",
            Ended::Left => b"Recording stopped",
            Ended::Asked => b"Recording saved",
            Ended::Picture => b"SSTV recorded",
        };
        self.show_toast(head, b.as_bytes(), false);
    }
}

impl App {
    /// For the tests outside this crate: the pass page of satellite `sat` open (the recorder runs only there).
    #[doc(hidden)]
    pub fn rec_test_on_pass(&mut self, sat: u8) {
        self.screen = crate::Screen::Sat(crate::screens::sat::SatScr { page: 1, sat, ..crate::screens::sat::SatScr::LIST });
    }
}

impl App {
    /// For the tests outside this crate (R13): the toast up now has this head (and this body, when given).
    #[doc(hidden)]
    pub fn rec_test_toast(&self, head: &[u8], body: Option<&[u8]>) -> bool {
        self.toast.is_some_and(|t| t.head.as_bytes() == head && body.is_none_or(|b| t.body.as_bytes() == b))
    }
}

impl App {
    /// For the tests outside this crate: back on the pass list.
    #[doc(hidden)]
    pub fn rec_test_off_pass(&mut self) {
        self.screen = crate::Screen::Sat(crate::screens::sat::SatScr::LIST);
    }
}

impl App {
    /// For the tests outside this crate: the pass page taken as an SSTV transponder's (armed), and the SSTV
    /// decoder's start (Some(vis)) or end (None) as it tells the App.
    #[doc(hidden)]
    pub fn rec_test_sstv(&mut self, on: bool) {
        self.rec.test_sstv = on;
    }

    #[doc(hidden)]
    pub fn rec_test_picture(&mut self, start: Option<u8>) {
        self.rec_sstv(start);
    }
}

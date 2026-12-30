//! A recording back as samples, at its own rate: for the radio's speaker (the phone's Robot36 app listening) and
//! for a WAV file on the PC.
//!
//! An SSTV recording holds the picture from its start, not its VIS header (the decoder has read the header by the
//! time recording starts, or the line syncs started it with no header at all). Playback puts a VIS header for the
//! recording's mode in front, made here, so the app knows the mode either way: a quarter second of quiet, the
//! header (910 ms), then the picture.

use crate::area::Area;
use crate::flash::{Flash, FlashError};
use crate::store::{Entry, Reader};
use crate::Kind;
use usstv::mode::{vis_tones, Seg};

/// Quiet before the header (ms).
pub const LEAD_MS: u32 = 250;
/// The header's level (of 32767): about the level the receiver gives SSTV.
pub const VIS_AMP: i32 = 12_000;

/// A VIS header for `vis` as samples: phase-continuous tones, each boundary placed by the running time so the
/// header's 910 ms come out exact at any rate.
pub struct VisSynth {
    tones: [Seg; 13],
    rate: u64,
    /// The sample being made.
    n: u64,
    /// The tone and the sample its end falls on.
    t: usize,
    end: u64,
    us: u64,
    phase: u32,
}

impl VisSynth {
    pub fn new(vis: u8, rate: u32) -> VisSynth {
        let tones = vis_tones(vis);
        let rate = rate as u64;
        let us = tones[0].us() as u64;
        VisSynth { tones, rate, n: 0, t: 0, end: us * rate / 1_000_000, us, phase: 0 }
    }

    /// Samples the header takes.
    pub fn len(&self) -> u64 {
        usstv::mode::VIS_US as u64 * self.rate / 1_000_000
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Iterator for VisSynth {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        while self.n >= self.end {
            self.t += 1;
            if self.t == self.tones.len() {
                return None;
            }
            self.us += self.tones[self.t].us() as u64;
            self.end = self.us * self.rate / 1_000_000;
        }
        let Seg::Tone(hz, _) = self.tones[self.t] else { unreachable!() };
        let x = usstv::math::sin_at(self.phase) * VIS_AMP / 32767;
        self.phase = self.phase.wrapping_add(((hz as u64) << 32).div_euclid(self.rate) as u32);
        self.n += 1;
        Some(x as i16)
    }
}

/// A recording as it plays: lead and VIS for a picture, then its samples.
pub struct Playback {
    lead: u32,
    vis: Option<VisSynth>,
    reader: Reader,
}

impl Playback {
    pub fn new(e: &Entry) -> Playback {
        let rate = e.meta.codec.rate();
        let vis = (e.meta.kind == Kind::Sstv && e.meta.vis != 0).then(|| VisSynth::new(e.meta.vis, rate));
        let lead = if vis.is_some() { rate * LEAD_MS / 1000 } else { 0 };
        Playback { lead, vis, reader: Reader::new(e) }
    }

    pub fn rate(&self) -> u32 {
        self.reader.entry().meta.codec.rate()
    }

    /// Samples in all (the WAV's length; the screen's time is this over the rate).
    pub fn len(&self) -> u32 {
        let e = self.reader.entry();
        self.lead + self.vis.as_ref().map_or(0, |v| v.len() as u32) + e.samples
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn next(&mut self, f: &mut impl Flash, area: &Area) -> Result<Option<i16>, FlashError> {
        if self.lead > 0 {
            self.lead -= 1;
            return Ok(Some(0));
        }
        if let Some(v) = self.vis.as_mut() {
            if let Some(x) = v.next() {
                return Ok(Some(x));
            }
            self.vis = None;
        }
        self.reader.next(f, area)
    }
}

/// A 16-bit mono PCM WAV file's 44-byte header for `samples` at `rate`.
pub fn wav_header(rate: u32, samples: u32) -> [u8; 44] {
    let data = samples * 2;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data.to_le_bytes());
    h
}

/// A recording's file name for the PC: satellite, UTC date and time, and the SSTV mode, as
/// `ISS 2026-12-21 1832Z PD120.wav` (or `SO-50 2026-12-21 1832Z.wav`; `no time` without GPS time). Letters, digits,
/// spaces, `-` and `.` only, so every system keeps it as it is.
#[cfg(feature = "std")]
pub fn file_name(e: &Entry) -> String {
    let sat: String = e.meta.sat_name().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { ' ' }).collect();
    let sat = if sat.trim().is_empty() { "Recording".to_string() } else { sat.trim().to_string() };
    let when = if e.meta.utc == crate::header::NO_TIME {
        "no time".to_string()
    } else {
        let (y, mo, d, h, mi) = utc_parts(e.meta.utc);
        format!("{y:04}-{mo:02}-{d:02} {h:02}{mi:02}Z")
    };
    match e.meta.mode() {
        Some(m) => format!("{sat} {when} {}.wav", m.name.replace(' ', "")),
        None => format!("{sat} {when}.wav"),
    }
}

/// UTC seconds since 1970 to year, month, day, hour, minute (the civil-from-days algorithm).
pub fn utc_parts(t: u32) -> (u32, u32, u32, u32, u32) {
    let days = t / 86_400;
    let secs = t % 86_400;
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y as u32, m as u32, d as u32, secs / 3600, secs % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::area::AREA;
    use crate::flash::SimFlash;
    use crate::header::{Meta, NO_TIME};
    use crate::resample::Resampler;
    use crate::store::{scan, Writer};
    use crate::trigger::{Action, SstvAuto};
    use usstv::mode::{Mode, PD120_MODE, ROBOT36, VIS_US};
    use usstv::rx::{Decoder, Demod, Sink};
    use usstv::tx::{Encoder, Picture};

    struct Bars;
    impl Picture for Bars {
        fn rgb(&mut self, x: usize, y: usize) -> (u8, u8, u8) {
            // wide bands: a picture that survives 4-bit coding is still recognisably this one
            (if x < 160 { 230 } else { 20 }, if y < 128 { 220 } else { 30 }, ((x / 80) * 60) as u8)
        }
    }

    /// The picture a decoder gives: its mode, lines, and whether it was whole.
    #[derive(Default)]
    struct Got {
        mode: Option<&'static str>,
        lines: Vec<(u16, [u16; usstv::mode::WIDTH])>,
        complete: Option<bool>,
    }
    impl Sink for Got {
        fn start(&mut self, mode: &'static Mode) {
            if self.mode.is_none() {
                self.mode = Some(mode.name);
            }
        }
        fn line(&mut self, y: u16, px: &[u16; usstv::mode::WIDTH]) {
            self.lines.push((y, *px));
        }
        fn end(&mut self, complete: bool) {
            self.complete.get_or_insert(complete);
        }
    }

    /// RGB565's red, 0-31.
    fn red(p: u16) -> u16 {
        p >> 11
    }

    /// The radio's side: a picture's audio at 24 kHz through the decoder and the auto start; recorded from its start
    /// (or its forcing) to its stop. Returns the flash and the recording.
    fn radio_records(audio: &[i16]) -> (SimFlash, Entry) {
        let mut f = SimFlash::new();
        let mut dec = Decoder::new(24_000);
        let mut demod = Demod::new(24_000);
        let mut auto = SstvAuto::new();
        let mut sink = Got::default();
        let mut w: Option<(Writer, Resampler)> = None;
        let (mut acc, mut n) = (0.0f32, 0);
        let mut done = None;
        for &x in audio.iter().chain(std::iter::repeat_n(&0i16, 24_000 * 3)) {
            dec.feed(&[x], &mut sink);
            if let Some((wr, rs)) = w.as_mut() {
                rs.push(x, |y| wr.push(&mut f, &AREA, y).unwrap());
            }
            acc += demod.step(x);
            n += 1;
            if n < 24 {
                continue;
            }
            let hz = acc / 24.0;
            (acc, n) = (0.0, 0);
            match auto.tick(dec.receiving().map(|r| r.0), hz) {
                Some(Action::Start(m)) | Some(Action::Force(m)) => {
                    let forced = !matches!(dec.receiving(), Some((r, _)) if r.name == m.name);
                    if forced {
                        dec.force(m, &mut sink);
                    }
                    let ix = scan(&mut f, &AREA).unwrap();
                    let meta = Meta::sstv(m, !forced, "ISS", 1_798_000_000);
                    w = Some((Writer::begin(&mut f, &AREA, &ix, meta).unwrap(), Resampler::new(meta.codec)));
                }
                Some(Action::Stop) => {
                    let (wr, _) = w.take().unwrap();
                    done = Some(wr.finish(&mut f, &AREA).unwrap());
                    break;
                }
                None => {}
            }
        }
        (f, done.expect("no recording"))
    }

    /// The phone's side: the recording played back (lead, made-up VIS, picture) into a decoder at its rate.
    fn phone_decodes(f: &mut SimFlash, e: &Entry) -> Got {
        let mut p = Playback::new(e);
        let mut dec = Decoder::new(p.rate());
        let mut got = Got::default();
        let (mut n, len) = (0, p.len());
        while let Some(x) = p.next(f, &AREA).unwrap() {
            dec.feed(&[x], &mut got);
            n += 1;
        }
        assert_eq!(n, len);
        dec.feed(&vec![0; p.rate() as usize], &mut got);
        got
    }

    fn picture(mode: &'static Mode) -> Vec<i16> {
        let mut e = Encoder::new(mode, 24_000, 12_000);
        let mut v = vec![0i16; 24_000];
        while let Some(x) = e.next(&mut Bars) {
            v.push(x);
        }
        v
    }

    #[test]
    fn robot36_with_its_vis_records_and_decodes_again() {
        let (mut f, e) = radio_records(&picture(&ROBOT36));
        assert_eq!((e.meta.mode().unwrap().name, e.meta.codec, e.meta.flags), ("Robot 36", crate::Codec::Ulaw8k, crate::header::FLAG_VIS_HEARD));
        // the picture and the second after it
        let secs = e.ms() as f32 / 1000.0;
        assert!((36.0..38.5).contains(&secs), "{secs} s");
        let got = phone_decodes(&mut f, &e);
        assert_eq!(got.mode, Some("Robot 36"));
        assert_eq!(got.complete, Some(true));
        assert_eq!(got.lines.len(), 240);
        // the left half red, the right half not
        let (_, mid) = got.lines[60];
        assert!(red(mid[40]) > 22 && red(mid[280]) < 9, "{} {}", red(mid[40]), red(mid[280]));
    }

    #[test]
    fn pd120_records_in_adpcm_and_decodes_again() {
        let (mut f, e) = radio_records(&picture(&PD120_MODE));
        assert_eq!(e.meta.codec, crate::Codec::Adpcm8k);
        let kb = (e.pages() + 1) as f32 * 256.0 / 1024.0;
        assert!((480.0..540.0).contains(&kb), "{kb} KB for a PD120 picture");
        let got = phone_decodes(&mut f, &e);
        assert_eq!(got.mode, Some("PD120"));
        assert_eq!(got.complete, Some(true));
        let (_, mid) = got.lines[60];
        assert!(red(mid[40]) > 22 && red(mid[280]) < 9, "{} {}", red(mid[40]), red(mid[280]));
    }

    #[test]
    #[ignore = "R14: Ferrite's own SSTV modes again (no PD180)"]
    fn pd180_the_iss_mode_records_and_decodes_again() {
        let m = usstv::Mode::by_vis(96).unwrap();
        let (mut f, e) = radio_records(&picture(m));
        assert_eq!((e.meta.mode().unwrap().name, e.meta.codec), ("PD180", crate::Codec::Adpcm8k));
        let got = phone_decodes(&mut f, &e);
        assert_eq!((got.mode, got.complete, got.lines.len()), (Some("PD180"), Some(true), 248));
        let (_, mid) = got.lines[60];
        assert!(red(mid[40]) > 22 && red(mid[280]) < 9, "{} {}", red(mid[40]), red(mid[280]));
    }

    #[test]
    fn a_picture_with_its_vis_missed_still_records_and_decodes() {
        // the VIS and the first 3 s lost
        let mut e = Encoder::new(&ROBOT36, 24_000, 12_000);
        let mut v = vec![];
        while let Some(x) = e.next(&mut Bars) {
            v.push(x);
        }
        let cut = (VIS_US as u64 * 24 / 1000) as usize + 3 * 24_000;
        let (mut f, e) = radio_records(&v[cut..]);
        assert_eq!(e.meta.mode().unwrap().name, "Robot 36");
        assert_eq!(e.meta.flags & crate::header::FLAG_VIS_HEARD, 0, "started by the syncs");
        let got = phone_decodes(&mut f, &e);
        assert_eq!(got.mode, Some("Robot 36"), "the made-up VIS names the mode");
        // most of the picture: its lines start at the top of what was heard
        assert!(got.lines.len() > 150, "{} lines", got.lines.len());
    }

    #[test]
    fn the_made_up_vis_reads_as_the_mode() {
        for m in usstv::MODES.iter() {
            for rate in [5000u32, 8000, 24_000] {
                let mut v = VisSynth::new(m.vis, rate);
                assert_eq!(v.len(), VIS_US as u64 * rate as u64 / 1_000_000);
                let mut s = vec![0i16; rate as usize / 4];
                for x in v.by_ref() {
                    s.push(x);
                }
                assert_eq!(s.len() as u64, rate as u64 / 4 + v.len());
                if rate < 8000 {
                    continue; // the decoder wants 8 kHz or more; 5 kHz is voice only
                }
                // the header and then a picture's audio: the decoder starts the mode
                let mut e = Encoder::new(m, rate, 12_000);
                let mut skip = VIS_US as u64 * rate as u64 / 1_000_000;
                while let Some(x) = e.next(&mut Bars) {
                    if skip > 0 {
                        skip -= 1;
                    } else {
                        s.push(x);
                        if s.len() > rate as usize * 4 {
                            break;
                        }
                    }
                }
                let mut d = Decoder::new(rate);
                let mut got = Got::default();
                d.feed(&s, &mut got);
                assert_eq!(got.mode, Some(m.name), "{} at {rate}", m.name);
            }
        }
    }

    #[test]
    fn wav_header_is_right() {
        let h = wav_header(8000, 100);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 236);
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 8000);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 200);
    }

    #[test]
    fn file_names() {
        let mut f = SimFlash::new();
        let ix = scan(&mut f, &AREA).unwrap();
        // 2026-12-21 18:32 UTC
        let t = 1797877920;
        let w = Writer::begin(&mut f, &AREA, &ix, Meta::sstv(&PD120_MODE, true, "ISS", t)).unwrap();
        let e = w.finish(&mut f, &AREA).unwrap();
        assert_eq!(file_name(&e), "ISS 2026-12-21 1832Z PD120.wav");
        let mut v = e;
        v.meta = Meta::voice("SO-50", NO_TIME);
        assert_eq!(file_name(&v), "SO-50 no time.wav");
        assert_eq!(utc_parts(0), (1970, 1, 1, 0, 0));
        assert_eq!(utc_parts(951_782_400), (2000, 2, 29, 0, 0));
    }
}

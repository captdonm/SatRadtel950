//! W8CPT-SpaceOdyssey950 (R6): the pass recorder through the App and a real store: PF2's start, the DSP task's
//! samples written to the flash, the stop, the list found again by a fresh App, one deleted, then all.

use ferrite_app::data::NoData;
use ferrite_app::settings::Settings;
use ferrite_app::App;
use ferrite_core::rec::SAMPLES;
use ferrite_store::sim::SimFlash;
use ferrite_store::FlashStore;

/// The ring is one for all: the tests take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn app() -> App {
    let set: &'static mut Settings = Box::leak(Box::new(Settings::DEFAULT));
    let alert: &'static mut ferrite_app::screens::alert::AlertInfo = Box::leak(Box::new(ferrite_app::screens::alert::AlertInfo::NONE));
    App::new(set, alert)
}

/// Records `secs` seconds of a tone at the recorder's rate, ticking as the UI task would.
fn record(a: &mut App, st: &FlashStore<SimFlash, NoData>, name: &[u8], secs: u32) {
    a.rec_toggle(name, false);
    a.rec_tick(st);
    assert!(a.rec_on(), "recording");
    assert_eq!(a.rec_rate_khz(), 4); // R10: voice at 4 kHz
    let n = 4000 * secs;
    let mut i = 0u32;
    while i < n {
        for _ in 0..2000.min(n - i) {
            let x = ((i as f32 * 0.37).sin() * 8000.0) as i16;
            assert!(SAMPLES.push(x));
            i += 1;
        }
        a.rec_tick(st);
    }
    for _ in 0..8 {
        a.rec_tick(st);
    }
    assert_eq!(a.rec_secs(), secs);
    a.rec_toggle(b"", false);
    a.rec_tick(st);
    assert!(!a.rec_on(), "stopped");
    assert_eq!(a.rec_rate_khz(), 0);
}

#[test]
fn a_pass_is_recorded_listed_and_deleted() {
    let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
    SAMPLES.clear();
    let st = FlashStore::mount(SimFlash::new(), NoData);
    let mut a = app();
    a.rec_test_on_pass(0);
    a.rec_tick(&st); // the scan
    assert_eq!(a.rec_items(&mut []), 0);
    let left = a.rec_left_secs(false).unwrap();
    assert!(left > 5 * 60, "about five and a quarter minutes of voice (R15): {left} s");
    record(&mut a, &st, b"SO-50", 3);
    record(&mut a, &st, b"ISS", 2);
    let mut it = [None; 4];
    assert_eq!(a.rec_items(&mut it), 2);
    let one = it[0].unwrap();
    assert_eq!(&one.sat[..5], b"SO-50");
    assert_eq!(one.ms, 3000);
    assert!(!one.sstv);
    assert!(a.rec_left_secs(false).unwrap() < left);

    // a fresh App (power off and on) finds both again
    let mut b = app();
    b.rec_test_on_pass(0);
    b.rec_tick(&st);
    let mut it = [None; 4];
    assert_eq!(b.rec_items(&mut it), 2);
    assert_eq!(&it[1].unwrap().sat[..3], b"ISS");
    assert_eq!(it[1].unwrap().ms, 2000);

    // # on the first (R16: as the Recordings page asks, by its header's place: the area's start): the other stays,
    // also after a rescan
    assert!(!b.rec_delete_at(4096 * 3 + 256, &st), "no recording there");
    assert!(b.rec_delete_at(0, &st));
    assert!(!b.rec_delete_at(0, &st), "gone already");
    b.rec_tick(&st);
    assert_eq!(b.rec_items(&mut it), 1);
    assert_eq!(&it[0].unwrap().sat[..3], b"ISS");
    let mut c = app();
    c.rec_test_on_pass(0);
    c.rec_tick(&st);
    assert_eq!(c.rec_items(&mut []), 1);

    // * : all of them, a sector a turn
    c.rec_delete_all();
    assert!(c.rec_wiping());
    for _ in 0..64 {
        c.rec_tick(&st);
    }
    assert!(!c.rec_wiping());
    assert_eq!(c.rec_items(&mut []), 0);
    let mut d = app();
    d.rec_test_on_pass(0);
    d.rec_tick(&st);
    assert_eq!(d.rec_items(&mut []), 0);
    assert_eq!(d.rec_left_secs(false), Some(left));

    // leaving the pass page ends a recording, kept
    d.rec_toggle(b"AO-91", false);
    d.rec_tick(&st);
    assert!(d.rec_on());
    for _ in 0..2000 {
        assert!(SAMPLES.push(100));
    }
    d.rec_tick(&st);
    d.rec_test_off_pass();
    d.rec_tick(&st);
    assert!(!d.rec_on());
    assert_eq!(d.rec_items(&mut []), 1);
}

#[test]
fn an_sstv_picture_records_itself() {
    let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
    SAMPLES.clear();
    let st = FlashStore::mount(SimFlash::new(), NoData);
    let mut a = app();
    a.rec_test_on_pass(0);
    a.rec_test_sstv(true);
    a.rec_tick(&st);
    assert!(a.rec_armed(), "armed on an SSTV pass page");
    assert_eq!(a.rec_rate_khz(), 8, "the DSP task fills the ring while armed");
    // the ring before the picture: only a short lead is kept
    for _ in 0..4000 {
        SAMPLES.push(1);
    }
    a.rec_tick(&st);
    assert!(SAMPLES.len() <= 2048);
    // Robot 36's start: recorded from the lead on, at 8-bit u-law (a short mode)
    a.rec_test_picture(Some(8));
    a.rec_tick(&st);
    assert!(a.rec_on() && a.rec_auto());
    assert!(!a.rec_armed());
    for _ in 0..18 {
        for _ in 0..2000 {
            assert!(SAMPLES.push(500));
        }
        a.rec_tick(&st);
    }
    // its end stops it; armed again for the next
    a.rec_test_picture(None);
    a.rec_tick(&st);
    assert!(!a.rec_on());
    a.rec_tick(&st);
    assert!(a.rec_armed());
    let mut it = [None; 2];
    assert_eq!(a.rec_items(&mut it), 1);
    let one = it[0].unwrap();
    assert!(one.sstv);
    assert!(one.ms >= 4500 && one.ms <= 4800, "{} ms", one.ms);
    // a long mode (PD120, VIS 95) at 4-bit ADPCM
    assert_eq!(ferrite_app::rec::sstv_codec(95), satrec::Codec::Adpcm8k);
    assert_eq!(ferrite_app::rec::sstv_codec(8), satrec::Codec::Ulaw8k);
    assert_eq!(ferrite_app::rec::sstv_codec(0), satrec::Codec::Adpcm8k);
    // PF2's recording isn't stopped by a picture's end
    a.rec_toggle(b"ISS", true);
    a.rec_tick(&st);
    assert!(a.rec_on() && !a.rec_auto());
    a.rec_test_picture(None);
    a.rec_tick(&st);
    assert!(a.rec_on());
    a.rec_toggle(b"", true);
    a.rec_tick(&st);
    assert!(!a.rec_on());
    // off the SSTV transponder: not armed, the ring not filled
    a.rec_test_sstv(false);
    a.rec_tick(&st);
    assert!(!a.rec_armed());
    assert_eq!(a.rec_rate_khz(), 0);
}

/// R13: audio the DSP ring had to drop (the UI task behind) is said at the end, not kept quietly as a picture with
/// gaps; a recording after it without loss says nothing of it.
#[test]
fn lost_audio_is_reported() {
    let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
    SAMPLES.clear();
    let st = FlashStore::mount(SimFlash::new(), NoData);
    let mut a = app();
    a.rec_test_on_pass(0);
    a.rec_tick(&st);
    a.rec_toggle(b"SONATE-2", true);
    a.rec_tick(&st);
    assert!(a.rec_on());
    // the ring overfilled between two turns: 1,000 samples (an eighth of a second at 8 kHz) dropped
    let mut lost = 0;
    for _ in 0..ferrite_core::rec::RING + 999 {
        lost += !SAMPLES.push(500) as u32;
    }
    assert_eq!(lost, 1000);
    for _ in 0..8 {
        a.rec_tick(&st);
    }
    a.rec_toggle(b"", true);
    a.rec_tick(&st);
    assert!(!a.rec_on());
    assert!(a.rec_test_toast(b"Recording has gaps", Some(b"0.1 s of audio lost")));
    // the next, whole: the usual toast
    a.rec_toggle(b"SONATE-2", true);
    a.rec_tick(&st);
    for _ in 0..4000 {
        assert!(SAMPLES.push(500));
    }
    for _ in 0..8 {
        a.rec_tick(&st);
    }
    a.rec_toggle(b"", true);
    a.rec_tick(&st);
    assert!(a.rec_test_toast(b"Recording saved", None));
}

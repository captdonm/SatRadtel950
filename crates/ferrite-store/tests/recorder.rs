//! W8CPT-SpaceOdyssey950 (R6): the pass recorder through the App and a real store: PF2's start, the DSP task's
//! samples written to the flash, the stop, the list found again by a fresh App, one deleted, then all.

use ferrite_app::data::NoData;
use ferrite_app::settings::Settings;
use ferrite_app::App;
use ferrite_core::rec::SAMPLES;
use ferrite_store::sim::SimFlash;
use ferrite_store::FlashStore;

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
    assert_eq!(a.rec_rate_khz(), 5);
    let n = 5000 * secs;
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
    let st = FlashStore::mount(SimFlash::new(), NoData);
    let mut a = app();
    a.rec_test_on_pass(0);
    a.rec_tick(&st); // the scan
    assert_eq!(a.rec_items(&mut []), 0);
    let left = a.rec_left_secs(false).unwrap();
    assert!(left > 9 * 60, "nine minutes of voice at least: {left} s");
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

    // # on the first: the other stays, also after a rescan
    b.rec_delete(0, &st);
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

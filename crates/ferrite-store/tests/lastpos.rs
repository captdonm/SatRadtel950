//! W8CPT-SpaceOdyssey950 (R9): the last known position through the App and a real store: saved from a fix, read
//! back by a fresh App (power off and on) standing in for a fix, saved again after moving, the sector reused when full.

use ferrite_app::data::{Data, Fix, Pos};
use ferrite_app::gpsdata::{GpsData, FIXED_AGE};
use ferrite_app::settings::Settings;
use ferrite_app::App;
use ferrite_app::chan::ChannelStore;
use ferrite_core::msg::GpsFix;
use ferrite_store::sim::SimFlash;
use ferrite_store::FlashStore;

struct G(&'static GpsData);

impl Data for G {
    fn fix(&self) -> Option<Fix> {
        self.0.fix()
    }
    fn last_position(&self, p: Option<Pos>) {
        self.0.set_last(p);
    }
}

fn app() -> App {
    let set: &'static mut Settings = Box::leak(Box::new(Settings::DEFAULT));
    let alert: &'static mut ferrite_app::screens::alert::AlertInfo = Box::leak(Box::new(ferrite_app::screens::alert::AlertInfo::NONE));
    App::new(set, alert)
}

fn fix(g: &GpsData, lat: i32, lon: i32, at: u32) {
    g.tick(at);
    g.set_fix(GpsFix { on: true, fix: 3, used: 7, view: 9, lat, lon, alt_dm: 2800, speed_kn10: 0, course10: 0, hdop10: 9, unix: 1_798_600_000, at_ms: at });
}

#[test]
fn the_last_fix_stands_in_after_power_off() {
    let g: &'static GpsData = Box::leak(Box::new(GpsData::new()));
    let mut st = FlashStore::mount(SimFlash::new(), G(g));
    let mut a = app();
    a.lastpos_tick(&st);
    assert_eq!(a.last_pos(), None, "nothing saved yet");
    assert!(st.data().fix().is_none());
    let home = Pos { lat: 425_123_456, lon: -830_654_321 };
    fix(g, home.lat, home.lon, 1000);
    a.lastpos_tick(&st);
    assert_eq!(a.last_pos(), Some(home));
    // moving a little: not saved again
    fix(g, home.lat + 10_000, home.lon, 2000);
    a.lastpos_tick(&st);
    assert_eq!(a.last_pos(), Some(home));

    // power off and on: no fix yet, the saved position stands in (like the fixed position)
    let g2: &'static GpsData = Box::leak(Box::new(GpsData::new()));
    st.extra = G(g2);
    let mut b = app();
    b.lastpos_tick(&st);
    assert_eq!(b.last_pos(), Some(home));
    let f = st.data().fix().expect("the last known position stands in");
    assert_eq!(f.pos, home);
    assert_eq!(f.age_s, FIXED_AGE, "marked as a stand-in: APRS doesn't beacon it with the GPS on");
    // a fix this power-on is saved once, then only after moving about a kilometre
    let away = Pos { lat: home.lat + 200_000, lon: home.lon };
    fix(g2, home.lat + 5_000, home.lon, 1000);
    b.lastpos_tick(&st);
    fix(g2, away.lat, away.lon, 2000);
    b.lastpos_tick(&st);
    assert_eq!(b.last_pos(), Some(away));
    // many moves: the sector fills and is used again; the newest still reads back
    let mut last = away;
    for k in 1..40 {
        last = Pos { lat: away.lat + k * 100_000, lon: away.lon };
        fix(g2, last.lat, last.lon, 2000 + k as u32 * 1000);
        b.lastpos_tick(&st);
    }
    assert_eq!(b.last_pos(), Some(last));
    let g3: &'static GpsData = Box::leak(Box::new(GpsData::new()));
    st.extra = G(g3);
    let mut c = app();
    c.lastpos_tick(&st);
    assert_eq!(c.last_pos(), Some(last));
}

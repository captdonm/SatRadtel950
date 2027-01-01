//! Home's cov tests of the RM-08's rows (`ui-rm08`): run in this UI's build only (screens::cov's `ui` module, build.rs).

use super::*;

/// Home is the layout picked (0 7 2) however fast the GPS says the radio moves, whatever a test build saved in the byte
/// its drive view had: that view came up by itself on a base station whose fix came and went.
#[test]
fn home_never_changes_by_itself_while_moving() {
    let home = |kmh: u16, saved: u8, layout: u8| {
        let mut t = T::new();
        t.app.set.spare_tokens[29] = saved;
        t.app.set_layout(layout);
        let mut f = crate::sample::Sample::sample_fix().unwrap();
        f.speed_kmh = kmh;
        t.s.fix.set(Some(f));
        t.wait(10_000);
        t.fb.rgb()
    };
    for layout in 0..3 {
        let parked = home(0, 0, layout);
        for saved in 0..3 {
            assert!(home(80, saved, layout) == parked, "layout {layout}, saved {saved}");
        }
    }
    assert_eq!(crate::screens::groups::items(7, 3).len(), 5, "MENU 0 7 3 5 is the last");
}

/// HOME-6.2, the mobile face's watch layout: both rows have the S-meter, green while the squelch is open; none with the
/// level as a number (SQL-12.3) or on watch + activity (the last minute is there).
#[test]
fn watch_rows_have_a_meter() {
    use crate::screens::home::layout_home::land::{m_row, M_METER};
    let green = |t: &T, s: u8| {
        let (x0, y0) = (M_METER.0, m_row(s) + M_METER.1);
        (x0..x0 + ferrite_ui::widgets::METER_W).flat_map(|x| (y0..y0 + 8).map(move |y| (x, y))).filter(|&(x, y)| t.fb.at(x, y) == ferrite_ui::gfx::GREEN).count()
    };
    let mut t = T::ready();
    t.app.set_layout(0);
    for s in 0..2usize {
        let f = t.app.shown_freq(s as u8, &t.live);
        t.live.slots[s] = ferrite_core::msg::SlotLive { freq: f, squelch_open: true, carrier: true, rssi: -73, ..Default::default() };
    }
    t.wait(300);
    // 17 segments of 8 x 8, their corners rounded
    for s in 0..2 {
        assert!(green(&t, s) > 17 * 56, "slot {s}: S9's bars: {}", green(&t, s));
    }
    t.live.slots[1].rssi = -127;
    t.live.slots[1].squelch_open = false;
    t.wait(3000);
    assert_eq!(green(&t, 1), 0, "B's empty again once closed");
    t.app.set.smeter_dbm = true;
    t.wait(300);
    assert_eq!(green(&t, 0), 0, "dBm: the number only");
    t.app.set.smeter_dbm = false;
    t.wait(300);
    assert!(green(&t, 0) > 17 * 56, "bars again");
    t.app.set_layout(2);
    t.wait(300);
    assert_eq!(green(&t, 0), 0, "watch + activity: none");
}

// ---- probes the shared cov tests ask of whichever UI this is (`ui::home::...`) ----

/// Where the held peak's meter sits (cov/home.rs's peak tests): the single layout's under its settings, the mobile
/// face's under the row's frequency. Its left and top.
pub(crate) fn meter_at(layout: u8, active: u8) -> (i32, i32) {
    use crate::screens::home::layout_home::land::{m_row, M_METER, SINGLE_METER};
    if layout == 1 { SINGLE_METER } else { (M_METER.0, m_row(active) + M_METER.1) }
}

/// HOME-4.1 (cov/home.rs's scanning card): whether a compact card scanning shows its last hit (its row).
pub(crate) const LAST_HIT_ON_COMPACT: bool = true;

/// The held peak's meter's segment pitch (cov/home.rs's peak tests): its segments `pitch` px apart.
pub(crate) fn meter_pitch(_layout: u8) -> i32 {
    10
}

/// Whether a VFO's header too long beside the state drops its "VFO · " (cov/fm.rs: a broadcast slot's programme type).
pub(crate) const HEAD_DROPS_VFO: bool = false;

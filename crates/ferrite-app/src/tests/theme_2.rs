//! Bugs found by going through every way to transmit against every rule for it (Dec 29, 2026): a check made on the
//! main way in and skipped by another, and what a mode or a key-up set up that was still acted on after it was gone.

use super::*;
use crate::aprs::APRS_SLOT;
use crate::remote::BY_BT;
use crate::sat::SAT_SLOT;
use crate::screens::activity::Mode;
use crate::screens::nav::Dest;
use crate::screens::transmit::{data_unkey, dial, sstv_key};
use crate::screens::xb;
use ferrite_core::keys::{PTT_A, PTT_B};
use ferrite_core::sstv::TEST_CARD;
use ferrite_core::txplan::{Refusal, Region};

const F_A: Freq10 = 14_652_000;
const F_B: Freq10 = 44_600_000;

/// A radio that transmits, a callsign set, A on 146.52 and B on 446.0, C on 146.94 MHz.
fn radio() -> T {
    let mut t = T::new();
    t.app.set.backlight = 0;
    t.app.radio.tx_built = true;
    t.app.set_region(Some(Region::Us), false);
    for &b in b"VE7GPL" {
        t.app.set.callsign.push(b);
    }
    for (s, f) in [(0, F_A), (1, F_B), (2, 14_694_000)] {
        let sl = &mut t.app.slots[s];
        (sl.vfo, sl.vfo_mode, sl.cfg) = (f, true, DEFAULT_CFG);
    }
    t.wait(100);
    t.cmds();
    t
}

fn down(t: &mut T, k: Key) {
    t.app.key_down(k, t.t, &store());
    t.wait(200);
}

fn up(t: &mut T, k: Key) {
    t.app.key_up(k, t.t, &store());
    t.wait(200);
}

/// The slots keyed and the frequency each was keyed on.
fn keyed(c: &[RadioCmd]) -> Vec<(u8, Freq10)> {
    let mut plan = 0;
    let mut v = Vec::new();
    for c in c {
        match *c {
            RadioCmd::TxPlan { tx, .. } => plan = tx,
            RadioCmd::Transmit { slot, on: true } | RadioCmd::TransmitData { slot, on: true, .. } => v.push((slot, plan)),
            _ => {}
        }
    }
    v
}

fn unkeyed(c: &[RadioCmd]) -> bool {
    c.iter().any(|c| matches!(c, RadioCmd::Transmit { on: false, .. } | RadioCmd::TransmitData { on: false, .. } | RadioCmd::TxCut { .. }))
}

/// KEY-7.2, KEY-7.1: on the refused screen of slot A, PTT B transmits on B, and on B's PTT A on the active slot:
/// the press went to the slot refused before, another frequency than the PTT's own.
#[test]
fn ptt_on_the_refused_screen_keys_its_own_slot() {
    if ferrite_core::model::MODEL.id == 2 {
        return; // the RM-08 has no PTT B
    }
    for (first, then, want) in [(PTT_A, PTT_B, (1, F_B)), (PTT_B, PTT_A, (0, F_A))] {
        let mut t = radio();
        t.app.radio.batt_cut = true;
        down(&mut t, Key::Ptt(first));
        up(&mut t, Key::Ptt(first));
        assert!(matches!(t.app.screen(), Screen::TxRefused(r) if r.why == Refusal::Battery));
        t.app.radio.batt_cut = false;
        t.cmds();
        down(&mut t, Key::Ptt(then));
        assert_eq!(keyed(&t.cmds()), [want]);
        up(&mut t, Key::Ptt(then));
    }
}

/// TX-3, KEY-7.2: the second PTT answers its own slot's prompt: PTT B on the APRS frequency's prompt for A keys B,
/// on B's frequency, not A.
#[test]
fn ptt_b_on_as_prompt_keys_b() {
    if ferrite_core::model::MODEL.id == 2 {
        return;
    }
    let mut t = radio();
    t.app.set_aprs_mode(true);
    t.wait(100);
    t.app.slots[0].vfo = t.app.aprs_freq();
    t.wait(100);
    down(&mut t, Key::Ptt(PTT_A));
    up(&mut t, Key::Ptt(PTT_A));
    assert!(matches!(t.app.screen(), Screen::Emergency(_)), "{:?}", t.app.screen());
    t.cmds();
    down(&mut t, Key::Ptt(PTT_B));
    assert_eq!(keyed(&t.cmds()), [(1, F_B)]);
}

/// TX-25: unkeys only when every PTT is let go: PTT B tapped with PTT A held leaves A's transmission going.
#[test]
fn a_second_ptt_let_go_leaves_the_first_keyed() {
    let mut t = radio();
    down(&mut t, Key::Ptt(PTT_A));
    assert_eq!(t.app.radio.keyed, Some(0));
    down(&mut t, Key::PTT);
    up(&mut t, Key::PTT);
    let c = t.cmds();
    assert!(!unkeyed(&c), "{c:?}");
    assert!(t.app.radio.keyed == Some(0) && matches!(t.app.screen(), Screen::Transmit(_)), "{:?}", t.app.screen());
    up(&mut t, Key::Ptt(PTT_A));
    assert!(unkeyed(&t.cmds()));
    assert_eq!((t.app.radio.keyed, t.app.screen()), (None, Screen::Home));
}

/// TX-25, VOX-13: PTT pressed while VOX has the transmitter keeps it: a pause in the speech (VOX's end) doesn't
/// unkey with PTT held; its release does.
#[test]
fn vox_ending_leaves_a_held_ptt_keyed() {
    let mut t = radio();
    t.app.set.vox = true;
    t.live.tx.voice = true;
    t.wait(200);
    assert!(t.app.vox_on && t.app.radio.keyed == Some(0));
    down(&mut t, Key::Ptt(PTT_A));
    t.cmds();
    t.live.tx.voice = false;
    t.wait(300);
    let c = t.cmds();
    assert!(!unkeyed(&c) && t.app.radio.keyed == Some(0), "{c:?}");
    up(&mut t, Key::Ptt(PTT_A));
    assert!(unkeyed(&t.cmds()));
    assert!(t.app.radio.keyed.is_none() && !t.app.vox_on);
}

/// LINK-20, HF-23: a remote key-up in HF mode is refused before anything goes out: HF mode's PTT keys the HF
/// frequency, not the slot asked for, so it went out there for a moment and was then let go.
#[test]
fn a_remote_key_up_never_keys_hf_mode() {
    let mut t = radio();
    t.open(Dest::HfMode);
    t.app.set.hf.freq = ferrite_core::freq::mhz(29) + 60_000;
    t.app.set.hf.mode = crate::screens::hf::FM;
    t.wait(100);
    for over in [false, true] {
        if over {
            t.open(Dest::Status);
        }
        t.cmds();
        let r = t.app.remote_key(0, BY_BT, t.t, &store());
        let c = t.cmds();
        assert!(r.is_err() && keyed(&c).is_empty(), "{r:?} {c:?}");
        assert_eq!(t.app.radio.mode, Mode::Hf);
    }
}

/// DTMF-1, KEY-5: hold BACK while the dialer's digits go out unkeys: nobody holds a PTT, and the end of the digits
/// was only looked for on the Transmit screen, so the carrier stayed up until the timeout.
#[test]
fn hold_back_ends_a_dialled_transmission() {
    let mut t = radio();
    assert!(dial(&mut t.app, 0, b"123456"));
    t.live.tx.keyed = true;
    t.wait(100);
    t.cmds();
    t.hold(Key::Exit);
    t.live.tx.dtmf_sent = 1;
    t.wait(500);
    let c = t.cmds();
    assert!(unkeyed(&c), "{c:?}");
    assert_eq!((t.app.radio.keyed, t.app.screen()), (None, Screen::Home));
}

/// DTMF-7, DTMF-11: hold BACK while keyed is a D on air for as long as it is held, and only that.
#[test]
fn hold_back_while_keyed_is_a_long_d() {
    let mut t = radio();
    down(&mut t, Key::Ptt(PTT_A));
    t.cmds();
    down(&mut t, Key::Exit);
    t.wait(1500);
    let d = |c: &[RadioCmd]| c.iter().filter_map(|c| if let RadioCmd::Dtmf { key, on } = c { Some((*key, *on)) } else { None }).collect::<std::vec::Vec<_>>();
    assert_eq!(d(&t.cmds()), [(b'D', true)], "on while held");
    up(&mut t, Key::Exit);
    assert_eq!(d(&t.cmds()), [(b'D', false)]);
    assert!(matches!(t.app.screen(), Screen::Transmit(_)) && t.app.radio.keyed == Some(0));
}

/// HOME-18: no key leaves the Transmit screen (TX-22), but should anything bring home up with PTT held, the keyed slot's
/// card says TX with its red border until the unkey, in every layout (only a data key-up said it).
#[test]
fn home_shows_a_voice_transmission() {
    let dev = Device { tx_built: true, battery_pct: 80, ..Default::default() };
    let draw = |t: &mut T, fb: &mut FrameBuffer| t.app.render(fb, &t.live, &dev, &store());
    for layout in 0..3 {
        let mut t = radio();
        t.app.set.layout = layout;
        let mut fb = FrameBuffer::new();
        let red = |fb: &FrameBuffer| fb.px.iter().filter(|&&p| p == ferrite_ui::gfx::RED).count();
        draw(&mut t, &mut fb);
        let idle = red(&fb);
        down(&mut t, Key::Ptt(PTT_A));
        (t.live.tx.keyed, t.live.tx.slot) = (true, 0);
        t.app.go_home();
        draw(&mut t, &mut fb);
        assert_eq!((t.app.screen(), t.app.radio.keyed), (Screen::Home, Some(0)), "layout {layout}");
        assert_eq!(t.app.state(0, &t.live), ("TX", ferrite_ui::gfx::RED), "layout {layout}");
        assert_ne!(t.app.state(1, &t.live).0, "TX", "only the keyed slot");
        assert!(red(&fb) > idle, "layout {layout}: red on home");
        up(&mut t, Key::Ptt(PTT_A));
        t.live.tx.keyed = false;
        draw(&mut t, &mut fb);
        assert_ne!(t.app.state(0, &t.live).0, "TX", "layout {layout}: gone at the unkey");
    }
}

/// TX-22.4 (ferrite#935): PTT held is the Transmit screen, whatever else is pressed, tapped or held, or turned: on either
/// slot and in HF mode, still keyed. Hold BACK went home, and nothing on home or in its menus said the radio transmitted.
#[test]
fn nothing_leaves_the_transmit_screen_while_ptt_is_held() {
    let mut keys = std::vec![
        Key::Menu, Key::Exit, Key::Up, Key::Down, Key::Left, Key::Right, Key::Slot, Key::VfoMem, Key::Star, Key::Hash,
        Key::Side(1), Key::Side(2), Key::FrontMenu, Key::FrontExit, Key::Push, Key::Band, Key::Dash, Key::Aprs,
    ];
    keys.extend((0..10).map(Key::Digit));
    for (ptt, hf) in [(PTT_A, false), (PTT_B, false), (PTT_A, true)] {
        for &k in &keys {
            for ms in [100, 800, 4000] {
                let mut t = radio();
                if hf {
                    t.open(Dest::HfMode);
                    t.app.set.hf.freq = ferrite_core::freq::mhz(29) + 60_000;
                    t.app.set.hf.mode = crate::screens::hf::FM;
                }
                down(&mut t, Key::Ptt(ptt));
                let keyed = t.app.radio.keyed;
                assert!(keyed.is_some());
                t.live.tx.keyed = true;
                t.live.tx.slot = keyed.unwrap();
                t.press(k, ms);
                t.knob(1);
                t.wait(300);
                let on = matches!(t.app.screen(), Screen::Transmit(_));
                assert!(on && t.app.radio.keyed == keyed, "{k:?} {ms} ms, hf {hf}: {:?} keyed {:?}", t.app.screen(), t.app.radio.keyed);
                up(&mut t, Key::Ptt(ptt));
                assert_eq!(t.app.radio.keyed, None, "{k:?} {ms} ms, hf {hf}: PTT up still unkeys");
            }
        }
    }
}

/// HF-23: HF mode left while keyed (no key does it, TX-22): unkeyed before it stops, not a carrier left up on
/// a receiver being switched away.
#[test]
fn leaving_hf_mode_keyed_unkeys_first() {
    let mut t = radio();
    t.open(Dest::HfMode);
    t.app.set.hf.freq = ferrite_core::freq::mhz(29) + 60_000;
    t.app.set.hf.mode = crate::screens::hf::FM;
    down(&mut t, Key::Ptt(PTT_A));
    assert_eq!(t.app.radio.keyed, Some(3));
    t.cmds();
    t.app.go_home();
    let c = t.cmds();
    let off = c.iter().position(|c| matches!(c, RadioCmd::Hf { on: false, .. })).expect("HF mode left");
    assert!(c.iter().position(|c| matches!(c, RadioCmd::Transmit { slot: 3, on: false })).is_some_and(|u| u < off), "{c:?}");
    up(&mut t, Key::Ptt(PTT_A));
}

/// TX-24.2: a picture asked for while a beacon goes out is refused at once, and the beacon left alone.
#[test]
fn a_picture_never_keys_over_a_frame() {
    let mut t = radio();
    t.app.set_aprs_mode(true);
    t.wait(100);
    assert!(crate::screens::transmit::data_key(&mut t.app, APRS_SLOT, 0, b"Beacon"));
    t.cmds();
    assert!(!sstv_key(&mut t.app, 0, 0));
    let c = t.cmds();
    assert!(!c.iter().any(|c| matches!(c, RadioCmd::TransmitData { .. })), "{c:?}");
    assert!(t.app.radio.data_keyed);
}

/// TX-30: a transmission ends at the timeout, its own screen up or not.
#[test]
fn the_timeout_holds_on_any_screen() {
    let mut t = radio();
    down(&mut t, Key::Ptt(PTT_A));
    t.app.go_home();
    t.cmds();
    t.wait(t.app.set.tx_timeout_s() * 1000);
    assert!(unkeyed(&t.cmds()));
    assert_eq!(t.app.radio.keyed, None);
}

/// TX-30, SAT-9: a satellite uplink ends at the timeout too, on its own pass page.
#[test]
fn the_timeout_ends_an_uplink() {
    let mut t = super::fish_5::pass(1, 0);
    t.app.key_down(Key::Ptt(PTT_A), t.t, &store());
    t.wait(1000);
    assert_eq!(t.app.radio.keyed, Some(SAT_SLOT));
    t.cmds();
    t.wait(t.app.set.tx_timeout_s() * 1000);
    assert!(unkeyed(&t.cmds()));
    assert_eq!(t.app.radio.keyed, None);
    assert_eq!(t.app.screen().name(), "Satellites");
}

/// SSTV-5.4, KEY-5: the SSTV screen left before a picture has keyed (it waits up to 5 s for the store): it isn't
/// sent afterwards from home, on whatever slot is active by then.
#[test]
fn a_picture_waiting_to_key_is_dropped_with_its_screen() {
    let mut t = radio();
    t.open(Dest::Sstv);
    t.app.sstv_send(8, TEST_CARD);
    t.wait(100);
    assert!(t.app.sstv.send.is_some() && !t.app.sstv.stop);
    t.hold(Key::Exit);
    t.app.sstv_sat_tick(&store());
    assert_eq!(t.app.screen(), Screen::Home);
    assert!(t.app.sstv.stop, "the UI task drops it");
}

/// HF-2, SAT-1, XB-2: HF mode, satellites and the repeater don't start while a beacon, a frame or a picture is
/// going out (only a voice key-up refused them), and a page opened before it waits for its end.
#[test]
fn no_mode_starts_under_a_data_transmission() {
    for d in [Dest::HfMode, Dest::Satellites, Dest::Crossband] {
        let mut t = radio();
        t.app.set.xb.flags &= !ferrite_core::msg::XbCfg::ID;
        (t.app.set.xb.side1, t.app.set.xb.side2) = (0, 1);
        t.app.set_region(Some(Region::Us), false);
        assert!(sstv_key(&mut t.app, 0, 0));
        t.cmds();
        t.open(d);
        if d == Dest::Crossband {
            t.tap(Key::Hash);
        }
        let c = t.cmds();
        assert!(
            !c.iter().any(|c| matches!(c, RadioCmd::Hf { on: true, .. } | RadioCmd::SatRx(1..) | RadioCmd::Crossband(Some(_)))),
            "{d:?}: {c:?}"
        );
        assert_eq!(t.app.radio.mode, Mode::Off);
        data_unkey(&mut t.app, 0);
        t.app.go_home();
        t.open(d);
        if d == Dest::Crossband {
            t.tap(Key::Hash);
        }
        assert_ne!(t.app.radio.mode, Mode::Off, "{d:?} after it");
    }
}

/// TX-52, TX-24.2 on a satellite's pass: PTT keys no uplink with Console connected over the cable, nor while data
/// goes out (the Radio task's refusal was answered with an unkey, which cut it).
#[test]
fn the_uplink_meets_ptts_checks() {
    for data in [false, true] {
        let mut t = super::fish_5::pass(1, 0);
        assert_eq!(t.app.screen().name(), "Satellites");
        if data {
            t.app.radio.data_keyed = true;
        } else if ferrite_core::model::CABLE_KEYS {
            continue;
        } else {
            t.app.cable_link = true;
        }
        t.cmds();
        t.app.key_down(Key::Ptt(PTT_A), t.t, &store());
        let c = t.cmds();
        assert!(keyed(&c).is_empty(), "data {data}: {c:?}");
        let want = if data { Refusal::InProgress } else { Refusal::Cable };
        assert!(matches!(t.app.screen(), Screen::TxRefused(r) if r.why == want && r.slot == SAT_SLOT), "{:?}", t.app.screen());
    }
}

/// HOME-15.4, XB-2: a side turned off, or moved to the other side's band, over the link while the repeater runs
/// stops it: only the start was checked.
#[test]
fn the_repeater_stops_when_a_side_no_longer_may() {
    for how in 0..3 {
        let mut t = radio();
        t.app.set.xb.flags &= !ferrite_core::msg::XbCfg::ID;
        (t.app.set.xb.side1, t.app.set.xb.side2) = (0, 1);
        t.open(Dest::Crossband);
        t.tap(Key::Hash);
        t.wait(500);
        assert!(xb::running(&t.app));
        t.cmds();
        match how {
            0 => t.app.slot_tune(1, crate::slotctl::Tune::Quiet(2), &store()).unwrap(),
            1 => t.app.slot_apply(1, &crate::slotctl::SlotChange { freq: Some(14_700_000), ..Default::default() }, &store()).unwrap(),
            _ => t.app.slot_tune(1, crate::slotctl::Tune::Quiet(1), &store()).unwrap(), // muted: it goes on
        }
        t.wait(200);
        let c = t.cmds();
        assert_eq!(c.iter().any(|c| matches!(c, RadioCmd::Crossband(None))), how < 2, "{how}: {c:?}");
        assert_eq!(xb::running(&t.app), how == 2);
        if how < 2 {
        }
    }
}

/// XB-21: a one-way repeater keeps the transmit frequency it started with; the output side given another shift or
/// frequency over the link stops it, or it went on transmitting on the old one.
#[test]
fn a_one_way_side_retuned_stops_the_repeater() {
    let mut t = radio();
    t.app.set.xb.flags &= !ferrite_core::msg::XbCfg::ID;
    (t.app.set.xb.side1, t.app.set.xb.side2) = (0, 1);
    t.app.set.xb.set_dir(1);
    t.open(Dest::Crossband);
    t.tap(Key::Hash);
    t.wait(500);
    assert!(xb::running(&t.app));
    t.app.slot_apply(0, &crate::slotctl::SlotChange { freq: Some(F_A + 5_000), ..Default::default() }, &store()).unwrap();
    t.wait(200);
    assert!(xb::running(&t.app), "the input side only listens: it goes on");
    t.app.slot_apply(1, &crate::slotctl::SlotChange { freq: Some(F_B + 5_000), ..Default::default() }, &store()).unwrap();
    t.wait(200);
    assert!(!xb::running(&t.app));
}

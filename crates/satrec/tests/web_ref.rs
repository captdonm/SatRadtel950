//! The Console's recordings page (web/console/recordings.js) against satrec: with REC_REF_DIR set, a flash image
//! with a voice, an SSTV (ADPCM), a u-law, a deleted and an unfinished recording, and what satrec reads from it,
//! for web/console/test/check_rec.mjs.

use satrec::area::AREA;
use satrec::flash::{Flash, SimFlash};
use satrec::header::Meta;
use satrec::store::{self, Reader, Writer};
use satrec::{Codec, Kind};

fn tone(i: u32, hz: f32, rate: f32) -> i16 {
    ((i as f32 * hz * core::f32::consts::TAU / rate).sin() * 9000.0) as i16
}

fn rec(f: &mut SimFlash, meta: Meta, n: u32, finish: bool) {
    let ix = store::scan(f, &AREA).unwrap();
    let mut w = Writer::begin(f, &AREA, &ix, meta).unwrap();
    let r = meta.codec.rate() as f32;
    for i in 0..n {
        w.push(f, &AREA, tone(i, 700.0 + i as f32 * 0.05, r)).unwrap();
    }
    if finish {
        w.finish(f, &AREA).unwrap();
    }
}

#[test]
fn web_reference() {
    let Ok(dir) = std::env::var("REC_REF_DIR") else { return };
    let mut f = SimFlash::new();
    let name = |s: &str| satrec::header::name16(s);
    rec(&mut f, Meta { codec: Codec::Adpcm5k, kind: Kind::Voice, vis: 0, flags: 0, sat: name("SO-50"), utc: 1_798_560_000 }, 11_777, true);
    rec(&mut f, Meta { codec: Codec::Adpcm8k, kind: Kind::Sstv, vis: 0, flags: 0, sat: name("ISS"), utc: 1_798_563_600 }, 9_001, true);
    rec(&mut f, Meta { codec: Codec::Ulaw8k, kind: Kind::Sstv, vis: 8, flags: 1, sat: name("RS61S"), utc: u32::MAX }, 3_000, true);
    rec(&mut f, Meta { codec: Codec::Adpcm5k, kind: Kind::Voice, vis: 0, flags: 0, sat: name("AO-91"), utc: 1_798_570_000 }, 2_000, true);
    let ix = store::scan(&mut f, &AREA).unwrap();
    let gone = *ix.entries[1].as_ref().unwrap();
    store::delete(&mut f, &AREA, &gone).unwrap();
    // R16: voice at 3 bits, over a page boundary and part of a page
    rec(&mut f, Meta { codec: Codec::Adpcm3k4, kind: Kind::Voice, vis: 0, flags: 0, sat: name("SONATE-2"), utc: 1_798_590_000 }, 1_500, true);
    rec(&mut f, Meta { codec: Codec::Adpcm4k, kind: Kind::Voice, vis: 0, flags: 0, sat: name("PO-101"), utc: 1_798_580_000 }, 2_600, false);
    let ix = store::scan(&mut f, &AREA).unwrap();
    let mut items = Vec::new();
    for e in ix.entries.iter().take(ix.n).flatten() {
        let mut r = Reader::new(e);
        let mut s = Vec::new();
        while let Some(x) = r.next(&mut f, &AREA).unwrap() {
            s.push(x.to_string());
        }
        items.push(format!(
            "{{\"play\":{},\"at\":{},\"sat\":\"{}\",\"samples\":{},\"deleted\":{},\"finished\":{},\"codec\":{},\"data\":[{}]}}",
            satrec::play::Playback::new(e).len(),
            e.at,
            e.meta.sat_name(),
            e.samples,
            e.deleted,
            e.finished,
            e.meta.codec as u8,
            s.join(",")
        ));
    }
    assert_eq!(items.len(), 6);
    std::fs::write(format!("{dir}/rec_image.bin"), &f.mem[..0x30_0000]).unwrap();
    std::fs::write(format!("{dir}/rec_ref.json"), format!("[{}]", items.join(","))).unwrap();
    let _ = f.read(0, &mut [0u8; 4]);
}

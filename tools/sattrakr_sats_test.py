"""Offline checks for sattrakr_sats.py (no radio, no internet):  python3 tools/sattrakr_sats_test.py

The elements are compared with what the firmware's own TLE reader (ferrite_core::sat::tle::parse) makes of the
simulator's sample ISS, SO-50, LilacSat-2 and TEVEL2-4 sets, read back from the simulator byte for byte."""
import os, struct, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sattrakr_sats as S  # noqa: E402

RUST = {  # epoch, ms, 0 0, incl, raan, argp, ma, ecc, n, B* bits: as the radio encodes them
    ("1 25544U 98067A   26304.75703384  .00006360  00000+0  12291-3 0  9994",
     "2 25544  51.6332 344.2755 0007028 332.5119  27.5497 15.49131714592920"):
        "7feb7832d3020000e099c61eb84534cd184a31c628c06b10741b0000c2df555c68e10039",
    ("1 27607U 02058C   26304.82911449  .00000904  00000+0  12403-3 0  9995",
     "2 27607  64.5527  66.1378 0068979 237.1936 122.2515 14.83296838284727"):
        "d3037932eb010000d8f57926d0d36b2700df608d3819de48730d0100465069580e0e0239",
    ("1 40908U 15049K   26304.94554550  .00018681  00000+0  27069-3 0  9992",
     "2 40908  97.4479 347.2901 0007925 107.5381 252.6740 15.55884743616983"):
        "1f2b793283000000985e153a884300cf0803194020fe9a96f51e0000c7eabc5c67eb8d39",
    ("1 63213U 25052D   26304.45667330  .00018502  00000+0  47709-3 0  9993",
     "2 63213  97.3717 201.3703 0003020  36.1670 323.9779 15.39230540 91041"):
        "208678323d02000008be093a58ab067870a58e15b81a1bc1cc0b00004ccbbe5bf121fa39",
}


def main():
    for (l1, l2), want in RUST.items():
        e = S.elements(l1, l2)
        got = (struct.pack("<IH", e[0], e[1]) + b"\0\0" + struct.pack("<7I", *e[2:])).hex()
        assert got == want, f"{l1[2:7]}: {got} != {want}"
    assert S.tones("67.0 Hz (arm timer: 74.4 Hz)") == (670, 744)
    assert S.tones(None) == (0, 0) and S.tones("88.5 Hz") == (885, 0)
    assert S.norad_of("1 A1101U") == 101101 and S.norad_of("1 25544U") == 25544
    with open(S.SATS_COPY, encoding="utf-8") as f:
        sats = __import__("json").load(f)
    l1, l2 = list(RUST)[0]
    tles = {e_n: (nm, l1[:2] + f"{e_n:05d}" + l1[7:], l2[:2] + f"{e_n:05d}" + l2[7:])
            for nm, e_n in [("ISS (ZARYA)", 25544), ("SAUDISAT 1C", 27607), ("SONATE-2", 59112)]}
    chosen, skipped = S.plan(sats, tles)
    names = [s["name"] for s in chosen]
    assert names[:2] == ["ISS", "SO-50"], names
    iss = chosen[0]
    rec = S.record(iss)
    assert len(rec) == S.REC_LEN and rec[2] == len(iss["tps"]) and rec[8:11] == b"ISS"
    sstv = [k for k, t in enumerate(iss["tps"]) if t[5]]
    assert sstv and all(rec[1] & S.SSTV0 << k for k in sstv), "ISS SSTV marked"
    assert all(t[4] == S.BEACON and t[0] == 0 for t in iss["tps"] if t[5]), "SSTV is receive only"
    so50 = S.record(chosen[1])
    assert struct.unpack_from("<IIHHB", so50, 72) == (14_585_000, 43_679_500, 670, 744, S.VOICE)
    assert any(w == "RS-44" for w, _ in skipped), "linear left out"
    print("sattrakr_sats: all checks passed")


if __name__ == "__main__":
    main()

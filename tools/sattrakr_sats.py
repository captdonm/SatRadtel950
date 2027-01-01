"""SpaceOdyssey950: load the radio's satellites from W8CPT-SatTrakR's satellite list and orbit data, over the cable.

    python3 tools/sattrakr_sats.py show                  # what would be sent, no radio needed
    python3 tools/sattrakr_sats.py send [PORT]           # back up the radio's satellites, then send the new list
    python3 tools/sattrakr_sats.py restore FILE [PORT]   # put a backup (sats-backup-....bin) back on the radio

Which satellites (32 at most, the radio's limit):
    (default)            the ones SatTrakR switches on for a new user (on_by_default)
    --all                every satellite the radio can work, SatTrakR's default ones first
    --pick ISS-FM,SO-50  these SatTrakR keys (or NORAD numbers); add --pick more than once if you like

Where the data comes from (each tried in turn; --offline uses only the files):
    satellite list   --sats URL-or-FILE, else SatTrakR's published satellites.json, else the copy beside this tool
    orbit data       --tle URL-or-FILE (repeatable), else the SatTrakR server, else CelesTrak's amateur list,
                     then CelesTrak by NORAD number for any still missing

One radio satellite per NORAD number, with up to 5 transponders: every SatTrakR entry of that satellite (ISS FM,
ISS SSTV, ISS APRS, ISS school contacts) becomes one of its transponders, the main one first. What the RT-950 Pro
can't work is left out and listed: linear (SSB) and data satellites, SSDV, downlinks outside the radio's receive
bands, and decommissioned satellites. SSTV entries are marked SSTV, so the recorder knows them. The radio's
satellite choices (trim, half duplex, power) stay with each NORAD number, as they do when Console sends a list.
"""
import argparse, datetime, json, os, re, struct, sys, time, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

SAT, SAT_INFO, ADD = 12, 13, 0xFFFF  # ferrite_core::link::what::SAT, SAT_INFO, link::ADD
REC_LEN, INFO_LEN, TPS, SATS_MAX = 152, 16, 5, 32  # sat::wire::REC_LEN, INFO_LEN, sat::TPS, link::SATS_MAX
NO_DECL = 0x7FFF
SSTV0 = 4  # sat::Sat::SSTV0: flags bit 2 + k marks transponder k's downlink as SSTV
VOICE, APRS, BEACON = 0, 1, 2  # sat::Kind
Y2000 = 946_684_800

SATS_URLS = ["https://sattrakr.netlify.app/satellites.json"]
SATS_COPY = os.path.join(HERE, "sattrakr-satellites.json")
TLE_URLS = ["https://sattrakr-server.onrender.com/api/tle",
            "https://celestrak.org/NORAD/elements/gp.php?GROUP=amateur&FORMAT=tle"]
TLE_ONE = "https://celestrak.org/NORAD/elements/gp.php?CATNR={}&FORMAT=tle"

# SatTrakR groups the radio can work: FM, its SSTV, APRS. Linear/SSB, Data and Weather need modes it doesn't have.
GROUPS = {"FM Voice", "SSTV", "APRS", "TEVEL2 Group"}


def radio_group(g):
    """A group the radio can work; music beacons (receive-only tunes) are any group with "Music" in its name."""
    return g in GROUPS or "music" in (g or "").lower()


# ---- the radio's bands (ferrite_core::sat::Transponder::in_band, SAT-13, SAT-28) ----

def sat_band(f10):
    return 14_400_000 <= f10 <= 14_800_000 or 43_000_000 <= f10 <= 44_000_000


def rx_band(f10):
    return 6_400_000 <= f10 <= 63_000_000 or 75_600_000 <= f10 <= 130_000_000


def f10(mhz):
    """MHz to the link's 10 Hz units."""
    return int(round(mhz * 100_000)) if mhz else 0


def tones(text):
    """SatTrakR's pl_tone ("67.0 Hz (arm timer: 74.4 Hz)") as (tone, arming tone) in 0.1 Hz."""
    if not text:
        return 0, 0
    nums = [float(x) for x in re.findall(r"(\d+(?:\.\d+)?)\s*Hz", text)]
    tone = int(round(nums[0] * 10)) if nums else 0
    arm = 0
    m = re.search(r"arm[^0-9]*(\d+(?:\.\d+)?)", text, re.I)
    if m:
        arm = int(round(float(m.group(1)) * 10))
    return min(tone, 2541), min(arm, 2541)


# ---- a TLE into the record's elements (as ferrite_core::sat::tle::parse reads it) ----

def _fixed(s, places):
    s = s.strip()
    if not s:
        return None
    v, frac = 0, None
    for c in s:
        if c.isdigit():
            if frac is not None and frac >= places:
                continue
            v = v * 10 + int(c)
            if frac is not None:
                frac += 1
        elif c == "." and frac is None:
            frac = 0
        else:
            return None
    return v * 10 ** (places - (frac or 0))


def _exp(s):
    """B* as a TLE writes it: " 12291-3" is 0.12291e-3 (f32 bits, as the radio keeps it)."""
    s = s.strip()
    neg = s.startswith("-")
    s = s.lstrip("+-")
    if len(s) < 2:
        return None
    m, e = s[:-2], s[-2:]
    mant = _fixed(m, 0)
    if mant is None or e[1] not in "0123456789" or e[0] not in "+- ":
        return None

    def p10(k):  # as the radio's f32 fold: 0.1 or 10 multiplied in |k| times
        a = 1.0
        for _ in range(abs(k)):
            a = _f32(a * (_f32(0.1) if k < 0 else 10.0))
        return a
    v = _f32(_f32(_f32(mant) * p10(-len(m))) * p10(-int(e[1]) if e[0] == "-" else int(e[1])))
    return struct.unpack("<I", struct.pack("<f", -v if neg else v))[0]


def _f32(x):
    """x rounded to an f32, as the radio's arithmetic leaves it."""
    return struct.unpack("<f", struct.pack("<f", x))[0]


def days_to_year(year):
    y = year - 2000
    return y * 365 + (y + 3) // 4


def elements(l1, l2):
    """Lines 1 and 2 as (epoch s since 2000, epoch ms, incl, raan, argp, ma, ecc, n, bstar bits), or None."""
    if len(l1) < 61 or len(l2) < 63 or l1[0] != "1" or l2[0] != "2":
        return None
    yy = _fixed(l1[18:20], 0)
    doy = _fixed(l1[20:32], 8)
    bstar = _exp(l1[53:61])
    if yy is None or yy >= 57 or doy is None or bstar is None:
        return None
    day, frac = doy // 100_000_000, doy % 100_000_000
    if day == 0:
        return None
    ms = frac * 86_400_000 // 100_000_000
    epoch = (days_to_year(2000 + yy) + day - 1) * 86_400 + ms // 1000
    f = [_fixed(l2[8:16], 7), _fixed(l2[17:25], 7), _fixed(l2[34:42], 7), _fixed(l2[43:51], 7),
         _fixed(l2[26:33], 0), _fixed(l2[52:63], 8)]
    if any(x is None or x >= 2 ** 32 for x in f):
        return None
    incl, raan, argp, ma, ecc, n = f
    if n == 0 or ecc >= 10_000_000 or incl > 1_800_000_000:
        return None
    return (epoch, ms % 1000, incl, raan, argp, ma, ecc, n, bstar)


ALPHA5 = "ABCDEFGHJKLMNPQRSTUVWXYZ"  # Alpha-5 catalogue numbers past 99999: A = 10, ... (no I or O)


def norad_of(l1):
    f = l1[2:7].strip()
    try:
        if f[:1].isalpha() and f[:1].upper() in ALPHA5:
            return (10 + ALPHA5.index(f[0].upper())) * 10_000 + int(f[1:])
        return int(f)
    except (ValueError, IndexError):
        return None


def parse_tles(text):
    """Every TLE in a text (2- or 3-line form), or in JSON whose strings hold them: {norad: (name, l1, l2)}."""
    if text.lstrip()[:1] in "[{":
        try:
            strings = []

            def walk(o):
                if isinstance(o, dict):
                    for v in o.values():
                        walk(v)
                elif isinstance(o, list):
                    for v in o:
                        walk(v)
                elif isinstance(o, str):
                    strings.append(o)
            walk(json.loads(text))
            text = "\n".join(strings)
        except ValueError:
            pass
    lines = [l.rstrip() for l in text.replace("\r", "").split("\n")]
    out = {}
    for i in range(len(lines) - 1):
        l1, l2 = lines[i].strip(), lines[i + 1].strip()
        if l1.startswith("1 ") and l2.startswith("2 ") and len(l1) >= 61 and len(l2) >= 63:
            n = norad_of(l1)
            if n is None:
                continue
            name = lines[i - 1].strip() if i > 0 and not lines[i - 1].strip().startswith(("1 ", "2 ")) else ""
            name = name[2:].strip() if name.startswith("0 ") else name
            if elements(l1, l2):
                old = out.get(n)
                if not old or l1[18:32] > old[1][18:32]:  # the newer epoch wins
                    out[n] = (name, l1, l2)
    return out


# ---- the satellite list into the radio's satellites ----

def usable(e):
    """Why a SatTrakR entry can't be a transponder on the radio, or None if it can."""
    if e.get("remove"):
        return "removed from SatTrakR"
    g = e.get("group", "")
    if g.startswith("Decommissioned"):
        return "decommissioned"
    if not radio_group(g):
        return f"{g}: a mode the radio doesn't have"
    if g == "SSTV" and "SSTV" not in (e.get("mode") or "") + (e.get("name") or ""):
        return "SSDV (digital pictures), not SSTV"
    if not e.get("downlink_mhz"):
        return "no downlink"
    return None


def transponder(e):
    """A SatTrakR entry as (up, down, tone, arm, kind, sstv, note) in the link's units."""
    down, up = f10(e.get("downlink_mhz")), f10(e.get("uplink_mhz"))
    tone, arm = tones(e.get("pl_tone"))
    g, note = e.get("group"), ""
    sstv = g == "SSTV"
    kind = APRS if g == "APRS" else VOICE
    if up and not sat_band(up):
        note = f"uplink {e['uplink_mhz']} MHz is outside the radio's 2 m/70 cm transmit bands: receive only"
        up = 0
    if sstv or not up:
        kind, up, tone, arm = BEACON, 0, 0, 0  # receive only (SAT-13): never transmits
    ok = sat_band(down) if up and kind != BEACON else (rx_band(down) or sat_band(down))
    if not ok:
        return None
    return (up, down, tone, arm, kind, sstv, note)


def radio_name(entries):
    """The radio's name for a satellite (16 characters): the keys' common start when there are several
    (ISS-FM, ISS-SSTV, ISS-APRS: ISS), else the entry's name."""
    keys = [e["key"] for e in entries]
    if len(keys) > 1:
        p = keys[0]
        for k in keys[1:]:
            while not k.startswith(p):
                p = p[:-1]
        p = p.rstrip("-_ ")
        if len(p) >= 2:
            return p[:16]
    n = entries[0].get("name") or entries[0]["key"]
    n = re.sub(r"\s*\(.*?\)", "", n).strip() or entries[0]["key"]
    return "".join(c for c in n if 32 <= ord(c) < 127)[:16]


def plan(sats, tles, pick=None, everything=False):
    """The satellites to send, in order, and what was left out and why.

    Returns (chosen, skipped): chosen as dicts {norad, name, status, tps: [...], entries, tle}; skipped as
    (what, why) lines."""
    entries = [e for e in sats["satellites"]]
    skipped = []
    by_sat, order = {}, []
    name_index = {}
    for n, (nm, l1, l2) in tles.items():
        if nm:
            name_index.setdefault(nm.upper(), n)
    for e in entries:
        why = usable(e)
        if why:
            skipped.append((e["key"], why))
            continue
        ids = [n for n in e.get("norad_ids") or [] if n in tles]
        if not ids:
            ids = [name_index[s.upper()] for s in e.get("search_names") or [] if s.upper() in name_index]
        if not ids:
            skipped.append((e["key"], "no orbit data found (no NORAD number in the orbit files)"))
            continue
        n = ids[0]
        if n not in by_sat:
            by_sat[n] = []
            order.append(n)
        by_sat[n].append(e)

    wanted = None
    if pick:
        wanted = {p.strip().upper() for p in pick if p.strip()}

    chosen = []
    for n in order:
        es = by_sat[n]
        if wanted is not None:
            if not any(e["key"].upper() in wanted for e in es) and str(n) not in wanted:
                continue
        elif not everything and not any(e.get("on_by_default") for e in es):
            continue
        es = sorted(es, key=lambda e: (not e.get("on_by_default"), es.index(e)))  # the main mode first
        tps, notes = [], []
        for e in es:
            t = transponder(e)
            if t is None:
                skipped.append((e["key"], f"downlink {e['downlink_mhz']} MHz is outside what the radio receives"))
                continue
            if len(tps) == TPS:
                skipped.append((e["key"], "the satellite already has 5 transponders"))
                continue
            tps.append(t)
            if t[6]:
                notes.append(f"{e['key']}: {t[6]}")
        if not tps:
            continue
        active = " ".join(str(e.get("active") or "") for e in es).lower()
        status = 2 if "unknown" in active else 0
        chosen.append({"norad": n, "name": radio_name(es), "status": status, "tps": tps, "entries": es,
                       "tle": tles[n], "notes": notes, "default": any(e.get("on_by_default") for e in es)})
    if wanted is None:
        chosen.sort(key=lambda s: not s["default"])  # SatTrakR's default satellites first
    for s in chosen[SATS_MAX:]:
        skipped.append((s["name"], f"past the radio's {SATS_MAX} satellites"))
    return chosen[:SATS_MAX], skipped


def record(s):
    """A chosen satellite as the link's SAT record (ferrite_core::sat::wire::encode)."""
    b = bytearray(REC_LEN)
    flags = 0
    for k, t in enumerate(s["tps"]):
        if t[5]:
            flags |= SSTV0 << k
    b[0], b[1], b[2] = s["status"], flags, len(s["tps"])
    struct.pack_into("<I", b, 4, s["norad"])
    nm = s["name"].encode("ascii", "replace")[:16]
    b[8:8 + len(nm)] = nm
    ep, ms, incl, raan, argp, ma, ecc, n, bstar = elements(s["tle"][1], s["tle"][2])
    struct.pack_into("<IH", b, 24, ep, ms)
    struct.pack_into("<7I", b, 32, incl, raan, argp, ma, ecc, n, bstar)
    for k, (up, down, tone, arm, kind, _sstv, _note) in enumerate(s["tps"]):
        struct.pack_into("<IIHHB", b, 72 + 16 * k, up, down, tone, arm, kind)
    return bytes(b)


def info(decl, stamp, written):
    b = bytearray(INFO_LEN)
    struct.pack_into("<hxxII", b, 0, NO_DECL if decl is None else decl, stamp, written)
    return bytes(b)


# ---- fetching ----

def fetch(src, what):
    if os.path.exists(src):
        with open(src, encoding="utf-8") as f:
            return f.read()
    req = urllib.request.Request(src, headers={"User-Agent": "SpaceOdyssey950 sattrakr_sats.py (W8CPT)"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.read().decode("utf-8", "replace")


def load_sats(src, offline):
    tries = [src] if src else ([] if offline else SATS_URLS) + [SATS_COPY]
    for t in tries:
        try:
            d = json.loads(fetch(t, "satellite list"))
            if isinstance(d, dict) and isinstance(d.get("satellites"), list):
                return d, t
            print(f"  {t}: not a SatTrakR satellite list", file=sys.stderr)
        except Exception as e:
            print(f"  {t}: {e}", file=sys.stderr)
    sys.exit("no satellite list: give --sats with SatTrakR's satellites.json")


def load_tles(srcs, offline, need):
    tles, used = {}, []
    tries = list(srcs or []) or ([] if offline else TLE_URLS)
    for t in tries:
        try:
            got = parse_tles(fetch(t, "orbit data"))
        except Exception as e:
            print(f"  {t}: {e}", file=sys.stderr)
            continue
        new = {n: v for n, v in got.items() if n not in tles}
        if new:
            tles.update(new)
            used.append(f"{t} ({len(new)} satellites)")
    if not offline and not srcs:
        for n in sorted(need - set(tles)):
            try:
                got = parse_tles(fetch(TLE_ONE.format(n), "orbit data"))
                if n in got:
                    tles[n] = got[n]
                    used.append(f"CelesTrak NORAD {n}")
            except Exception:
                pass
    return tles, used


# ---- showing and sending ----

def mhz(f):
    return f"{f / 100_000:.3f}"


def show(chosen, skipped, verbose):
    kinds = {VOICE: "voice", APRS: "APRS", BEACON: "receive"}
    for i, s in enumerate(chosen, 1):
        ep = elements(s["tle"][1], s["tle"][2])[0]
        age = (time.time() - (Y2000 + ep)) / 86400
        print(f"{i:2}. {s['name']:<16} NORAD {s['norad']:<6} orbit data {age:4.1f} days old")
        for k, (up, down, tone, arm, kind, sstv, _n) in enumerate(s["tps"], 1):
            line = f"      {k}: down {mhz(down)}"
            if up:
                line += f"  up {mhz(up)}"
            if tone:
                line += f"  tone {tone / 10:.1f}"
            if arm:
                line += f"  arm {arm / 10:.1f}"
            line += f"  {kinds[kind]}" + ("  SSTV" if sstv else "") + f"   ({s['entries'][k - 1]['key']})"
            print(line)
        for n in s["notes"]:
            print(f"      note: {n}")
    print(f"{len(chosen)} satellites (the radio holds {SATS_MAX})")
    if skipped and verbose:
        print("left out:")
        for what, why in skipped:
            print(f"   {what}: {why}")
    elif skipped:
        print(f"{len(skipped)} SatTrakR entries left out (--why lists them)")


def open_radio(port):
    import ferrite_link as fl
    r = fl.Radio(port or fl.resolve_port(None))
    print(f"radio: build {r.build}")
    return r


def backup(r, path):
    got, _ = r.link.read_many(SAT, 0, SATS_MAX)
    inf = dict(r.link.read_many(SAT_INFO, 0, 1)[0]).get(0, b"")
    with open(path, "wb") as f:
        f.write(b"SRSATS1\0" + struct.pack("<HH", len(got), len(inf)) + inf)
        for i, rec in got:
            f.write(struct.pack("<HB", i, len(rec)) + rec)
    return got, inf


def write_list(r, recs, decl, stamp):
    r.link.write_many(SAT, [(ADD, b"")])  # all deleted, one rewrite of the region (LINK-63)
    for i, rec in enumerate(recs):
        r.link.write_many(SAT, [(i, rec)])
        print(f"\r  sent {i + 1}/{len(recs)}", end="", flush=True)
    print()
    r.link.write_many(SAT_INFO, [(0, info(decl, stamp, int(time.time())))])
    back = dict(r.link.read_many(SAT, 0, SATS_MAX)[0])
    bad = [i for i, rec in enumerate(recs) if back.get(i) != rec]
    if bad or len(back) != len(recs):
        sys.exit(f"read back: {len(back)} satellites, {len(bad)} differ from what was sent: send again")
    print(f"read back: all {len(recs)} satellites match")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", choices=["show", "send", "restore"])
    ap.add_argument("args", nargs="*", help="send: [PORT]; restore: FILE [PORT]")
    ap.add_argument("--sats", help="SatTrakR satellites.json: a URL or a file")
    ap.add_argument("--tle", action="append", help="orbit data: a URL or a file (TLE text); more than once is fine")
    ap.add_argument("--pick", action="append", help="SatTrakR keys or NORAD numbers, comma separated")
    ap.add_argument("--all", action="store_true", help="every satellite the radio can work (32 at most)")
    ap.add_argument("--offline", action="store_true", help="only the files given (and the list's copy)")
    ap.add_argument("--why", action="store_true", help="list what was left out and why")
    ap.add_argument("--yes", action="store_true", help="send without asking")
    ap.add_argument("--backup-dir", default=os.path.expanduser("~/ferrite-backups"))
    a = ap.parse_args()

    if a.cmd == "restore":
        if not a.args:
            sys.exit("restore FILE [PORT]")
        data = open(a.args[0], "rb").read()
        if data[:8] != b"SRSATS1\0":
            sys.exit(f"{a.args[0]}: not a SpaceOdyssey950 satellite backup")
        n, li = struct.unpack("<HH", data[8:12])
        inf, p, recs = data[12:12 + li], 12 + li, []
        for _ in range(n):
            i, ln = struct.unpack("<HB", data[p:p + 3])
            recs.append((i, data[p + 3:p + 3 + ln]))
            p += 3 + ln
        r = open_radio(a.args[1] if len(a.args) > 1 else None)
        r.link.write_many(SAT, [(ADD, b"")])
        if recs:
            r.link.write_many(SAT, recs)
        if len(inf) == INFO_LEN:
            r.link.write_many(SAT_INFO, [(0, inf)])
        print(f"restored {len(recs)} satellites from {a.args[0]}")
        return

    print("SatTrakR satellite list:")
    sats, src = load_sats(a.sats, a.offline)
    print(f"  {src}: {len(sats['satellites'])} entries, updated {sats.get('updated', '?')}")
    need = {n for e in sats["satellites"] if not usable(e) for n in e.get("norad_ids") or []}
    print("orbit data:")
    tles, used = load_tles(a.tle, a.offline, need)
    for u in used:
        print(f"  {u}")
    if not tles:
        sys.exit("no orbit data: give --tle with a TLE file or URL")
    pick = [p for x in a.pick or [] for p in x.split(",")] or None
    chosen, skipped = plan(sats, tles, pick, a.all)
    if not chosen:
        sys.exit("no satellites chosen")
    print()
    show(chosen, skipped, a.why)
    if a.cmd == "show":
        return

    recs = [record(s) for s in chosen]
    r = open_radio(a.args[0] if a.args else None)
    os.makedirs(a.backup_dir, exist_ok=True)
    path = os.path.join(a.backup_dir, f"sats-backup-{datetime.datetime.now():%Y%m%d-%H%M%S}.bin")
    k = 2
    while os.path.exists(path):  # never over an earlier backup
        path = path.rsplit(".", 1)[0].split("~")[0] + f"~{k}.bin"
        k += 1
    old, inf = backup(r, path)
    print(f"backup: the radio's {len(old)} satellites -> {path}")
    if not a.yes:
        if input(f"replace the radio's {len(old)} satellites with these {len(recs)}? [y/N] ").strip().lower() != "y":
            sys.exit("nothing sent")
    decl = None
    if len(inf) == INFO_LEN:
        d = struct.unpack("<h", inf[:2])[0]
        decl = None if d == NO_DECL else d  # Console's declination at the radio, kept
    stamp = max(Y2000 + elements(s["tle"][1], s["tle"][2])[0] for s in chosen)
    write_list(r, recs, decl, stamp)
    print(f"done: {len(recs)} satellites from SatTrakR on the radio (restore the old ones: restore {path})")


if __name__ == "__main__":
    main()

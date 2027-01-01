// SpaceOdyssey950 Console: SatTrakR's satellite list and keps into the radio's satellite records.
// The same rules as tools/sattrakr_sats.py (tested byte for byte against it): one radio satellite per NORAD number,
// up to 5 transponders, FM/SSTV/APRS only, SSTV downlinks marked for the recorder, receive-only where the radio
// can't transmit.

export const SAT = 12, SAT_INFO = 13, ADD = 0xffff;
export const REC_LEN = 152, INFO_LEN = 16, TPS = 5, SATS_MAX = 32;
export const NO_DECL = 0x7fff, SSTV0 = 4, Y2000 = 946684800;
export const VOICE = 0, APRS = 1, BEACON = 2;
const GROUPS = new Set(["FM Voice", "SSTV", "APRS", "TEVEL2 Group"]);
// Music beacons (W8CPT): receive-only tune beacons, any SatTrakR group with "Music" in its name.
export const radioGroup = (g) => GROUPS.has(g) || /music/i.test(g || "");

const satBand = (f) => (f >= 14400000 && f <= 14800000) || (f >= 43000000 && f <= 44000000);
const rxBand = (f) => (f >= 6400000 && f <= 63000000) || (f >= 75600000 && f <= 130000000);
const f10 = (mhz) => (mhz ? Math.round(mhz * 100000) : 0);
const f32 = (x) => Math.fround(x);

export function tones(text) {
  if (!text) return [0, 0];
  const nums = [...text.matchAll(/(\d+(?:\.\d+)?)\s*Hz/g)].map((m) => parseFloat(m[1]));
  const tone = nums.length ? Math.round(nums[0] * 10) : 0;
  const m = /arm[^0-9]*(\d+(?:\.\d+)?)/i.exec(text);
  const arm = m ? Math.round(parseFloat(m[1]) * 10) : 0;
  return [Math.min(tone, 2541), Math.min(arm, 2541)];
}

// ---- a TLE into the record's elements (as ferrite_core::sat::tle::parse reads it) ----

function fixed(s, places) {
  s = s.trim();
  if (!s) return null;
  let v = 0n, frac = null;
  for (const c of s) {
    if (c >= "0" && c <= "9") {
      if (frac !== null && frac >= places) continue;
      v = v * 10n + BigInt(c.charCodeAt(0) - 48);
      if (frac !== null) frac++;
    } else if (c === "." && frac === null) frac = 0;
    else return null;
  }
  return v * 10n ** BigInt(places - (frac || 0));
}

function expField(s) {
  s = s.trim();
  const neg = s.startsWith("-");
  s = s.replace(/^[+-]/, "");
  if (s.length < 2) return null;
  const m = s.slice(0, -2), e = s.slice(-2);
  const mant = fixed(m, 0);
  if (mant === null || !/[0-9]/.test(e[1]) || !"+- ".includes(e[0])) return null;
  const p10 = (k) => {
    let a = 1;
    for (let i = 0; i < Math.abs(k); i++) a = f32(a * (k < 0 ? f32(0.1) : 10));
    return a;
  };
  const ev = e[0] === "-" ? -Number(e[1]) : Number(e[1]);
  let v = f32(f32(f32(Number(mant)) * p10(-m.length)) * p10(ev));
  if (neg) v = -v;
  const b = new DataView(new ArrayBuffer(4));
  b.setFloat32(0, v, true);
  return b.getUint32(0, true);
}

const daysToYear = (year) => { const y = year - 2000; return y * 365 + Math.floor((y + 3) / 4); };

export function elements(l1, l2) {
  if (l1.length < 61 || l2.length < 63 || l1[0] !== "1" || l2[0] !== "2") return null;
  const yy = fixed(l1.slice(18, 20), 0), doy = fixed(l1.slice(20, 32), 8), bstar = expField(l1.slice(53, 61));
  if (yy === null || yy >= 57n || doy === null || bstar === null) return null;
  const day = Number(doy / 100000000n), frac = doy % 100000000n;
  if (day === 0) return null;
  const ms = Number((frac * 86400000n) / 100000000n);
  const epoch = (daysToYear(2000 + Number(yy)) + day - 1) * 86400 + Math.floor(ms / 1000);
  const f = [fixed(l2.slice(8, 16), 7), fixed(l2.slice(17, 25), 7), fixed(l2.slice(34, 42), 7),
    fixed(l2.slice(43, 51), 7), fixed(l2.slice(26, 33), 0), fixed(l2.slice(52, 63), 8)];
  if (f.some((x) => x === null || x >= 2n ** 32n)) return null;
  const [incl, raan, argp, ma, ecc, n] = f.map(Number);
  if (n === 0 || ecc >= 10000000 || incl > 1800000000) return null;
  return { epoch, ms: ms % 1000, incl, raan, argp, ma, ecc, n, bstar };
}

const ALPHA5 = "ABCDEFGHJKLMNPQRSTUVWXYZ";
export function noradOf(l1) {
  const f = l1.slice(2, 7).trim();
  if (/^[A-Za-z]/.test(f)) {
    const k = ALPHA5.indexOf(f[0].toUpperCase());
    const rest = Number(f.slice(1));
    return k < 0 || !Number.isInteger(rest) ? null : (10 + k) * 10000 + rest;
  }
  const n = Number(f);
  return f && Number.isInteger(n) ? n : null;
}

// Every TLE in a text (2- or 3-line), or in JSON whose strings hold them: Map norad -> {name, l1, l2}.
export function parseTles(text) {
  const t = text.trimStart();
  if (t[0] === "[" || t[0] === "{") {
    try {
      const strings = [];
      const walk = (o) => {
        if (Array.isArray(o)) o.forEach(walk);
        else if (o && typeof o === "object") Object.values(o).forEach(walk);
        else if (typeof o === "string") strings.push(o);
      };
      walk(JSON.parse(text));
      text = strings.join("\n");
    } catch { /* plain text after all */ }
  }
  const lines = text.replace(/\r/g, "").split("\n").map((l) => l.trimEnd());
  const out = new Map();
  for (let i = 0; i < lines.length - 1; i++) {
    const l1 = lines[i].trim(), l2 = lines[i + 1].trim();
    if (!(l1.startsWith("1 ") && l2.startsWith("2 ") && l1.length >= 61 && l2.length >= 63)) continue;
    const n = noradOf(l1);
    if (n === null || !elements(l1, l2)) continue;
    let name = i > 0 && !/^[12] /.test(lines[i - 1].trim()) ? lines[i - 1].trim() : "";
    if (name.startsWith("0 ")) name = name.slice(2).trim();
    const old = out.get(n);
    if (!old || l1.slice(18, 32) > old.l1.slice(18, 32)) out.set(n, { name, l1, l2 });
  }
  return out;
}

// ---- the list into the radio's satellites ----

export function usable(e) {
  if (e.remove) return "removed from SatTrakR";
  const g = e.group || "";
  if (g.startsWith("Decommissioned")) return "decommissioned";
  if (!radioGroup(g)) return `${g}: a mode the radio doesn't have`;
  if (g === "SSTV" && !((e.mode || "") + (e.name || "")).includes("SSTV")) return "SSDV (digital pictures), not SSTV";
  if (!e.downlink_mhz) return "no downlink";
  return null;
}

export function transponder(e) {
  let down = f10(e.downlink_mhz), up = f10(e.uplink_mhz);
  let [tone, arm] = tones(e.pl_tone);
  const g = e.group, sstv = g === "SSTV";
  let kind = g === "APRS" ? APRS : VOICE, note = "";
  if (up && !satBand(up)) {
    note = `uplink ${e.uplink_mhz} MHz is outside the radio's 2 m/70 cm transmit bands: receive only`;
    up = 0;
  }
  if (sstv || !up) { kind = BEACON; up = 0; tone = 0; arm = 0; }
  const ok = up && kind !== BEACON ? satBand(down) : rxBand(down) || satBand(down);
  if (!ok) return null;
  return { up, down, tone, arm, kind, sstv, note, key: e.key };
}

export function radioName(entries) {
  const keys = entries.map((e) => e.key);
  if (keys.length > 1) {
    let p = keys[0];
    for (const k of keys.slice(1)) while (!k.startsWith(p)) p = p.slice(0, -1);
    p = p.replace(/[-_ ]+$/, "");
    if (p.length >= 2) return p.slice(0, 16);
  }
  let n = (entries[0].name || entries[0].key).replace(/\s*\(.*?\)/g, "").trim() || entries[0].key;
  return [...n].filter((c) => c.charCodeAt(0) >= 32 && c.charCodeAt(0) < 127).join("").slice(0, 16);
}

// The other names a satellite goes by (shown in brackets beside its radio name): from SatTrakR's names
// ("SO-131 (UNNE-1B)") and search names ("SAUDISAT 1C"), not the name itself, callsigns or notes, 3 at most.
const NOT_NAMES = new Set(["LISTENONLY", "B", "DVBSVIDEO"]);
const normName = (x) => x.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toUpperCase().replace(/[^A-Z0-9]/g, "");
const callsign = (x) => /^[A-Z]{1,2}[0-9][A-Z]{2,3}$/i.test(x.trim());
export function aka(entries, name) {
  const seen = new Set([normName(name)]), out = [];
  const add = (x) => {
    x = x.trim();
    const n = normName(x);
    if (!n || seen.has(n) || NOT_NAMES.has(n) || callsign(x)) return;
    for (const k of seen) if (n.startsWith(k) || k.startsWith(n)) { if (Math.abs(n.length - k.length) <= 1) return; }
    seen.add(n); out.push(x);
  };
  for (const e of entries) {
    for (const m of (e.name || "").matchAll(/\(([^)]*)\)/g)) m[1].split(",").forEach(add);
    const bare = (e.name || "").replace(/\s*\(.*?\)/g, "").trim();
    if (bare && !bare.includes(" ")) add(bare);
  }
  for (const e of entries) {
    for (const sn of e.search_names || []) {
      const m = /^(.*?)\s*\((.*)\)$/.exec(sn);
      if (m) { add(m[1]); add(m[2]); } else add(sn);
    }
  }
  return out.slice(0, 3);
}

// Every satellite the radio could hold from this list, in list order, and what can't be: {sats, skipped}.
// Each sat: {norad, name, status, tps, entries, tle, notes, def (SatTrakR switches it on by default)}.
export function candidates(list, tles) {
  const skipped = [], bySat = new Map();
  const byName = new Map();
  for (const [n, t] of tles) if (t.name && !byName.has(t.name.toUpperCase())) byName.set(t.name.toUpperCase(), n);
  for (const e of list.satellites) {
    const why = usable(e);
    if (why) { skipped.push([e.key, why]); continue; }
    let ids = (e.norad_ids || []).filter((n) => tles.has(n));
    if (!ids.length) ids = (e.search_names || []).map((s) => byName.get(s.toUpperCase())).filter((n) => n !== undefined);
    if (!ids.length) { skipped.push([e.key, "no orbit data found (no NORAD number in the orbit files)"]); continue; }
    if (!bySat.has(ids[0])) bySat.set(ids[0], []);
    bySat.get(ids[0]).push(e);
  }
  const sats = [];
  for (const [norad, es0] of bySat) {
    const es = es0.map((e, i) => [e, i]).sort((a, b) => (!a[0].on_by_default - !b[0].on_by_default) || a[1] - b[1]).map((x) => x[0]);
    const tps = [], notes = [];
    for (const e of es) {
      const t = transponder(e);
      if (!t) { skipped.push([e.key, `downlink ${e.downlink_mhz} MHz is outside what the radio receives`]); continue; }
      if (tps.length === TPS) { skipped.push([e.key, "the satellite already has 5 transponders"]); continue; }
      tps.push(t);
      if (t.note) notes.push(`${e.key}: ${t.note}`);
    }
    if (!tps.length) continue;
    const active = es.map((e) => String(e.active || "")).join(" ").toLowerCase();
    const name = radioName(es);
    sats.push({ norad, name, aka: aka(es, name), status: active.includes("unknown") ? 2 : 0, tps, entries: es,
      tle: tles.get(norad), notes, def: es.some((e) => e.on_by_default), group: es[0].group || "" });
  }
  return { sats, skipped };
}

// The default choice, as the Python tool's: SatTrakR's default satellites (or all), defaults first, 32 at most.
export function defaultPick(sats, everything = false) {
  const chosen = sats.filter((s) => everything || s.def);
  return [...chosen.filter((s) => s.def), ...chosen.filter((s) => !s.def)].slice(0, SATS_MAX);
}

export function record(s) {
  const b = new Uint8Array(REC_LEN), v = new DataView(b.buffer);
  let flags = 0;
  s.tps.forEach((t, k) => { if (t.sstv) flags |= SSTV0 << k; });
  b[0] = s.status; b[1] = flags; b[2] = s.tps.length;
  v.setUint32(4, s.norad, true);
  const nm = [...s.name].slice(0, 16).map((c) => { const x = c.charCodeAt(0); return x >= 32 && x < 127 ? x : 63; });
  b.set(nm, 8);
  const e = elements(s.tle.l1, s.tle.l2);
  v.setUint32(24, e.epoch, true); v.setUint16(28, e.ms, true);
  [e.incl, e.raan, e.argp, e.ma, e.ecc, e.n, e.bstar].forEach((x, k) => v.setUint32(32 + 4 * k, x, true));
  s.tps.forEach((t, k) => {
    const o = 72 + 16 * k;
    v.setUint32(o, t.up, true); v.setUint32(o + 4, t.down, true);
    v.setUint16(o + 8, t.tone, true); v.setUint16(o + 10, t.arm, true); b[o + 12] = t.kind;
  });
  return b;
}

export function info(decl, stamp, written) {
  const b = new Uint8Array(INFO_LEN), v = new DataView(b.buffer);
  v.setInt16(0, decl === null || decl === undefined ? NO_DECL : decl, true);
  v.setUint32(4, stamp, true); v.setUint32(8, written, true);
  return b;
}

export const ageDays = (s) => (Date.now() / 1000 - (Y2000 + elements(s.tle.l1, s.tle.l2).epoch)) / 86400;

// A record read back from the radio, for showing what it holds now: {norad, name}.
export function peek(rec) {
  const v = new DataView(rec.buffer, rec.byteOffset, rec.byteLength);
  let name = "";
  for (let i = 8; i < 24 && rec[i]; i++) name += String.fromCharCode(rec[i]);
  return { norad: v.getUint32(4, true), name, epoch: v.getUint32(24, true) };
}

// The Python tool's backup file (SRSATS1): records [(index, bytes)] and the info record.
export function backupFile(recs, inf) {
  const parts = [new TextEncoder().encode("SRSATS1\0")];
  const h = new Uint8Array(4), hv = new DataView(h.buffer);
  hv.setUint16(0, recs.length, true); hv.setUint16(2, inf ? inf.length : 0, true);
  parts.push(h);
  if (inf) parts.push(inf);
  for (const [i, r] of recs) {
    const x = new Uint8Array(3 + r.length), xv = new DataView(x.buffer);
    xv.setUint16(0, i, true); x[2] = r.length; x.set(r, 3);
    parts.push(x);
  }
  const out = new Uint8Array(parts.reduce((a, p) => a + p.length, 0));
  let o = 0;
  for (const p of parts) { out.set(p, o); o += p.length; }
  return out;
}

export function readBackup(bytes) {
  const tag = new TextDecoder().decode(bytes.slice(0, 8));
  if (tag !== "SRSATS1\0") throw new Error("not a SpaceOdyssey950 satellite backup");
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const n = v.getUint16(8, true), li = v.getUint16(10, true);
  const inf = bytes.slice(12, 12 + li), recs = [];
  let p = 12 + li;
  for (let k = 0; k < n; k++) {
    const i = v.getUint16(p, true), len = bytes[p + 2];
    recs.push([i, bytes.slice(p + 3, p + 3 + len)]);
    p += 3 + len;
  }
  return { recs, inf };
}

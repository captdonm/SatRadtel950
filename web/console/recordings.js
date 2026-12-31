// W8CPT-SpaceOdyssey950 (R7): the pass recorder's recordings read off the radio over the cable, as WAV files.
// The same format as crates/satrec (header.rs, store.rs, adpcm.rs, area.rs): a 64-byte "SREC" header at a sector's
// start, then 256-byte pages of IMA ADPCM blocks (4-byte head: predictor, step index, 0) or u-law bytes.
// Nothing here writes to the radio: deleting is the radio's (# and * on its Recordings page).

export const PAGE = 256, SECTOR = 4096, HEADER_LEN = 64, NO_TIME = 0xffffffff;
// satrec::area::PHASE1, in order: the area is these extents end to end
export const EXTENTS = [
  [0x22a000, 0x240000], // R15: past the five SSTV picture slots, the rest of the language packs
  [0x250000, 0x280000], // the custom screens' part past its first 64 KB
  [0x290000, 0x2c0000], // the fonts' part past its first 64 KB
  [0x0c8000, 0x0e0000], // free
  [0x099000, 0x0af000], // R16: the text pack past English, then the packet mailbox's (planned) room, but its last sector (R9: the last known position)
  [0x0b1000, 0x0c0000], // R16: the word list past English
];
export const AREA_LEN = EXTENTS.reduce((n, [a, b]) => n + b - a, 0);
export const CODECS = { 1: { name: "u-law 8 kHz", rate: 8000, perPage: PAGE }, 2: { name: "ADPCM 8 kHz", rate: 8000, perPage: 504 }, 3: { name: "ADPCM 5 kHz", rate: 5000, perPage: 504 }, 4: { name: "ADPCM 4 kHz", rate: 4000, perPage: 504 }, 5: { name: "ADPCM 3-bit 4 kHz", rate: 4000, perPage: 672 } };

// An area offset to the flash address (satrec Area::addr).
export function addr(at) {
  for (const [a, b] of EXTENTS) {
    if (at < b - a) return a + at;
    at -= b - a;
  }
  throw new Error("past the recorder area's end");
}

// CRC-32/ISO-HDLC (ferrite_core::part::crc32 from 0)
let CRC_T;
export function crc32(b) {
  if (!CRC_T) {
    CRC_T = new Uint32Array(256);
    for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; CRC_T[n] = c >>> 0; }
  }
  let c = 0xffffffff;
  for (const x of b) c = CRC_T[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

const u32 = (b, i) => (b[i] | (b[i + 1] << 8) | (b[i + 2] << 16) | (b[i + 3] << 24)) >>> 0;

// satrec Meta::from_bytes: {codec, kind, vis, flags, sat, utc, samples|null, deleted} or null
export function parseHeader(b) {
  if (b.length < HEADER_LEN || b[0] !== 0x53 || b[1] !== 0x52 || b[2] !== 0x45 || b[3] !== 0x43 || b[4] !== 1) return null;
  if (crc32(b.subarray(0, 29)) !== u32(b, 29)) return null;
  if (!CODECS[b[5]] || (b[6] !== 1 && b[6] !== 2)) return null;
  let n = 9; while (n < 25 && b[n] !== 0) n++;
  const sat = String.fromCharCode(...b.subarray(9, n));
  const samples = u32(b, 40);
  return { codec: b[5], kind: b[6] === 2 ? "SSTV" : "Voice", vis: b[7], flags: b[8], sat, utc: u32(b, 25),
    samples: samples === 0xffffffff ? null : samples, deleted: b[44] !== 0xff };
}

const adpcmHeadOk = (p) => p[2] <= 88 && p[3] === 0;

// read(addr, len) -> Promise<Uint8Array>, len <= 232. The recordings, oldest first, deleted ones included
// (each {at, ...header, samples, finished, ms}).
export async function scan(read) {
  const out = [];
  let at = 0;
  while (at < AREA_LEN && out.length < 64) {
    const h = parseHeader(await read(addr(at), HEADER_LEN));
    if (!h) break;
    const c = CODECS[h.codec];
    let samples = h.samples, finished = samples !== null;
    if (!finished) {
      // a recording the power cut: its pages until the first that isn't one (satrec samples_from_pages)
      let pages = 0;
      for (let p = at + PAGE; p + PAGE <= AREA_LEN; p += PAGE) {
        const head = await read(addr(p), 4);
        const erased = head.every((x) => x === 0xff);
        if (erased || (h.codec !== 1 && !adpcmHeadOk(head))) break;
        pages++;
      }
      samples = pages * c.perPage;
    }
    const pages = Math.ceil(samples / c.perPage);
    const end = Math.min(Math.max(Math.ceil((at + PAGE + pages * PAGE) / SECTOR) * SECTOR, at + SECTOR), AREA_LEN);
    out.push({ ...h, at, samples, finished, pages, ms: Math.floor(samples * 1000 / c.rate), rate: c.rate });
    at = end;
  }
  return out;
}

// ---- decoding (satrec adpcm.rs, ferrite_core::rxaudio::ulaw_decode) ----
const INDEX = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const STEP = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143,
  157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707,
  1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899,
  15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767];
const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);

export function decodeAdpcmPage(page, n, out, o) {
  if (!adpcmHeadOk(page)) { out.fill(0, o, o + n); return; } // a damaged block plays as silence
  let pred = (page[0] | (page[1] << 8)) << 16 >> 16, index = page[2];
  for (let i = 0; i < n; i++) {
    const b = page[4 + (i >> 1)];
    const code = i & 1 ? b >> 4 : b & 15;
    const step = STEP[index];
    let delta = step >> 3;
    if (code & 4) delta += step;
    if (code & 2) delta += step >> 1;
    if (code & 1) delta += step >> 2;
    pred = clamp(code & 8 ? pred - delta : pred + delta, -32768, 32767);
    index = clamp(index + INDEX[code], 0, 88);
    out[o + i] = pred;
  }
}

// R16: 3-bit ADPCM (satrec adpcm3.rs): the same head and steps, codes 3 bits each, low bits first across bytes
const INDEX3 = [-1, -1, 1, 2];
export function decodeAdpcm3Page(page, n, out, o) {
  if (!adpcmHeadOk(page)) { out.fill(0, o, o + n); return; }
  let pred = (page[0] | (page[1] << 8)) << 16 >> 16, index = page[2];
  for (let i = 0; i < n; i++) {
    let code = 0;
    for (let b = 0; b < 3; b++) { const bit = i * 3 + b; code |= ((page[4 + (bit >> 3)] >> (bit & 7)) & 1) << b; }
    const step = STEP[index];
    let delta = step >> 2;
    if (code & 2) delta += step;
    if (code & 1) delta += step >> 1;
    pred = clamp(code & 4 ? pred - delta : pred + delta, -32768, 32767);
    index = clamp(index + INDEX3[code & 3], 0, 88);
    out[o + i] = pred;
  }
}
// The bytes of a page `want` samples need, and the page decoded, by coding.
const pageBytes = (codec, want) => codec === 1 ? want : codec === 5 ? 4 + Math.ceil(want * 3 / 8) : 4 + Math.ceil(want / 2);
function decodePage(codec, page, want, out, o) {
  if (codec === 1) for (let i = 0; i < want; i++) out[o + i] = ulawDecode(page[i]);
  else if (codec === 5) decodeAdpcm3Page(page, want, out, o);
  else decodeAdpcmPage(page, want, out, o);
}

export function ulawDecode(u) {
  u = ~u & 0xff;
  const t = ((((u & 15) << 3) + 0x84) << ((u >> 4) & 7));
  return u & 0x80 ? 0x84 - t : t - 0x84;
}

// A recording's samples (Int16Array). progress(done, total) in pages.
export async function samples(read, e, progress = () => {}) {
  const c = CODECS[e.codec];
  const out = new Int16Array(e.samples);
  if (read.many) {
    // R11c: every page's bytes asked for at once (pipelined), then decoded
    const spans = [];
    for (let left = e.samples, p = e.at + PAGE; left > 0; left -= c.perPage, p += PAGE) {
      const want = Math.min(left, c.perPage);
      spans.push([addr(p), pageBytes(e.codec, want)]);
    }
    const pages = await read.many(spans, (d, n) => progress(Math.round(d / n * spans.length), spans.length));
    let o = 0, left = e.samples;
    for (const b of pages) {
      const want = Math.min(left, c.perPage);
      const page = new Uint8Array(PAGE);
      page.set(b);
      decodePage(e.codec, page, want, out, o);
      o += want; left -= want;
    }
    return out;
  }
  let left = e.samples, o = 0, p = e.at + PAGE, k = 0;
  while (left > 0) {
    const want = Math.min(left, c.perPage);
    const page = new Uint8Array(PAGE);
    // a page in reads of 232 bytes at most (the link's DATA_READ)
    const bytes = pageBytes(e.codec, want);
    for (let off = 0; off < bytes; off += 232) page.set(await read(addr(p) + off, Math.min(232, bytes - off)), off);
    decodePage(e.codec, page, want, out, o);
    o += want; left -= want; p += PAGE;
    progress(++k, e.pages);
  }
  return out;
}

// R8: an SSTV picture recorded from its start lacks the VIS header heard before it (the mode's code): made again
// here (satrec play.rs VisSynth), after a quarter second of quiet, so Robot36 and the like find the mode.
export const LEAD_MS = 250, VIS_AMP = 12000;
export function visTones(vis) {
  const t = [[1900, 300000], [1200, 10000], [1900, 300000], [1200, 30000]];
  for (let k = 0; k < 7; k++) t.push([(vis >> k) & 1 ? 1100 : 1300, 30000]);
  let ones = 0; for (let k = 0; k < 7; k++) ones += (vis >> k) & 1;
  t.push([ones % 2 ? 1100 : 1300, 30000], [1200, 30000]);
  return t;
}
export function visSynth(vis, rate) {
  const out = [];
  let us = 0, n = 0, phase = 0;
  for (const [hz, d] of visTones(vis)) {
    us += d;
    const end = Math.floor(us * rate / 1e6);
    for (; n < end; n++) { out.push(Math.round(Math.sin(phase) * VIS_AMP)); phase += 2 * Math.PI * hz / rate; }
  }
  return Int16Array.from(out);
}
// The samples to play or save: an SSTV picture's made-up VIS first, when its mode is known.
export function playable(e, x) {
  if (e.kind !== "SSTV" || !e.vis) return x;
  const lead = Math.floor(e.rate * LEAD_MS / 1000), v = visSynth(e.vis, e.rate);
  const out = new Int16Array(lead + v.length + x.length);
  out.set(v, lead); out.set(x, lead + v.length);
  return out;
}

// R11d: 4 and 5 kHz recordings made 8 kHz for playing (phones play some low rates as silence), linear; [samples, rate].
export function to8k(x, rate) {
  if (rate >= 8000) return [x, rate];
  const n = Math.floor(x.length * 8000 / rate), out = new Int16Array(n);
  for (let i = 0; i < n; i++) {
    const t = i * rate / 8000, k = Math.floor(t), f = t - k;
    const a = x[k] ?? 0, b = x[k + 1] ?? a;
    out[i] = Math.round(a + (b - a) * f);
  }
  return [out, 8000];
}

// The loudest sample, as a percentage of full scale (a recording of silence shows 0-1 %).
export function peak(x) {
  let m = 0;
  for (const v of x) m = Math.max(m, Math.abs(v));
  return Math.round(m * 100 / 32768);
}

// A 16-bit mono WAV file of the samples.
export function wav(x, rate) {
  const b = new ArrayBuffer(44 + x.length * 2), v = new DataView(b);
  const s = (i, t) => { for (let k = 0; k < 4; k++) v.setUint8(i + k, t.charCodeAt(k)); };
  s(0, "RIFF"); v.setUint32(4, 36 + x.length * 2, true); s(8, "WAVE"); s(12, "fmt ");
  v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true); v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true); s(36, "data"); v.setUint32(40, x.length * 2, true);
  for (let i = 0; i < x.length; i++) v.setInt16(44 + i * 2, x[i], true);
  return new Uint8Array(b);
}

// The file name: sat, date and time (UTC), kind.
export function fileName(e) {
  const sat = (e.sat || "recording").replace(/[^A-Za-z0-9-]+/g, "-");
  let when = "no-clock";
  if (e.utc !== NO_TIME) {
    const d = new Date(e.utc * 1000), p = (n) => String(n).padStart(2, "0");
    when = `${d.getUTCFullYear()}${p(d.getUTCMonth() + 1)}${p(d.getUTCDate())}-${p(d.getUTCHours())}${p(d.getUTCMinutes())}Z`;
  }
  return `${sat}_${when}_${e.kind}.wav`;
}

// The link's DATA_READ (op 0: address, length) as `read`, BUSY retried.
export function linkReader(link) {
  // R11: over Bluetooth, 64 bytes a request (the list's header reads went through, the 232-byte reads didn't come back)
  const most = link.port?.slow ? 64 : 232;
  const one = linkRead(link);
  const read = async (a, n) => {
    if (n <= most) return one(a, n);
    const out = new Uint8Array(n);
    for (let o = 0; o < n; o += most) out.set(await one(a + o, Math.min(most, n - o)), o);
    return out;
  };
  // R11c: many spans at once, pipelined ([[addr, len]] -> [Uint8Array]), each span cut to `most`
  read.many = async (spans, progress = () => {}) => {
    const parts = [];
    spans.forEach(([a, n], k) => { for (let o = 0; o < n; o += most) parts.push([k, o, a + o, Math.min(most, n - o)]); });
    const payloads = parts.map(([, , a, n]) => Uint8Array.of(0, a & 0xff, (a >> 8) & 0xff, (a >> 16) & 0xff, (a >>> 24) & 0xff, n));
    // R11e: one at a time: several in flight lost answers over the radio's Bluetooth (Dec 30), and the cable is quick anyway
    const got = await link.pipeline(0x61, payloads, 1, progress);
    const out = spans.map(([, n]) => new Uint8Array(n));
    parts.forEach(([k, o, , n], i) => {
      if (got[i].rest.length !== n) throw new Error(`the radio answered ${got[i].rest.length} bytes, not ${n}`);
      out[k].set(got[i].rest, o);
    });
    return out;
  };
  return read;
}

function linkRead(link) {
  return async (a, n) => {
    const payload = Uint8Array.of(0, a & 0xff, (a >> 8) & 0xff, (a >> 16) & 0xff, (a >>> 24) & 0xff, n);
    for (let tries = 0; ; tries++) {
      const r = await link.ask(0x61, payload);
      if (r.status === 0 && r.rest.length === n) return r.rest;
      if (r.status !== 7 || tries > 200) throw new Error(`the radio answered ${r.status} reading 0x${a.toString(16)}`);
      await new Promise((res) => setTimeout(res, 20));
    }
  };
}

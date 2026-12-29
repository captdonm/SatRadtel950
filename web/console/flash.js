// W8CPT-SpaceOdyssey950 Firmware: the update file (.ffw) checked and installed from the browser, the way
// tools/flash.py and tools/ffw.py do it (ported line for line where it matters):
//   1. the .ffw (format ferrite-update-1, one RT-950 Pro build) read and checked whole: manifest, every file's size
//      and SHA-256, the MCU image (vectors, model tags, size, build ID), every SPI part's header and target;
//   2. the MCU image through the stock bootloader (entered with Ferrite's link REBOOT and a probe flood);
//   3. once Ferrite runs again, the SPI parts over the link (DATA_WRITE erase/program, CRC read back, layout stamp).
// For a radio that already runs Ferrite (or SpaceOdyssey950) with the same storage layout. A radio on Radtel's own
// firmware, or a change of layout, goes through Ferrite Console, which takes the full backup and moves the data.

import { Link } from "./link.js";

// ---- the .ffw container (a zip) ----

const td = new TextDecoder();
const u16 = (b, o) => b[o] | (b[o + 1] << 8);
const u32 = (b, o) => (b[o] | (b[o + 1] << 8) | (b[o + 2] << 16) | (b[o + 3] << 24)) >>> 0;

async function inflateRaw(data) {
  const ds = new DecompressionStream("deflate-raw");
  const out = new Response(new Blob([data]).stream().pipeThrough(ds));
  return new Uint8Array(await out.arrayBuffer());
}

// The zip's entries in order: [{name, method, data}] (stored or deflated), from the central directory.
export async function unzip(buf) {
  const b = new Uint8Array(buf);
  let eocd = -1;
  for (let i = b.length - 22; i >= Math.max(0, b.length - 65557); i--) {
    if (u32(b, i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Refused(["not a .ffw file (not a zip)"]);
  const n = u16(b, eocd + 10);
  let p = u32(b, eocd + 16);
  const out = [];
  for (let k = 0; k < n; k++) {
    if (u32(b, p) !== 0x02014b50) throw new Refused(["a damaged .ffw file (its zip directory)"]);
    const method = u16(b, p + 10), csize = u32(b, p + 20), nlen = u16(b, p + 28), xlen = u16(b, p + 30),
      clen = u16(b, p + 32), local = u32(b, p + 42);
    const name = td.decode(b.slice(p + 46, p + 46 + nlen));
    const lnlen = u16(b, local + 26), lxlen = u16(b, local + 28);
    const raw = b.slice(local + 30 + lnlen + lxlen, local + 30 + lnlen + lxlen + csize);
    let data;
    if (method === 0) data = raw;
    else if (method === 8) data = await inflateRaw(raw);
    else throw new Refused([`${name}: a zip method (${method}) this page doesn't read`]);
    out.push({ name, method, data });
    p += 46 + nlen + xlen + clen;
  }
  return out;
}

export class Refused extends Error {
  constructor(problems) { super(problems.join("\n")); this.problems = problems; }
}

const hex = (b) => [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
export async function sha256(b) { return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", b))); }

let crcTable = null;
export function crc32(b) { // zlib's
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; crcTable[n] = c >>> 0; }
  }
  let c = 0xffffffff;
  for (const x of b) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// ---- tools/btf.py: the BTF the bootloader takes ----

const BLOCK = 0x400, KEY_OFF = 0x400, ENC_START = 0x800, APP_BASE = 0x08003000;
export const MODEL_OFF = 0x3e0, MODEL_OFF_BOOT = 0x7e0, BOOT_MAX = 0xfd000, FERRITE_MAX = 0xed000;
const MODEL_TAG = new TextEncoder().encode("RT-950      ");
const FERRITE_MARK = new TextEncoder().encode("Ferrite terminal");
const BTF_MAX = 0xed000 + 0x400;

const rot = (v, n, left) => { n %= 8; return n ? (left ? ((v << n) | (v >> (8 - n))) : ((v >> n) | (v << (8 - n)))) & 0xff : v; };
function expand(key) {
  const out = new Uint8Array(128);
  for (let r = 0; r < 8; r++) for (let i = 0; i < 16; i++) out[r * 16 + i] = rot(key[i], r, i < 8);
  return out;
}
function crypt(buf, key) {
  const ks = expand(key), out = Uint8Array.from(buf);
  const end = (Math.ceil(out.length / BLOCK) - 1) * BLOCK; // the last block stays plain
  for (let i = ENC_START; i < end; i++) {
    const k = ks[i % 128], p = out[i];
    if (p !== 0 && p !== 0xff && p !== k && p !== (k ^ 0xff)) out[i] = p ^ k;
  }
  return out;
}
export function btfUnpack(btf) {
  if (btf.length < ENC_START) throw new Error("file too short to be a BTF");
  const plain = crypt(btf, btf.slice(KEY_OFF, KEY_OFF + 16));
  const img = new Uint8Array(KEY_OFF + plain.length - ENC_START);
  img.set(plain.slice(0, KEY_OFF)); img.set(plain.slice(ENC_START), KEY_OFF);
  return img;
}
const eq = (a, o, t) => t.every((x, i) => a[o + i] === x);
function contains(h, n) {
  outer: for (let i = 0; i + n.length <= h.length; i++) { for (let j = 0; j < n.length; j++) if (h[i + j] !== n[j]) continue outer; return true; }
  return false;
}
export function checkImage(img, limit) {
  if (img.length < MODEL_OFF_BOOT + 12) return [`image is only ${img.length} bytes`];
  const errs = [], sp = u32(img, 0), reset = u32(img, 4);
  if (((sp & 0x2ffe0000) >>> 0) !== 0x20000000) errs.push(`initial SP 0x${sp.toString(16)} fails the bootloader's check`);
  if (!(reset & 1) || !(APP_BASE <= (reset & ~1) >>> 0 && ((reset & ~1) >>> 0) < APP_BASE + img.length)) errs.push(`reset vector 0x${reset.toString(16)} is not inside the image`);
  if (!eq(img, MODEL_OFF, MODEL_TAG)) errs.push("no RT-950 model tag at 0x3E0");
  if (!eq(img, MODEL_OFF_BOOT, MODEL_TAG)) errs.push("no RT-950 model tag at 0x7E0 (the radio would show \"Firmware Error!\")");
  if (img.length > limit) errs.push(`image is ${img.length} bytes; over ${limit}`);
  if (contains(img, FERRITE_MARK) && img.length > FERRITE_MAX) errs.push(`Ferrite image is ${(img.length / 1024).toFixed(1)} KB; the limit is 948 KB`);
  return errs;
}

// ---- tools/ffw.py: the update file's checks (format 1) ----

const SECTOR = 0x1000;
const FORBIDDEN = [["calibration", [0x00f000, 0x010000]], ["the update area", [0x300000, 0x400000]],
  ["the layout header", [0x000000, 0x001000]], ["the migration mark", [0x00e000, 0x00f000]],
  ["the bootloader's fonts", [0x0e0000, 0x15d000]]];
const AIRLINES = [0x0c0000, 0x0c8000];
const LAYOUTS = { 3: [[0x090000, 0x0a0000], [0x0b0000, 0x0c0000], AIRLINES, [0x210000, 0x240000],
  [0x240000, 0x280000], [0x280000, 0x2c0000]] };
const PART_HEADER = 32, PART_FORMAT = 1;

export function spiTargetProblem(name, addr, size, most, layout) {
  if (!Number.isInteger(addr) || !Number.isInteger(size) || !Number.isInteger(most) || addr < 0 || size <= 0) return `${name}: no valid address and size`;
  if (size > most) return `${name}: ${size} bytes, more than its ${most}`;
  const end = addr + Math.max(size, most);
  for (const [what, [a, b]] of FORBIDDEN) if (addr < b && end > a) return `${name}: aimed at ${what}: refused whatever the manifest says`;
  if (addr % SECTOR) return `${name}: 0x${addr.toString(16)} is not on a 4 KB sector`;
  if (!(layout in LAYOUTS)) return `${name}: layout ${layout}, which this page doesn't know`;
  for (const [a, b] of LAYOUTS[layout]) if (a <= addr && end <= b) return null;
  return `${name}: outside the layout ${layout} regions parts may use`;
}

function partHeader(b) {
  if (b.length < PART_HEADER) return null;
  let build = "";
  for (let i = 8; i < 24 && b[i]; i++) build += String.fromCharCode(b[i]);
  return { magic: td.decode(b.slice(0, 4)), format: u16(b, 4), build, len: u32(b, 24) };
}
function airlineRows(b) {
  if (b.length < 16 || td.decode(b.slice(0, 4)) !== "FAIR" || u16(b, 4) !== 1) return null;
  const n = u16(b, 6);
  return n && b.length === 16 + 29 * n && crc32(b.slice(16)) === u32(b, 8) ? n : null;
}

// The .ffw checked whole: {manifest, signed, build, version, kind, layout, btf, img, parts: [{name, addr, data}]}.
export async function checkFfw(buf) {
  const entries = await unzip(buf);
  if (!entries.length || entries[0].name !== "manifest.json" || entries[0].method !== 0) {
    throw new Refused(["not a .ffw file: its first entry must be manifest.json, stored"]);
  }
  const byName = new Map(entries.map((e) => [e.name, e.data]));
  let m;
  try { m = JSON.parse(td.decode(entries[0].data)); } catch { throw new Refused(["manifest.json isn't JSON"]); }
  if (m.format === "ferrite-update-2") {
    throw new Refused(["this is a combined Ferrite release (format 2): install it with Ferrite Console. This page "
      + "installs SpaceOdyssey950 builds (format 1, made by tools/mkbtf.sh tx)."]);
  }
  if (m.format !== "ferrite-update-1") throw new Refused([`format ${JSON.stringify(m.format)}: not a Ferrite update file`]);
  const problems = [];
  if (m.model !== "RT-950") problems.push(`for model ${JSON.stringify(m.model)}, not the RT-950 Pro`);
  const files = m.files || [];
  if (!files.some((f) => f.file === "firmware.btf" && f.target === "mcu")) problems.push("no firmware.btf in the manifest");
  const listed = new Set(["manifest.json", "manifest.minisig"]);
  const layout = m.layout ?? 3;
  const parts = [];
  let btf = null;
  for (const f of files) {
    const name = f.file || "?";
    listed.add(name);
    const b = byName.get(name);
    if (!b) { problems.push(`${name}: in the manifest, not in the file`); continue; }
    if (b.length !== f.size || (await sha256(b)) !== f.sha256) { problems.push(`${name}: its size or SHA-256 doesn't match the manifest: a changed or damaged file`); continue; }
    if (f.target === "mcu") {
      if (name !== "firmware.btf" || b.length > (f.max || 0) || b.length > BTF_MAX) problems.push(`${name}: not an MCU image this bootloader takes`);
      else btf = b;
    } else if (f.target === "spi") {
      const why = spiTargetProblem(name, f.addr, b.length, f.max || 0, layout);
      if (why) { problems.push(why); continue; }
      if (AIRLINES[0] <= f.addr && f.addr < AIRLINES[1]) {
        if (airlineRows(b) === null) problems.push(`${name}: not an airline table`);
      } else {
        const h = partHeader(b);
        if (!h || h.format !== PART_FORMAT || h.build !== m.build || h.len + PART_HEADER !== b.length) problems.push(`${name}: its header doesn't name this build (${m.build})`);
      }
      parts.push({ name: name.replace(/^spi\//, ""), addr: f.addr, data: b });
    } else problems.push(`${name}: unknown target ${JSON.stringify(f.target)}`);
  }
  const extra = [...byName.keys()].filter((k) => !listed.has(k));
  if (extra.length) problems.push(`files the manifest doesn't list: ${extra.join(", ")}`);
  let img = null;
  if (btf) {
    img = btfUnpack(btf);
    problems.push(...checkImage(img, BOOT_MAX));
    if (!contains(img, FERRITE_MARK)) problems.push("firmware.btf is not a Ferrite image");
    if (!m.build || !contains(img, new TextEncoder().encode(m.build))) problems.push(`the image doesn't carry build ${m.build}`);
  }
  if (problems.length) throw new Refused(problems);
  return { manifest: m, signed: byName.has("manifest.minisig"), build: m.build, version: m.version, kind: m.kind,
    layout, btf, img, parts };
}

// ---- the stock bootloader (tools/flash.py) ----

const CMD = { HELLO: 0x0a, MODEL: 0x02, COUNT: 0x04, DATA: 0x03, END: 0x45, PROBE: 0x42 };
const ACK = 0x06;
const RESULTS = { 0x06: "ok", 0xe1: "bad frame or length", 0xe2: "block out of order or too far", 0xe3: "flash write failed",
  0xe5: "command not valid now", 0xe6: "model tag rejected" };

function crcX(data) { // CRC-16/XMODEM
  let c = 0;
  for (const x of data) { c ^= x << 8; for (let k = 0; k < 8; k++) c = c & 0x8000 ? ((c << 1) ^ 0x1021) & 0xffff : (c << 1) & 0xffff; }
  return c;
}
export function bootFrame(cmd, seq = 0, data = new Uint8Array(0)) {
  const body = new Uint8Array(5 + data.length);
  body[0] = cmd; body[1] = seq >> 8; body[2] = seq & 0xff; body[3] = data.length >> 8; body[4] = data.length & 0xff;
  body.set(data, 5);
  const c = crcX(body), out = new Uint8Array(body.length + 4);
  out[0] = 0xaa; out.set(body, 1); out[out.length - 3] = c >> 8; out[out.length - 2] = c & 0xff; out[out.length - 1] = 0x55;
  return out;
}

// Ferrite's link REBOOT (LINK-24): 0x00, COBS(0x21, seq 1, CRC-16/CCITT-FALSE little-endian), 0x00.
function ferriteReboot() {
  const body = [0x21, 1];
  let c = 0xffff;
  for (const x of body) { c ^= x << 8; for (let k = 0; k < 8; k++) c = (c & 0x8000 ? (c << 1) ^ 0x1021 : c << 1) & 0xffff; }
  const raw = [...body, c & 0xff, c >> 8], out = [0];
  let blk = [];
  for (const x of raw) { if (x === 0) { out.push(blk.length + 1, ...blk); blk = []; } else blk.push(x); }
  out.push(blk.length + 1, ...blk, 0);
  return Uint8Array.from(out);
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

class Replies {
  constructor(port) { this.port = port; this.buf = new Uint8Array(0); }
  clear() { this.buf = new Uint8Array(0); }
  // The next valid 9-byte reply as [cmd, result], or null.
  async next(ms) {
    const end = Date.now() + ms;
    for (;;) {
      while (this.buf.length >= 9) {
        const i = this.buf.indexOf(0xaa);
        if (i < 0) { this.buf = new Uint8Array(0); break; }
        this.buf = this.buf.slice(i);
        if (this.buf.length < 9) break;
        const f = this.buf.slice(0, 9);
        if (f[8] === 0x55 && crcX(f.slice(1, 6)) === ((f[6] << 8) | f[7])) { this.buf = this.buf.slice(9); return [f[1], f[3]]; }
        this.buf = this.buf.slice(1);
      }
      const left = end - Date.now();
      if (left <= 0) return null;
      const got = await this.port.read(Math.min(left, 20));
      if (got.length) { const n = new Uint8Array(this.buf.length + got.length); n.set(this.buf); n.set(got, this.buf.length); this.buf = n; }
    }
  }
}

async function enterBootloader(port, wait, say) {
  const r = new Replies(port), probe = bootFrame(CMD.PROBE);
  await port.write(ferriteReboot()); // Ferrite saves, goes quiet, restarts
  const t0 = Date.now();
  say("Restarting the radio into its bootloader… (if nothing happens in 10 seconds, turn the radio off and on)");
  while (Date.now() - t0 < wait * 1000) {
    await port.write(probe);
    const a = await r.next(50); // the reply comes ~14 ms after the probe; the boot window still sees 3-4 probes
    if (a && a[0] === CMD.PROBE) { await sleep(100); while ((await port.read(20)).length) { /* drain */ } return true; }
  }
  return false;
}

async function command(port, cmd, seq, data, timeout = 2000, tries = 3) {
  const r = new Replies(port);
  for (let t = 0; t < tries; t++) {
    while ((await port.read(5)).length) { /* drain, as reset_input_buffer */ }
    r.clear();
    await port.write(bootFrame(cmd, seq, data));
    const a = await r.next(timeout);
    if (!a || a[1] === 0xe1) continue; // lost or garbled: the same frame again
    return a[1];
  }
  return null;
}

// The MCU image into the radio through its bootloader. progress(done, total).
export async function flashMcu(port, btf, say, progress) {
  if (!(await enterBootloader(port, 30, say))) throw new Error("no answer from the bootloader: turn the radio off, then on, and try again");
  say("The bootloader answered.");
  const blocks = [];
  for (let i = 0; i < btf.length; i += 1024) { const b = new Uint8Array(1024); b.set(btf.slice(i, i + 1024)); blocks.push(b); } // 00 pad, as Radtel
  const cnt = Math.max(blocks.length - 1, 1);
  for (const [cmd, data] of [[CMD.HELLO, new Uint8Array(0)], [CMD.MODEL, btf.slice(MODEL_OFF, MODEL_OFF + 32)],
    [CMD.COUNT, Uint8Array.of(cnt >> 8, cnt & 0xff)]]) {
    const r = await command(port, cmd, 0, data);
    if (r !== ACK) throw new Error(`the bootloader said ${r === null ? "nothing" : RESULTS[r] ?? r} to command 0x${cmd.toString(16)}`);
  }
  for (let seq = 0; seq < blocks.length; seq++) {
    const r = await command(port, CMD.DATA, seq, blocks[seq], 3000);
    if (r !== ACK) throw new Error(`block ${seq}: ${r === null ? "no reply" : RESULTS[r] ?? r}. The radio stays in its bootloader: run Install again`);
    progress(seq + 1, blocks.length);
  }
  const r = await command(port, CMD.END, 0, new Uint8Array(0));
  say(r === ACK ? "Firmware written: the radio restarts." : "Firmware written (no reply to the last step): check the radio.");
}

// ---- the SPI parts over the link (ffw.write_parts) ----

const DATA_READ = 0x61, DATA_WRITE = 0x62, OK = 0, BUSY = 7, LAYOUT_MOVING = 255;
const le = (n, bytes) => { const b = new Uint8Array(bytes); for (let i = 0; i < bytes; i++) b[i] = (n / 2 ** (8 * i)) & 0xff; return b; };
const cat = (...a) => { const o = new Uint8Array(a.reduce((n, x) => n + x.length, 0)); let p = 0; for (const x of a) { o.set(x, p); p += x.length; } return o; };

// The layouts from HELLO: [the one the firmware stores, the one the chip's data is in].
export function helloLayouts(h) {
  if (h.length < 4) return [0, 0];
  const t = h.slice(4 + h[3]);
  return t.length >= 4 ? [t[2], t[3]] : [0, 0];
}

export async function writeParts(link, hello, parts, layout, say, progress) {
  for (const p of parts) {
    const why = spiTargetProblem(p.name, p.addr, p.data.length, p.data.length, layout);
    if (why) throw new Refused([why]);
  }
  const [here, found] = helloLayouts(hello);
  if (here !== layout || found !== layout) {
    throw new Refused([`the radio's firmware stores layout ${here} and its data is in layout ${found}${found === LAYOUT_MOVING ? " (half moved)" : ""}: `
      + "finish this update with Ferrite Console, which moves the data"]);
  }
  const go = async (ty, payload) => {
    const end = Date.now() + 15000;
    for (;;) {
      const a = await link.ask(ty, payload);
      if (a.status === OK) return a.rest;
      if (a.status !== BUSY || Date.now() > end) throw new Refused([`the radio answered ${a.status} to 0x${ty.toString(16)}: nothing more written; run Install again`]);
      await sleep(20);
    }
  };
  const total = parts.reduce((n, p) => n + p.data.length, 0);
  let done = 0;
  for (let k = 0; k < parts.length; k++) {
    const { name, addr, data } = parts[k];
    await link.ask(DATA_WRITE, Uint8Array.of(3, k + 1, parts.length)); // "Part 2 of 4" on the radio
    for (let sec = addr; sec < addr + data.length; sec += SECTOR) await go(DATA_WRITE, cat(Uint8Array.of(0), le(sec, 4)));
    for (let off = 0; off < data.length; off += 64) {
      const chunk = data.slice(off, off + 64);
      if (!chunk.every((x) => x === 0xff)) await go(DATA_WRITE, cat(Uint8Array.of(1), le(addr + off, 4), chunk));
      done += chunk.length;
      progress(done, total);
    }
    const got = u32(await go(DATA_READ, cat(Uint8Array.of(1), le(addr, 4), le(data.length, 4))), 0);
    if (got !== crc32(data)) throw new Refused([`${name}: read back with CRC ${got.toString(16)}, written ${crc32(data).toString(16)}`]);
    say(`${name}: ${data.length} bytes at 0x${addr.toString(16).padStart(6, "0")}, read back`);
  }
  await go(DATA_WRITE, cat(Uint8Array.of(2), le(layout, 2)));
  say("Stamped: the radio restarts with its new parts.");
}

// Ferrite answering on the same cable again, within `seconds`: a started Link.
export async function waitForFerrite(port, seconds, say) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const link = new Link(port);
    try { await link.start("SpaceOdyssey950 installer"); return link; } catch (e) {
      if (Date.now() > end) throw new Error(`Ferrite didn't answer on the cable (${e.message}). Once it runs, use "Write the parts again".`);
      say("Waiting for the radio to start…");
      await sleep(2000);
    }
  }
}

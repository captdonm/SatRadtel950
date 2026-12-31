// W8CPT-SpaceOdyssey950 (R15): the radio's received SSTV pictures (ferrite_core::sstv), read over the cable or
// Bluetooth: five slots of 41 sectors from 0x15D000, each a 64-byte header in its first sector, then 320 x 256
// RGB565 rows (little-endian). `read(addr, n)` is recordings.js's linkReader.

export const BASE = 0x15d000, SLOT_LEN = 41 * 4096, SLOTS = 5, PIXELS = 4096, WIDTH = 320, LINES = 256, ROW = WIDTH * 2;
export const KIND_RX = 1;
const MODES = { 8: "Robot 36", 44: "Martin M1", 60: "Scottie S1", 99: "PD90", 95: "PD120" };

export const slotAddr = (s) => BASE + s * SLOT_LEN;
export const modeName = (vis) => MODES[vis] ?? `VIS ${vis}`;

/// A slot's header as ferrite_core::sstv::Header::decode reads it (received pictures only), or null.
export function decodeHeader(b) {
  if (b[0] !== 0x53 || b[1] !== 0x53 || b[2] !== 0x54 || b[3] !== 0x56 || b[4] !== 1 || b[5] !== KIND_RX) return null;
  const u16 = (i) => b[i] | (b[i + 1] << 8);
  const u32 = (i) => (b[i] | (b[i + 1] << 8) | (b[i + 2] << 16) | (b[i + 3] << 24)) >>> 0;
  const lines = u16(10) === 0xffff ? null : Math.min(u16(10), LINES);
  return { vis: b[6], complete: (b[7] & 1) === 0, lines, utc: u32(12), freq: u32(16), seq: u32(36) };
}

/// The received pictures, newest first: [{slot, vis, mode, complete, lines, utc, freq, seq}].
export async function list(read) {
  const out = [];
  for (let s = 0; s < SLOTS; s++) {
    const h = decodeHeader(await read(slotAddr(s), 64));
    if (h && h.lines) out.push({ slot: s, mode: modeName(h.vis), ...h });
  }
  return out.sort((a, b) => b.seq - a.seq);
}

/// A picture's pixels as RGBA (WIDTH x p.lines), its rows read in turn.
export async function pixels(read, p, progress = () => {}) {
  const n = p.lines;
  const rgba = new Uint8ClampedArray(WIDTH * n * 4);
  const rowsAt = 8; // rows a request batch (5 KB)
  for (let y = 0; y < n; y += rowsAt) {
    const k = Math.min(rowsAt, n - y);
    const b = await read(slotAddr(p.slot) + PIXELS + y * ROW, k * ROW);
    for (let i = 0; i < k * WIDTH; i++) {
      const c = b[2 * i] | (b[2 * i + 1] << 8);
      const r = (c >> 11) & 31, g = (c >> 5) & 63, bl = c & 31;
      const o = (y * WIDTH + i) * 4;
      rgba[o] = (r << 3) | (r >> 2);
      rgba[o + 1] = (g << 2) | (g >> 4);
      rgba[o + 2] = (bl << 3) | (bl >> 2);
      rgba[o + 3] = 255;
    }
    progress(y + k, n);
  }
  return rgba;
}

/// "SSTV_Robot36_20261230-1942Z.png" (the time it came, UTC), or the slot's number with no clock.
export function fileName(p) {
  const m = p.mode.replace(/\s+/g, "");
  if (!p.utc || p.utc === 0xffffffff) return `SSTV_${m}_slot${p.slot + 1}.png`;
  const d = new Date(p.utc * 1000), z = (x) => String(x).padStart(2, "0");
  return `SSTV_${m}_${d.getUTCFullYear()}${z(d.getUTCMonth() + 1)}${z(d.getUTCDate())}-${z(d.getUTCHours())}${z(d.getUTCMinutes())}Z.png`;
}

// R18: "Clean up" for saving and viewing. The original stays on the radio and can still be saved as it came.
export const CLEAN_WIDTH = 302; // the decoder leaves a colored strip in the last columns

const med9 = (v) => { v.sort((a, b) => a - b); return v[4]; };
function median3(src, w, h) {
  const out = new Float32Array(w * h), v = new Array(9);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    let k = 0;
    for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) {
      const yy = Math.min(h - 1, Math.max(0, y + dy)), xx = Math.min(w - 1, Math.max(0, x + dx));
      v[k++] = src[yy * w + xx];
    }
    out[y * w + x] = med9(v);
  }
  return out;
}
function blur(src, w, h, taps) { // separable, edges repeated
  const r = (taps.length - 1) / 2, sum = taps.reduce((a, b) => a + b, 0);
  const tmp = new Float32Array(w * h), out = new Float32Array(w * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    let s = 0; for (let i = -r; i <= r; i++) s += taps[i + r] * src[y * w + Math.min(w - 1, Math.max(0, x + i))];
    tmp[y * w + x] = s / sum;
  }
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    let s = 0; for (let i = -r; i <= r; i++) s += taps[i + r] * tmp[Math.min(h - 1, Math.max(0, y + i)) * w + x];
    out[y * w + x] = s / sum;
  }
  return out;
}

/// The picture with the right-edge strip trimmed, torn lines patched, stray dots removed, color noise smoothed
/// and a light sharpen. RGBA in (WIDTH x h), RGBA out (CLEAN_WIDTH x h).
export function clean(rgba, h) {
  const w = CLEAN_WIDTH, n = w * h;
  const ch = [0, 1, 2].map((c) => { const a = new Float32Array(n); for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) a[y * w + x] = rgba[(y * WIDTH + x) * 4 + c]; return a; });
  // torn lines: a row far from both neighbors while they agree with each other
  for (let y = 1; y < h - 1; y++) {
    let dc = 0, dn = 0;
    for (let c = 0; c < 3; c++) for (let x = 0; x < w; x++) {
      const u = ch[c][(y - 1) * w + x], d = ch[c][(y + 1) * w + x];
      dc += Math.abs(ch[c][y * w + x] - (u + d) / 2); dn += Math.abs(u - d);
    }
    dc /= 3 * w; dn /= 3 * w;
    if (dc > 18 && dc > 3 * dn + 4) for (let c = 0; c < 3; c++) for (let x = 0; x < w; x++) ch[c][y * w + x] = (ch[c][(y - 1) * w + x] + ch[c][(y + 1) * w + x]) / 2;
  }
  // stray dots
  const md = ch.map((a) => median3(a, w, h));
  for (let i = 0; i < n; i++) {
    if (Math.max(Math.abs(ch[0][i] - md[0][i]), Math.abs(ch[1][i] - md[1][i]), Math.abs(ch[2][i] - md[2][i])) > 40) for (let c = 0; c < 3; c++) ch[c][i] = md[c][i];
  }
  const Y = new Float32Array(n), cb = new Float32Array(n), cr = new Float32Array(n);
  for (let i = 0; i < n; i++) { Y[i] = 0.299 * ch[0][i] + 0.587 * ch[1][i] + 0.114 * ch[2][i]; cb[i] = ch[2][i] - Y[i]; cr[i] = ch[0][i] - Y[i]; }
  const cbS = blur(median3(cb, w, h), w, h, [1, 1, 1]), crS = blur(median3(cr, w, h), w, h, [1, 1, 1]);
  const yM = median3(Y, w, h);
  for (let i = 0; i < n; i++) Y[i] = 0.5 * Y[i] + 0.5 * yM[i];
  const yB = blur(Y, w, h, [1, 4, 6, 4, 1]);
  const out = new Uint8ClampedArray(n * 4);
  for (let i = 0; i < n; i++) {
    const L = Y[i] + 0.6 * (Y[i] - yB[i]), R = L + crS[i], B = L + cbS[i], G = (L - 0.299 * R - 0.114 * B) / 0.587;
    out[4 * i] = R; out[4 * i + 1] = G; out[4 * i + 2] = B; out[4 * i + 3] = 255;
  }
  return out;
}

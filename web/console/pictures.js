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

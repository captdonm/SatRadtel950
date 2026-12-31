// SpaceOdyssey950 Console: the Ferrite link (as tools/ferrite_link.py speaks it) over Web Serial or any byte port.
// Frames: [type, seq, payload, crc16] COBS-coded, each ended by 0x00. No compression, one request at a time.

export const HELLO = 0x01, READ = 0x10, READ_MANY = 0x17, WRITE_MANY = 0x18;
const PROTOCOL = 1;
const STATUS = ["ok", "bad frame", "unknown type", "bad argument", "refused", "the radio's PIN lock is on",
  "waiting for OK on the radio", "busy", "not found", "invalid", "cancelled"];

export function crc16(data) {
  let crc = 0xffff;
  for (const b of data) {
    crc ^= b << 8;
    for (let i = 0; i < 8; i++) crc = crc & 0x8000 ? ((crc << 1) ^ 0x1021) & 0xffff : (crc << 1) & 0xffff;
  }
  return crc;
}

export function cobsEncode(src) {
  const out = [0];
  let codeAt = 0, code = 1;
  for (const b of src) {
    if (b === 0) { out[codeAt] = code; codeAt = out.length; code = 1; out.push(0); }
    else {
      out.push(b); code++;
      if (code === 0xff) { out[codeAt] = code; codeAt = out.length; code = 1; out.push(0); }
    }
  }
  out[codeAt] = code;
  return Uint8Array.from(out);
}

export function cobsDecode(src) {
  const out = [];
  let i = 0;
  while (i < src.length) {
    const code = src[i];
    if (code === 0 || i + code > src.length) throw new Error("bad COBS");
    for (let k = i + 1; k < i + code; k++) out.push(src[k]);
    i += code;
    if (code < 0xff && i < src.length) out.push(0);
  }
  return Uint8Array.from(out);
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const cat = (...a) => { const o = new Uint8Array(a.reduce((n, x) => n + x.length, 0)); let p = 0; for (const x of a) { o.set(x, p); p += x.length; } return o; };
const u16 = (n) => Uint8Array.of(n & 0xff, (n >> 8) & 0xff);

export class RadioError extends Error {
  constructor(status, rest) {
    const why = status === 9 && rest ? `: ${new TextDecoder().decode(rest)}` : "";
    super(`the radio said ${STATUS[status] ?? status}${why}`);
    this.status = status;
  }
}

// port: {write(Uint8Array): Promise, read(ms): Promise<Uint8Array> (empty if nothing came), close()}
export class Link {
  constructor(port) {
    this.port = port;
    this.seq = 0;
    this.buf = new Uint8Array(0);
    this.sentAt = 0;
  }

  async start(name = "SpaceOdyssey950 Console") {
    await this.port.write(Uint8Array.of(0x03)); // closes the radio's terminal if it has the cable (TERM-2)
    await sleep(300);
    await this.port.read(50);
    this.buf = new Uint8Array(0);
    await this.port.write(Uint8Array.of(0x00)); // gives the cable to the link
    this.sentAt = Date.now();
    const h = await this.ok(HELLO, cat(Uint8Array.of(PROTOCOL, 0), new Uint8Array(7), new TextEncoder().encode(name)));
    if (h[0] !== PROTOCOL) throw new Error(`the radio speaks link protocol ${h[0]}, this page ${PROTOCOL}`);
    if (!h[2]) throw new RadioError(5);
    this.hello = h;
    const n = h[3];
    this.version = new TextDecoder().decode(h.slice(4, 4 + n));
    const b = h[4 + n];
    this.build = { 0: "receive", 1: "tx", 2: "tx-dry", 3: "tx+dry" }[b & 0x3f] ?? "unknown";
    // W8CPT-SpaceOdyssey950 (R10): the radio has no clock battery, so it forgets the time when it is off and passes
    // wait for GPS. Every page that connects sets it from this computer's clock (LINK-65, as 0 6 6 by hand; the
    // next GPS fix takes over). A radio that refuses is left as it is.
    await this.setClock().catch(() => {});
    return this.version;
  }

  // R10: the radio's clock set to this computer's (UTC seconds); the radio's answer, {utc, source}, or null.
  async setClock(utc = Math.floor(Date.now() / 1000)) {
    const a = await this.ask(0x63, Uint8Array.of(utc & 0xff, (utc >> 8) & 0xff, (utc >> 16) & 0xff, (utc >>> 24) & 0xff), this.port.slow ? 6000 : 1500);
    if (a.status !== 0 || a.rest.length < 5) return null;
    const r = a.rest;
    return { utc: (r[0] | (r[1] << 8) | (r[2] << 16) | (r[3] << 24)) >>> 0, source: r[4] };
  }

  // W8CPT-SpaceOdyssey950 (R16): a delete on the radio (SPACE_DELETE 0x7D): kind 0 a recording (at: its area offset),
  // 1 every recording, 2 a picture (at: its slot), 3 every picture. Throws with the reason when the radio says no.
  async spaceDelete(kind, at = 0) {
    const p = kind === 0 ? Uint8Array.of(0, at & 255, (at >> 8) & 255, (at >> 16) & 255, (at >>> 24) & 255) : kind === 2 ? Uint8Array.of(2, at) : Uint8Array.of(kind);
    const a = await this.ask(0x7d, p);
    if (a.status === 0) return;
    throw new Error(a.status === 7 ? "the radio is busy (recording, receiving a picture, or still deleting): try again in a moment"
      : a.status === 3 ? "not there any more (read the list again)" : a.status === 2 ? "this radio's firmware has no delete (R16 or newer needed)" : `the radio answered ${a.status}`);
  }

  // W8CPT-SpaceOdyssey950 (R9): the edition and release ({edition, release}), or null on a radio without them
  // (official Ferrite, or our R8 and before).
  async edition() {
    try {
      const a = await this.ask(0x7e, new Uint8Array(0), this.port.slow ? 6000 : 1500);
      if (a.status !== 0) return null;
      const r = a.rest, n = r[0], m = r[1 + n];
      const td = new TextDecoder();
      return { edition: td.decode(r.slice(1, 1 + n)), release: td.decode(r.slice(2 + n, 2 + n + m)) };
    } catch { return null; }
  }

  // R11c: several requests of one type in flight at once (up to `depth`), their answers matched by seq and returned in
  // order: over Bluetooth each answer's round trip is most of the time, so a window keeps the link busy. A request with
  // no answer in time is asked again alone; BUSY is waited out. `progress(done, total)` as answers arrive.
  async pipeline(ty, payloads, depth = 4, progress = () => {}) {
    const out = new Array(payloads.length);
    const wait = this.port.slow ? 6000 : 2500;
    let next = 0, done = 0;
    const flying = new Map(); // seq -> [index, sent at]
    while (done < payloads.length) {
      while (flying.size < depth && next < payloads.length) {
        const seq = await this.send(ty, payloads[next]);
        flying.set(seq, [next++, Date.now()]);
      }
      for (const a of await this.answers(50)) {
        const f = a.type === (ty | 0x80) && flying.get(a.seq);
        if (!f) continue;
        flying.delete(a.seq);
        if (a.status === 0) { out[f[0]] = a; done++; progress(done, payloads.length); continue; }
        // busy or pending: asked again alone, waited out as ask() does
        const b = await this.ask(ty, payloads[f[0]]);
        if (b.status !== 0) throw new RadioError(b.status, b.rest);
        out[f[0]] = b; done++; progress(done, payloads.length);
      }
      for (const [seq, [i, at]] of [...flying]) {
        if (Date.now() - at < wait) continue;
        flying.delete(seq);
        const b = await this.ask(ty, payloads[i]);
        if (b.status !== 0) throw new RadioError(b.status, b.rest);
        out[i] = b; done++; progress(done, payloads.length);
      }
    }
    return out;
  }

  async send(ty, payload) {
    this.seq = (this.seq + 1) & 0xff;
    const body = cat(Uint8Array.of(ty, this.seq), payload);
    const frame = cat(cobsEncode(cat(body, u16(crc16(body)))), Uint8Array.of(0));
    const sync = Date.now() - this.sentAt >= 5000 ? Uint8Array.of(0) : new Uint8Array(0);
    await this.port.write(cat(sync, frame));
    this.sentAt = Date.now();
    return this.seq;
  }

  async answers(ms) {
    const got = await this.port.read(ms);
    if (got.length) this.buf = cat(this.buf, got);
    const out = [];
    let z;
    while ((z = this.buf.indexOf(0)) >= 0) {
      const raw = this.buf.slice(0, z);
      this.buf = this.buf.slice(z + 1);
      if (!raw.length) continue;
      let f;
      try { f = cobsDecode(raw); } catch { continue; }
      if (f.length < 5) continue;
      const crc = f[f.length - 2] | (f[f.length - 1] << 8);
      if (crc16(f.slice(0, -2)) !== crc) continue;
      out.push({ type: f[0], seq: f[1], status: f[2], rest: f.slice(3, -2) });
    }
    return out;
  }

  async ask(ty, payload = new Uint8Array(0), timeoutMs = this.port.slow ? 6000 : 2500) {
    for (let tries = 0; tries < 40; tries++) {
      const seq = await this.send(ty, payload);
      const end = Date.now() + timeoutMs;
      let pending = false;
      while (Date.now() < end && !pending) {
        for (const a of await this.answers(50)) {
          if (a.type === (ty | 0x80) && a.seq === seq) {
            if (a.status === 6) { pending = true; await sleep(1000); break; } // the radio asks its owner
            return a;
          }
        }
      }
      if (!pending) {
        if (tries === 0 && ty === HELLO) { await this.port.write(Uint8Array.of(0)); this.sentAt = Date.now(); continue; }
        throw new Error(`no answer from the radio (request 0x${ty.toString(16)})`);
      }
    }
    throw new Error("the radio is still waiting for OK");
  }

  async ok(ty, payload) {
    const a = await this.ask(ty, payload);
    if (a.status !== 0) throw new RadioError(a.status, a.rest);
    return a.rest;
  }

  // Every record of `what` held from `first`, `count` indexes on: [[index, Uint8Array]].
  async readMany(what, first, count) {
    const out = [], end = first + count;
    while (first < end) {
      const a = await this.ok(READ_MANY, cat(Uint8Array.of(what), u16(first), u16(Math.min(end - first, 0xffff))));
      const nxt = a[0] | (a[1] << 8);
      let r = a.slice(2);
      while (r.length) {
        const i = r[0] | (r[1] << 8), n = r[2];
        out.push([i, r.slice(3, 3 + n)]);
        r = r.slice(3 + n);
      }
      if (nxt <= first) break;
      first = nxt;
    }
    return out;
  }

  // One record by READ, in parts (the settings, the radio's own state).
  async read(what, idx) {
    let rec = new Uint8Array(0);
    for (;;) {
      const a = await this.ok(READ, cat(Uint8Array.of(what), u16(idx), u16(rec.length), Uint8Array.of(200)));
      const total = a[0] | (a[1] << 8);
      rec = cat(rec, a.slice(2));
      if (rec.length >= total || a.length <= 2) return rec;
    }
  }

  // (index, record) pairs, as many as fit in each frame.
  async writeMany(what, recs) {
    const frames = [];
    let frame = [Uint8Array.of(what)], len = 1;
    for (const [i, rec] of recs) {
      const item = cat(u16(i), Uint8Array.of(rec.length), rec);
      if (len + item.length > 240) { frames.push(cat(...frame)); frame = [Uint8Array.of(what)]; len = 1; }
      frame.push(item); len += item.length;
    }
    if (len > 1) frames.push(cat(...frame));
    for (const f of frames) await this.ok(WRITE_MANY, f);
  }

  async close() { await this.port.close(); }
}

// The programming cable through Chrome's or Edge's Web Serial.
export async function serialPort() {
  if (!("serial" in navigator)) throw new Error("this browser can't reach a USB cable: use Chrome or Edge on a computer");
  const sp = await navigator.serial.requestPort();
  await sp.open({ baudRate: 115200 });
  const reader = sp.readable.getReader(), writer = sp.writable.getWriter();
  let pendingRead = null;
  return {
    name: "cable",
    async write(b) { await writer.write(b); },
    async read(ms) {
      pendingRead ??= reader.read();
      const t = new Promise((r) => setTimeout(() => r(null), ms));
      const got = await Promise.race([pendingRead, t]);
      if (got === null) return new Uint8Array(0);
      pendingRead = null;
      if (got.done) throw new Error("the cable was unplugged");
      return got.value;
    },
    async close() {
      try { await reader.cancel(); } catch { /* already closed */ }
      reader.releaseLock(); writer.releaseLock();
      await sp.close();
    },
  };
}

// W8CPT-SpaceOdyssey950 (R11): the radio's Bluetooth as a port, for a phone (Chrome on Android) or a computer. The
// BT513 module: service FFE0, characteristic FFE1 (write without response, notify), 20-byte writes 25 ms apart, as
// Ferrite Console does it (LINK-25); FF31's one write unlocks 115200 for this connection (LINK-15.1).
export async function bluetoothPort() {
  if (!navigator.bluetooth) throw new Error("this browser has no Bluetooth: use Chrome on Android, or Chrome or Edge on a computer");
  const dev = await navigator.bluetooth.requestDevice({ filters: [{ services: [0xffe0] }] });
  const server = await Promise.race([dev.gatt.connect(), sleep(15000).then(() => { throw new Error("the radio didn't answer the Bluetooth connection"); })]);
  const svc = await server.getPrimaryService(0xffe0);
  const ch = await svc.getCharacteristic(0xffe1);
  let got = [], wake = null, gone = false;
  ch.addEventListener("characteristicvaluechanged", (e) => {
    const v = e.target.value;
    got.push(new Uint8Array(v.buffer, v.byteOffset, v.byteLength).slice());
    wake?.();
  });
  dev.addEventListener("gattserverdisconnected", () => { gone = true; wake?.(); });
  await ch.startNotifications();
  // the speed unlock (its "!!!!" answer comes on FFE1; the link skips what isn't a frame)
  try {
    const c = await svc.getCharacteristic(0xff31);
    const token = new Uint8Array(20);
    token.set([0x3f, 0x3f, 0x3f, 0x3f, 0x02]);
    crypto.getRandomValues(token.subarray(5));
    await c.writeValue(token);
  } catch { /* an older module: slower, still works */ }
  let queue = Promise.resolve();
  return {
    name: "bluetooth",
    slow: true,
    write(b) {
      const run = async () => {
        for (let i = 0; i < b.length; i += 20) {
          const part = b.slice(i, i + 20);
          if (ch.writeValueWithoutResponse) await ch.writeValueWithoutResponse(part); else await ch.writeValue(part);
          await sleep(25);
        }
      };
      const r = queue.then(run, run);
      queue = r.catch(() => {});
      return r;
    },
    async read(ms) {
      if (gone) throw new Error("Bluetooth disconnected (out of range, or the radio's Bluetooth went off)");
      if (!got.length) await new Promise((r) => { wake = r; setTimeout(r, ms); });
      wake = null;
      if (!got.length) return new Uint8Array(0);
      const n = got.reduce((k, x) => k + x.length, 0), out = new Uint8Array(n);
      let o = 0;
      for (const x of got) { out.set(x, o); o += x.length; }
      got = [];
      return out;
    },
    async close() {
      try { await ch.stopNotifications(); } catch { /* gone */ }
      if (dev.gatt.connected) dev.gatt.disconnect();
    },
  };
}

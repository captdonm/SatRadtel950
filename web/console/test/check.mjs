// node web/console/test/check.mjs [tcp-port]: sats.js against the Python tool, byte for byte; with a port, the
// whole send through link.js to a ferrite-sim started with --term-headless N --term-tcp PORT.
import { readFileSync } from "node:fs";
import net from "node:net";
import * as S from "../sats.js";
import { Link } from "../link.js";

const here = new URL(".", import.meta.url);
const list = JSON.parse(readFileSync(new URL("../../../tools/sattrakr-satellites.json", here)));
const tles = S.parseTles(readFileSync(new URL("sample.tle", here), "utf8"));
const ref = JSON.parse(readFileSync(new URL("pyref.json", here)));
const hex = (b) => Buffer.from(b).toString("hex");
const { sats, skipped } = S.candidates(list, tles);
for (const mode of ["default", "all"]) {
  const pick = S.defaultPick(sats, mode === "all");
  const names = pick.map((s) => s.name);
  if (JSON.stringify(names) !== JSON.stringify(ref[mode].names)) throw new Error(`${mode} names ${names} != ${ref[mode].names}`);
  pick.forEach((s, i) => { if (hex(S.record(s)) !== ref[mode].recs[i]) throw new Error(`${mode} ${s.name}: record differs`); });
  console.log(`${mode}: ${pick.length} records match the Python tool byte for byte`);
}
const sk = skipped.map((x) => x[0]).sort();
const want = ref.default.skipped.filter((k) => !k.startsWith("__"));
for (const k of want) if (!sk.includes(k) && !sats.some((s) => s.entries.some((e) => e.key === k))) throw new Error(`skipped ${k}?`);
if (S.tones("67.0 Hz (arm timer: 74.4 Hz)").join() !== "670,744") throw new Error("tones");
const b = S.backupFile([[0, S.record(sats[0])]], S.info(null, 1, 2));
const back = S.readBackup(b);
if (hex(back.recs[0][1]) !== hex(S.record(sats[0])) || back.inf.length !== 16) throw new Error("backup round trip");
console.log("backup file round trip ok");

const port = process.argv[2];
if (port) {
  const sock = net.createConnection({ host: "127.0.0.1", port: Number(port) });
  await new Promise((r) => sock.once("connect", r));
  let got = [];
  let wake = null;
  sock.on("data", (d) => { got.push(d); wake?.(); });
  const tcp = {
    write: (b) => new Promise((r) => sock.write(b, r)),
    read: async (ms) => {
      if (!got.length) await new Promise((r) => { wake = r; setTimeout(r, ms); });
      wake = null;
      const out = Buffer.concat(got); got = [];
      return new Uint8Array(out);
    },
    close: async () => sock.end(),
  };
  const link = new Link(tcp);
  console.log("radio:", await link.start(), link.build);
  const before = await link.readMany(S.SAT, 0, S.SATS_MAX);
  const inf = (await link.readMany(S.SAT_INFO, 0, 1))[0]?.[1];
  console.log(`on the radio: ${before.length} satellites (${before.map(([, r]) => S.peek(r).name).join(", ")}), info ${inf && hex(inf)}`);
  const pick = S.defaultPick(sats, true), recs = pick.map(S.record);
  await link.writeMany(S.SAT, [[S.ADD, new Uint8Array(0)]]);
  for (let i = 0; i < recs.length; i++) await link.writeMany(S.SAT, [[i, recs[i]]]);
  await link.writeMany(S.SAT_INFO, [[0, S.info(null, 123, Math.floor(Date.now() / 1000))]]);
  const after = new Map(await link.readMany(S.SAT, 0, S.SATS_MAX));
  const bad = recs.filter((r, i) => hex(after.get(i) ?? []) !== hex(r));
  if (bad.length || after.size !== recs.length) throw new Error(`read back: ${after.size} held, ${bad.length} differ`);
  console.log(`sent and read back ${recs.length} satellites through link.js: all match`);
  await link.writeMany(S.SAT, [[S.ADD, new Uint8Array(0)]]);
  await link.writeMany(S.SAT, before);
  console.log(`restored the ${before.length} it had`);
  await link.close();
}

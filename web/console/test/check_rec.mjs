// node web/console/test/check_rec.mjs DIR: recordings.js against satrec, sample for sample. DIR holds what
//   REC_REF_DIR=DIR cargo test -p satrec --test web_ref
// wrote: a flash image with recordings and satrec's reading of each.
import { readFileSync } from "node:fs";
import * as R from "../recordings.js";
const dir = process.argv[2];
const img = new Uint8Array(readFileSync(`${dir}/rec_image.bin`));
const ref = JSON.parse(readFileSync(`${dir}/rec_ref.json`, "utf8"));
let reads = 0;
const read = async (a, n) => { if (n < 1 || n > 232) throw new Error(`read of ${n}`); reads++; return img.slice(a, a + n); };
// R11c: the pipelined path too (samples() takes read.many when it is there)
const readMany = Object.assign(async (a, n) => read(a, n), { many: async (spans) => Promise.all(spans.map(([a, n]) => img.slice(a, a + n))) });
const got = await R.scan(read);
if (got.length !== ref.length) throw new Error(`${got.length} recordings, satrec ${ref.length}`);
for (let i = 0; i < ref.length; i++) {
  const g = got[i], r = ref[i];
  for (const k of ["at", "sat", "samples", "deleted", "finished", "codec"]) if (g[k] !== r[k]) throw new Error(`#${i} ${k}: ${g[k]} != ${r[k]}`);
  const x = await R.samples(read, g);
  const x2 = await R.samples(readMany, g);
  if (x2.length !== x.length || x2.some((v, j) => v !== x[j])) throw new Error(`#${i}: the pipelined path differs`);
  if (x.length !== r.data.length) throw new Error(`#${i}: ${x.length} samples`);
  for (let j = 0; j < x.length; j++) if (x[j] !== r.data[j]) throw new Error(`#${i} sample ${j}: ${x[j]} != ${r.data[j]}`);
  const p = R.playable(g, x);
  if (p.length !== r.play) throw new Error(`#${i}: playable ${p.length}, satrec ${r.play}`);
  const w = R.wav(p, g.rate);
  if (w.length !== 44 + 2 * p.length) throw new Error("wav length");
  console.log(`${g.sat.padEnd(8)} ${g.kind.padEnd(5)} ${(g.ms / 1000).toFixed(1)} s ${g.deleted ? "deleted " : ""}${g.finished ? "" : "unfinished "}ok -> ${R.fileName(g)}`);
}
console.log(`all ${ref.length} match satrec sample for sample (${reads} reads)`);

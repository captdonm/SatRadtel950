// node web/console/test/check_ffw.mjs DIR: flash.js's checks against tools/ffw.py + btf.py's verdicts (make_ffw.py).
import { readFileSync } from "node:fs";
import { checkFfw, sha256, crc32 } from "../flash.js";
const dir = process.argv[2];
const v = JSON.parse(readFileSync(`${dir}/verdicts.json`));
let bad = 0;
for (const [name, want] of Object.entries(v)) {
  const buf = readFileSync(`${dir}/${name}.ffw`);
  let got;
  try { const r = await checkFfw(buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.length));
    got = { ok: true, image_sha: await sha256(r.img), btf_sha: await sha256(r.btf), parts: r.parts.map((p) => ["spi/" + p.name, p.addr, crc32(p.data)]) };
  } catch (e) { got = { ok: false, why: e.problems ? e.problems[0] : e.message }; }
  let same = got.ok === want.ok;
  if (same && got.ok) same = got.image_sha === want.image_sha && got.btf_sha === want.btf_sha && JSON.stringify(got.parts) === JSON.stringify(want.parts);
  if (!same) bad++;
  console.log(`${same ? "same" : "DIFFERENT"}  ${name.padEnd(24)} ${got.ok ? "OK" : "refused: " + got.why}`);
}
if (bad) { console.log(`${bad} differ`); process.exit(1); }
console.log("all verdicts match tools/ffw.py and tools/btf.py");

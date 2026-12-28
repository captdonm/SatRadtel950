"""Test .ffw files for the installer page (web/console/flash.js), and what tools/ffw.py + tools/btf.py say of each.

    python3 web/console/test/make_ffw.py OUTDIR      # writes OUTDIR/*.ffw and OUTDIR/verdicts.json
"""
import io, json, os, struct, sys, zipfile, zlib
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "..", "..", "tools"))
import btf, ffw  # noqa: E402

BUILD = "abc1234+"


def part(magic, body, build=BUILD):
    return struct.pack("<4sHH16sII", magic, 1, 0, build.encode(), len(body), zlib.crc32(body)) + body


def image(build=BUILD, n=0x6000, mark=True):
    img = bytearray(b"\xa5" * n)
    struct.pack_into("<II", img, 0, 0x20018000, 0x08003000 + 0x401)
    for off in (0x3E0, 0x7E0):
        img[off:off + 12] = b"RT-950      "
    img[0x1000:0x1000 + len(build)] = build.encode()
    if mark:
        img[0x2000:0x2010] = b"Ferrite terminal"
    for i in range(0x3000, n):          # bytes that the BTF key really scrambles
        img[i] = (i * 7 + 3) & 0xFF
    return bytes(img)


def make(edit=None, img=None, parts=None, deflate=True, extra=None, build=BUILD, sig=False):
    b = btf.pack(img if img is not None else image(build), key=bytes(range(1, 17)))
    if parts is None:
        parts = [("text-en.bin", part(b"FTXT", b"\x01\x00\x00\x00hello" * 40, build), 0x090000, 0x10000),
                 ("logo.bin", part(b"FLGO", b"\x00" * 300 + b"\x11" * 300, build), 0x240000, 0x8000)]
    m = ffw.make_manifest(b, parts, "tx", build, "0.9.16")
    if edit:
        edit(m)
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        z.writestr(zipfile.ZipInfo("manifest.json"), json.dumps(m).encode())
        if sig:
            z.writestr("manifest.minisig", b"untrusted comment: x\n")
        ct = zipfile.ZIP_DEFLATED if deflate else zipfile.ZIP_STORED
        z.writestr("firmware.btf", b, compress_type=ct)
        for n, pb, _, _ in parts:
            z.writestr(f"spi/{n}", pb, compress_type=ct)
        for n, xb in (extra or {}).items():
            z.writestr(n, xb)
    return out.getvalue()


def verdict(data):
    probs = []
    try:
        m, entries, _ = ffw.check(data, dev_unsigned=True, pubkey_text="x") if b"manifest.minisig" not in data else (None, None, None)
        if m is None:
            m, entries, _ = ffw.check(data, dev_unsigned=True, pubkey_text=None) if False else (json.loads(zipfile.ZipFile(io.BytesIO(data)).read("manifest.json")), {i.filename: zipfile.ZipFile(io.BytesIO(data)).read(i) for i in zipfile.ZipFile(io.BytesIO(data)).infolist()}, True)
            probs += ffw.check_v1(m, entries)
        p = ffw.plan(m, entries, "rt950")
        img = btf.unpack(p.mcu)[0]
        probs += btf.check_image(img, btf.BOOT_MAX) + btf.ferrite_size_errors(img)
        if btf.FERRITE_MARK not in img:
            probs.append("not a Ferrite image")
        if m["build"].encode() not in img:
            probs.append("no build id")
        return {"ok": not probs, "problems": probs, "image_sha": __import__("hashlib").sha256(img).hexdigest(),
                "btf_sha": __import__("hashlib").sha256(p.mcu).hexdigest(),
                "parts": [[n, a, zlib.crc32(b)] for n, a, b in p.parts]}
    except ffw.Refused as e:
        return {"ok": False, "problems": e.problems}
    except Exception as e:  # noqa: BLE001
        return {"ok": False, "problems": [repr(e)]}


CASES = {
    "good": lambda: make(),
    "good-stored": lambda: make(deflate=False),
    "good-signed-flag": lambda: make(sig=True),
    "bad-sha": lambda: make(edit=lambda m: m["files"][1].__setitem__("sha256", "00" * 32)),
    "bad-calibration-target": lambda: make(edit=lambda m: m["files"][1].__setitem__("addr", 0x00F000)),
    "bad-update-area": lambda: make(edit=lambda m: m["files"][2].__setitem__("addr", 0x300000)),
    "bad-unaligned": lambda: make(edit=lambda m: m["files"][1].__setitem__("addr", 0x090100)),
    "bad-model": lambda: make(edit=lambda m: m.__setitem__("model", "UV-K5")),
    "bad-part-build": lambda: make(parts=[("text-en.bin", part(b"FTXT", b"x" * 50, "other99"), 0x090000, 0x10000)]),
    "bad-no-tag": lambda: make(img=image()[:0x3E0] + b"X" * 12 + image()[0x3EC:]),
    "bad-not-ferrite": lambda: make(img=image(mark=False)),
    "bad-too-big": lambda: make(img=image(n=0xED000 + 0x1000)),
    "bad-extra-file": lambda: make(extra={"evil.bin": b"x"}),
    "bad-format2": lambda: make(edit=lambda m: m.__setitem__("format", "ferrite-update-2")),
}

if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    v = {}
    for name, f in CASES.items():
        data = f()
        open(os.path.join(out, name + ".ffw"), "wb").write(data)
        v[name] = verdict(data)
    json.dump(v, open(os.path.join(out, "verdicts.json"), "w"), indent=1)
    for k, x in v.items():
        print(f"{k:24} {'OK ' if x['ok'] else 'REFUSED'} {x['problems'][:1]}")

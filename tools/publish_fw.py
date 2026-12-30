#!/usr/bin/env python3
"""Put a SpaceOdyssey950 build on the installer page (web/console/update.html): checks it as the page will, copies it
into web/console/firmware/ and lists it first in firmware/releases.json.

    tools/mkbtf.sh tx
    python3 tools/publish_fw.py "What changed | another change | a third"   (each " | " a line under What's new)
    python3 tools/publish_fw.py --file target/other.ffw "notes"

Then deploy web/console to the satradtel950 site on Netlify, as always.
"""
import argparse
import datetime
import json
import os
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools"))
import btf  # noqa: E402
import ffw  # noqa: E402

FW_DIR = os.path.join(ROOT, "web", "console", "firmware")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("notes", nargs="?", default="", help="what changed, shown on the page")
    ap.add_argument("--file", default=os.path.join(ROOT, "target", "ferrite-tx.ffw"))
    a = ap.parse_args()
    data = open(a.file, "rb").read()
    try:
        m, entries, _ = ffw.check(data, dev_unsigned=True)
        p = ffw.plan(m, entries, "rt950")
    except ffw.Refused as e:
        sys.exit("not published, the file was refused:\n  " + "\n  ".join(e.problems))
    if m["format"] != ffw.FORMAT:
        sys.exit("not published: the page installs one-radio builds (tools/mkbtf.sh tx), not combined releases")
    img = btf.unpack(p.mcu)[0]
    errs = btf.check_image(img, btf.BOOT_MAX) + btf.ferrite_size_errors(img)
    if errs:
        sys.exit("not published:\n  " + "\n  ".join(errs))
    # the release (R9) from crates/ferrite-core/src/lib.rs, the same the radio shows
    import re
    lib = open(os.path.join(ROOT, "crates", "ferrite-core", "src", "lib.rs"), encoding="utf-8").read()
    rm = re.search(r'pub const RELEASE: &str = "([^"]+)";', lib)
    release = rm.group(1) if rm else None
    name = f"SpaceOdyssey950-{release}.ffw" if release else f"SpaceOdyssey950-{m['version']}-{m['build'].replace('+', 'p')}.ffw"
    os.makedirs(FW_DIR, exist_ok=True)
    shutil.copyfile(a.file, os.path.join(FW_DIR, name))
    idx = os.path.join(FW_DIR, "releases.json")
    rel = json.load(open(idx)).get("releases", []) if os.path.exists(idx) else []
    rel = [r for r in rel if r.get("file") != name]
    rel = [r for r in rel if not release or r.get("release") != release]
    rel.insert(0, {"release": release, "version": m["version"], "build": m["build"], "kind": m.get("kind"),
                   "date": datetime.date.today().isoformat(), "file": name, "notes": a.notes})
    with open(idx, "w") as f:
        json.dump({"releases": rel}, f, indent=1)
    print(f"published {name}: W8CPT-SpaceOdyssey950 {release} from Ferrite {m['version']} build {m['build']} ({len(p.mcu) // 1024} KB, "
          f"{len(p.parts)} parts); {len(rel)} build(s) listed in web/console/firmware/releases.json")


if __name__ == "__main__":
    main()

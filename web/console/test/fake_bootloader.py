# python3 web/console/test/fake_bootloader.py LISTEN_PORT SIM_PORT FILE.ffw   (see test/README.txt)
# A cable stand-in for the installer test: forwards to ferrite-sim's link, turns into the RT-950's bootloader when the
# page sends Ferrite's REBOOT, checks every bootloader frame and block against the .ffw's firmware.btf, then goes back
# to forwarding (the "new" firmware being the simulator again).
import socket, select, struct, sys, time, zipfile, json
sys.path.insert(0, __import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "..", "..", "..", "tools"))
import flash
LISTEN, SIM, FFW = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
btf = zipfile.ZipFile(FFW).read("firmware.btf")
want_blocks = [btf[i:i+1024].ljust(1024, b"\0") for i in range(0, len(btf), 1024)]
REBOOT = flash.ferrite_reboot()
report = {"probes": 0, "blocks": 0, "errors": [], "end": False, "flows": []}

def reply(cmd, res):
    body = bytes([cmd, 0, res, 0, 0])
    c = flash.crc16(body)
    return b"\xAA" + body + struct.pack(">H", c) + b"\x55"

srv = socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); srv.bind(("127.0.0.1", LISTEN)); srv.listen(1)
cli, _ = srv.accept()
sim = socket.create_connection(("127.0.0.1", SIM))
mode, buf, stage, got = "link", b"", 0, []
silent_until = 0
while True:
    rs = [cli] + ([sim] if mode == "link" and sim else [])
    r, _, _ = select.select(rs, [], [], 0.05)
    if sim in r and mode == "link":
        d = sim.recv(65536)
        if not d: sim = None; continue
        cli.sendall(d)
    if cli in r:
        d = cli.recv(65536)
        if not d: break
        if mode == "link":
            i = (buf + d).find(REBOOT)
            buf = (buf + d)[-64:]
            if i >= 0:
                mode, buf, stage, got = "boot", b"", 0, []
                report["flows"].append("reboot->bootloader")
                silent_until = time.time() + 0.8      # the radio restarting: probes go unanswered a moment
                try: sim.close()
                except Exception: pass
                sim = None
                continue
            sim.sendall(d)
        else:
            buf += d
            while True:
                j = buf.find(b"\xAA")
                if j < 0: buf = b""; break
                buf = buf[j:]
                if len(buf) < 8: break
                cmd, seq, ln = buf[1], struct.unpack(">H", buf[2:4])[0], struct.unpack(">H", buf[4:6])[0]
                if len(buf) < 9 + ln: break
                fr, buf = buf[:9 + ln], buf[9 + ln:]
                body, crc = fr[1:6 + ln], struct.unpack(">H", fr[6 + ln:8 + ln])[0]
                if fr[-1] != 0x55 or flash.crc16(body) != crc:
                    cli.sendall(reply(cmd, 0xE1)); continue
                data = fr[6:6 + ln]
                if cmd == 0x42:
                    report["probes"] += 1
                    if time.time() < silent_until: continue
                    cli.sendall(reply(0x42, 0x06 if stage == 0 else 0xE5)); stage = max(stage, 1); continue
                if cmd == 0x0A: stage = 2; cli.sendall(reply(cmd, 6)); continue
                if cmd == 0x02:
                    if data != btf[0x3E0:0x400]: report["errors"].append("model tag data differs")
                    cli.sendall(reply(cmd, 6 if data[:12] == b"RT-950      " else 0xE6)); continue
                if cmd == 0x04:
                    n = struct.unpack(">H", data)[0]
                    if n != len(want_blocks) - 1: report["errors"].append(f"count {n} != {len(want_blocks)-1}")
                    cli.sendall(reply(cmd, 6)); continue
                if cmd == 0x03:
                    if seq == len(got) - 1: got[seq] = data; cli.sendall(reply(cmd, 6)); continue   # a block sent again
                    if seq != len(got): cli.sendall(reply(cmd, 0xE2)); continue
                    if seq == 5 and not report.get("dropped"):   # one lost reply, as a real cable sometimes does
                        report["dropped"] = True; got.append(data); continue
                    if seq < len(got): pass
                    got.append(data); report["blocks"] = len(got); cli.sendall(reply(cmd, 6)); continue
                if cmd == 0x45:
                    report["end"] = True
                    report["image_ok"] = got == want_blocks
                    cli.sendall(reply(cmd, 6))
                    json.dump(report, open("fake-bootloader-report.json", "w"))
                    time.sleep(1.5)                   # the radio starting the new firmware
                    sim = socket.create_connection(("127.0.0.1", SIM)); mode, buf = "link", b""
                    report["flows"].append("bootloader->ferrite")
                    continue
json.dump(report, open("fake-bootloader-report.json", "w"))

#!/usr/bin/env python3
"""Makes src/fir.rs: the recorder's two resampling filters, from the decoders' 24 kHz to 8 kHz and to 5 kHz.

Each filter is a low-pass at the up-sampled rate (24 kHz x L), its taps split into L phases (polyphase), Q15, each
phase summing to about 32768 so the gain is 1. Run: python3 crates/satrec/tools/fir.py > crates/satrec/src/fir.rs
"""
import numpy as np
from scipy import signal

def design(L, M, pass_hz, stop_hz, taps_per_phase):
    fs = 24000 * L
    n = taps_per_phase * L
    h = signal.remez(n, [0, pass_hz, stop_hz, fs / 2], [1, 0], weight=[1, 30], fs=fs)
    h = h * L
    phases = []
    for p in range(L):
        ph = h[p::L]
        q = np.round(ph * 32768).astype(int)
        phases.append(q)
    # report
    w, H = signal.freqz(h / L, worN=8192, fs=fs)
    db = 20 * np.log10(np.abs(H) + 1e-12)
    ripple = np.ptp(db[w <= pass_hz])
    stop = db[w >= stop_hz].max()
    return phases, ripple, stop

out = ["//! Made by `tools/fir.py` (don't edit): the resampling filters, Q15, polyphase.", ""]
for name, L, M, p, s, t in [("TO_8K", 1, 3, 3200, 4600, 48), ("TO_5K", 5, 24, 2200, 2700, 96)]:
    phases, ripple, stop = design(L, M, p, s, t)
    out.append(f"/// 24 kHz to {24000 * L // M} Hz: L = {L}, M = {M}; flat to {p} Hz (ripple {ripple:.2f} dB), {stop:.0f} dB past {s} Hz.")
    out.append(f"pub const {name}_L: usize = {L};")
    out.append(f"pub const {name}_M: usize = {M};")
    out.append(f"pub const {name}_TAPS: usize = {t};")
    out.append(f"/// Phase-major: phase p's taps are [p * {name}_TAPS..(p + 1) * {name}_TAPS], newest input first.")
    out.append(f"pub static {name}: [i16; {t * L}] = [")
    for ph in phases:
        assert all(-32768 <= v <= 32767 for v in ph), "tap out of range"
        out.append("    " + ", ".join(str(int(v)) for v in ph) + ",")
    out.append("];")
    out.append("")
print("\n".join(out))

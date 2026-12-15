#!/usr/bin/env bash
# Runs the Windows scripts of a gathered hand-test folder against stand-ins,
# so that a script that does not parse, or does not do what its instructions
# say, fails in CI and not at the REAPER session.
#
#   scripts/hand-tests/selftest-windows.sh <folder>
set -euo pipefail
folder="$(cd "${1:?usage: selftest-windows.sh <folder>}" && pwd)"
work="$(mktemp -d)"

# Two renders: identical, and then one with a single sample one unit off.
python3 - "$work" <<'PY'
import struct, sys, math
def wav(path, samples):
    data = b"".join(struct.pack("<f", s) for s in samples)
    fmt = struct.pack("<HHIIHH", 3, 2, 44100, 44100 * 8, 8, 32)
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE")
        f.write(b"fmt " + struct.pack("<I", 16) + fmt)
        f.write(b"data" + struct.pack("<I", len(data)) + data)
base = [0.5 * math.sin(i * 0.01) for i in range(20000)]
wav(sys.argv[1] + "/a.wav", base)
wav(sys.argv[1] + "/b.wav", base)
other = list(base)
other[12345] = struct.unpack("<f", struct.pack("<I", struct.unpack("<I", struct.pack("<f", other[12345]))[0] + 1))[0]
wav(sys.argv[1] + "/c.wav", other)
PY
same="$(powershell -NoProfile -ExecutionPolicy Bypass -File "$folder/compare-wavs.ps1" "$work/a.wav" "$work/b.wav")"
echo "$same"
echo "$same" | grep -q "IDENTICAL"
different="$(powershell -NoProfile -ExecutionPolicy Bypass -File "$folder/compare-wavs.ps1" "$work/a.wav" "$work/c.wav")"
echo "$different"
echo "$different" | grep -q "DIFFERENT: 1 of"

# The installer, into a stand-in for the user's local application data.
fake="$(cygpath -w "$work/local")"
mkdir -p "$work/local"
LOCALAPPDATA="$fake" powershell -NoProfile -ExecutionPolicy Bypass -File "$folder/install-windows.ps1"
test -e "$work/local/Programs/Common/CLAP/Mangue Pluck.clap"
test -e "$work/local/Programs/Common/VST3/Mangue Pluck.vst3"
LOCALAPPDATA="$fake" powershell -NoProfile -ExecutionPolicy Bypass -File "$folder/install-windows.ps1" -Uninstall
test ! -e "$work/local/Programs/Common/CLAP/Mangue Pluck.clap"
echo "the Windows scripts pass their self-test"

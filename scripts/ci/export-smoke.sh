#!/usr/bin/env bash
# macOS CI: make a music project from a 6 s song and a 2 s take placed at 2 s, export it with the
# app's headless CLI, and check the MP4 runs the whole song with one sound track and a picture.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT
export STAGEHAND_HOME="$t/projects" HOME="$t"

python3 - "$t/song.wav" <<'PY'
import math, random, struct, sys, wave
rate, secs = 48000, 6
w = wave.open(sys.argv[1], "wb")
w.setnchannels(2); w.setsampwidth(2); w.setframerate(rate)
random.seed(1)
frames = bytearray()
for i in range(rate * secs):
    x = int(8000 * (random.random() - 0.5) * (1 + math.sin(i / 3000)))
    frames += struct.pack("<hh", x, x)
w.writeframes(bytes(frames)); w.close()
PY

cli="$root/target/debug/stagehand-cli"
app="$root/target/debug/stagehand"
"$cli" import --master "$t/song.wav" --out "$t/proj" --no-sync "$root/crates/core/fixtures/take-aac.mov"
"$cli" set-sync "$t/proj" --take A --offset 2000
out="$("$app" export "$t/proj" | tail -1)"
echo "exported: $out"
test -s "$out"
python3 "$root/scripts/ci/mp4_tracks.py" "$out" | tee "$t/tracks.txt"
python3 - "$t/tracks.txt" <<'PY'
import sys
rows = [l.split() for l in open(sys.argv[1]) if l.strip()]
snd = [float(s) for k, s in rows if k == "soun"]
vid = [float(s) for k, s in rows if k == "vide"]
assert len(snd) == 1, f"one sound track (the song), got {rows}"
assert abs(snd[0] - 6.0) < 0.1, f"the whole 6 s song plays, got {snd[0]}"
assert vid and abs(max(vid) - 6.0) < 0.1, f"the picture runs the whole song (black where no take), got {vid}"
print("export smoke test: ok")
PY

# 720p editing proxies keep the original's timing exactly
"$app" proxies "$t/proj" --all | tee "$t/proxies.txt"
proxy="$(cut -f3 "$t/proxies.txt" | head -1)"
test -s "$proxy"
python3 "$root/scripts/ci/mp4_tracks.py" "$root/crates/core/fixtures/take-aac.mov" > "$t/orig.txt"
python3 "$root/scripts/ci/mp4_tracks.py" "$proxy" | tee "$t/proxy.txt"
python3 - "$t/orig.txt" "$t/proxy.txt" <<'PY'
import sys
def vid(p):
    return [float(s) for k, s in (l.split() for l in open(p) if l.strip()) if k == "vide"]
o, p = vid(sys.argv[1]), vid(sys.argv[2])
assert len(p) == 1, f"one picture track in the proxy, got {p}"
assert abs(p[0] - o[0]) < 0.05, f"proxy runs as long as the original: {p[0]} vs {o[0]}"
print("proxy smoke test: ok")
PY
# the export ignores proxies: it still reads the original files
out2="$("$app" export "$t/proj" | tail -1)"
test -s "$out2"

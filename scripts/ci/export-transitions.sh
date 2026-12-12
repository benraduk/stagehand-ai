#!/usr/bin/env bash
# macOS: export the same music-video edit with no transition and with each transition template, and
# check the picture and the song are untouched: same video frame count, same audio sample count and
# the same audio sample sizes (the song is encoded identically), whole song long.
# Needs `cargo build -p stagehand -p stagehand-core -p stagehand-cli` first. Not wired into CI yet.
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
mcp="$root/target/debug/stagehand-mcp"
cp "$root/crates/core/fixtures/take-aac.mov" "$t/a.mov"
cp "$root/crates/core/fixtures/take-aac.mov" "$t/b.mov"
"$cli" import --master "$t/song.wav" --out "$t/proj" --no-sync "$t/a.mov" "$t/b.mov"
# both 2 s takes cover 2-4 s of the song: a cut at 3 s has a second of footage either side
"$cli" set-sync "$t/proj" --take A --offset 2000
"$cli" set-sync "$t/proj" --take B --offset 2000

# set_edit over MCP, as Claude would; the app's CLI picks the suggestion up on export
edit() {
  local tr="$1"
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"set_edit\",\"arguments\":{\"project\":\"$t/proj\",\"switches\":[{\"at_s\":0,\"angle\":\"A\"},{\"at_s\":3,\"angle\":\"B\"$tr}]}}}" | "$mcp" > "$t/mcp.out"
  grep -q '"isError":true' "$t/mcp.out" && { cat "$t/mcp.out"; exit 1; } || true
}
export_as() {
  local out
  out="$("$app" export "$t/proj" | tail -1)"
  test -s "$out"
  cp "$out" "$t/$1.mp4"
}

edit ''
export_as plain
for kind in fade fadeblack fadewhite wipeleft wiperight; do
  edit ",\"transition\":{\"kind\":\"$kind\",\"frames\":8}"
  "$app" info "$t/proj" | grep -q "$kind" || { echo "info does not list the $kind transition"; exit 1; }
  export_as "$kind"
  python3 - "$t/plain.mp4" "$t/$kind.mp4" "$kind" <<'PY'
import struct, sys

def boxes(d, s, e):
    i = s
    while i + 8 <= e:
        size, kind = struct.unpack(">I4s", d[i:i + 8])
        head = 8
        if size == 1:
            size = struct.unpack(">Q", d[i + 8:i + 16])[0]; head = 16
        elif size == 0:
            size = e - i
        if size < head:
            break
        yield kind, i + head, i + size
        i += size

def find(d, s, e, path):
    if not path:
        return [(s, e)]
    out = []
    for k, bs, be in boxes(d, s, e):
        if k == path[0]:
            out += find(d, bs, be, path[1:])
    return out

def tracks(p):
    d = open(p, "rb").read()
    res = {}
    for ts, te in find(d, 0, len(d), [b"moov", b"trak"]):
        (hs, he), = find(d, ts, te, [b"mdia", b"hdlr"])
        kind = d[hs + 8:hs + 12].decode("latin-1")
        (ms, me), = find(d, ts, te, [b"mdia", b"mdhd"])
        if d[ms] == 1:
            scale, dur = struct.unpack(">IQ", d[ms + 20:ms + 32])
        else:
            scale, dur = struct.unpack(">II", d[ms + 12:ms + 20])
        (ss, se), = find(d, ts, te, [b"mdia", b"minf", b"stbl", b"stsz"])
        fixed, count = struct.unpack(">II", d[ss + 4:ss + 12])
        sizes = [fixed] * count if fixed else list(struct.unpack(">%dI" % count, d[ss + 12:ss + 12 + 4 * count]))
        res.setdefault(kind, []).append((count, dur / scale if scale else 0.0, sizes))
    return res

a, b, kind = tracks(sys.argv[1]), tracks(sys.argv[2]), sys.argv[3]
assert len(a["soun"]) == 1 and len(b["soun"]) == 1, "one sound track: the song"
assert len(b["vide"]) == 1, f"one picture track, got {len(b['vide'])}"
(va, vda, _), (vb, vdb, _) = a["vide"][0], b["vide"][0]
(sa, sda, za), (sb, sdb, zb) = a["soun"][0], b["soun"][0]
assert va == vb, f"{kind}: video frame count changed: {va} -> {vb}"
assert abs(vda - vdb) < 1e-3, f"{kind}: picture length changed: {vda} -> {vdb}"
assert sa == sb and abs(sda - sdb) < 1e-6, f"{kind}: audio changed: {sa} samples {sda}s -> {sb} samples {sdb}s"
assert za == zb, f"{kind}: the song was encoded differently"
assert abs(sdb - 6.0) < 0.1, f"{kind}: the whole 6 s song plays, got {sdb}"
print(f"{kind}: {vb} frames, {sb} audio samples, unchanged: ok")
PY
done
echo "transition export check: ok"

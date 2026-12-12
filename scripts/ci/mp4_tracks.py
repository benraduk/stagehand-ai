#!/usr/bin/env python3
"""Print each track of an MP4 as `kind seconds` (kind: vide, soun, ...). Standard library only."""
import struct
import sys

CONTAINERS = {b"moov", b"trak", b"mdia"}


def boxes(data, start, end):
    i = start
    while i + 8 <= end:
        size, kind = struct.unpack(">I4s", data[i : i + 8])
        head = 8
        if size == 1:
            size = struct.unpack(">Q", data[i + 8 : i + 16])[0]
            head = 16
        elif size == 0:
            size = end - i
        if size < head:
            break
        yield kind, i + head, i + size
        i += size


def tracks(data):
    for kind, s, e in boxes(data, 0, len(data)):
        if kind != b"moov":
            continue
        for k, ts, te in boxes(data, s, e):
            if k != b"trak":
                continue
            handler, secs = None, None
            for mk, ms, me in boxes(data, ts, te):
                if mk != b"mdia":
                    continue
                for bk, bs, be in boxes(data, ms, me):
                    if bk == b"hdlr":
                        handler = data[bs + 8 : bs + 12].decode("latin-1")
                    elif bk == b"mdhd":
                        v = data[bs]
                        if v == 1:
                            scale, dur = struct.unpack(">IQ", data[bs + 20 : bs + 32])
                        else:
                            scale, dur = struct.unpack(">II", data[bs + 12 : bs + 20])
                        secs = dur / scale if scale else 0.0
            yield handler, secs


if __name__ == "__main__":
    with open(sys.argv[1], "rb") as f:
        data = f.read()
    for h, s in tracks(data):
        print(f"{h} {s:.3f}")

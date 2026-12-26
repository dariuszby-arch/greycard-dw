#!/usr/bin/env python3
"""Generate a 16-bit RGB PNG without third-party tools for the package smoke tests."""
import struct
import sys
import zlib
from pathlib import Path

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

w, h = 320, 200
raw = b"".join(b"\0" + b"".join(struct.pack(">HHH", x * 193, y * 313, (x * 107 + y * 113) % 65536) for x in range(w)) for y in range(h))
Path(sys.argv[1]).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 16, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))

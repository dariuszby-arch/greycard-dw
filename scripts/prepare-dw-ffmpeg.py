#!/usr/bin/env python3
"""Select the exact pinned Windows FFmpeg archive's two required executables."""
import hashlib
import pathlib
import shutil
import sys
import zipfile

VERSION = "8.0.1"
URL = "https://github.com/GyanD/codexffmpeg/releases/download/8.0.1/ffmpeg-8.0.1-full_build.zip"
SHA256 = "467cde100a47ed4b03a897988aeb4a296890c1e2b2d2864204657d002bc5fb90"

archive, destination = map(pathlib.Path, sys.argv[1:])
with archive.open("rb") as src:
    digest = hashlib.file_digest(src, "sha256").hexdigest()
assert digest == SHA256, "unexpected FFmpeg archive checksum"
destination.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(archive) as z:
    files = z.namelist()
    for name in ("ffmpeg.exe", "ffprobe.exe"):
        entries = [p for p in files if pathlib.PurePosixPath(p).name == name]
        assert len(entries) == 1, (name, entries)
        with z.open(entries[0]) as source, (destination / name).open("wb") as target:
            shutil.copyfileobj(source, target)
    licenses = [p for p in files if pathlib.PurePosixPath(p).name.lower() in
                ("license", "license.txt", "copying", "copying.txt")]
    assert licenses, "FFmpeg distribution missing license"
    for i, entry in enumerate(licenses):
        (destination / f"LICENSE-{i+1}.txt").write_bytes(z.read(entry))
    for p in files:
        if pathlib.PurePosixPath(p).name.lower() in ("readme.txt", "readme.md"):
            (destination / "UPSTREAM-README.txt").write_bytes(z.read(p))
            break
(destination / "SOURCE-AND-VERSION.txt").write_text(
    f"FFmpeg {VERSION} (Gyan full Windows x64 build)\n"
    f"Binary archive: {URL}\nSHA-256: {SHA256}\n"
    "FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/n8.0.1\n"
    "Build distribution and third-party component information: https://www.gyan.dev/ffmpeg/builds/\n"
    "Release/source links: https://github.com/GyanD/codexffmpeg/releases/tag/8.0.1\n"
    "Licensing details are included with the upstream license and README.\n",
    encoding="utf-8",
)

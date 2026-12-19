from pathlib import Path
import json
import re
import subprocess
import sys
import zipfile

stage = Path(sys.argv[1]).resolve()
baseline_archive = Path(sys.argv[2]).resolve()
work = baseline_archive.parent / "jxl-lossless-benchmark"
work.mkdir(exist_ok=True)
with zipfile.ZipFile(baseline_archive) as archive:
    archive.extractall(work / "baseline")
baseline = next((work / "baseline").glob("*/greycard.exe"))
ffmpeg = stage / "dw-ffmpeg/ffmpeg.exe"
ffprobe = stage / "dw-ffmpeg/ffprobe.exe"


def run(*args, timeout=360):
    return subprocess.check_output(
        [str(arg) for arg in args],
        cwd=work,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


run(ffmpeg, "-nostdin", "-v", "error", "-f", "lavfi", "-i",
    "testsrc=size=12000x8000:rate=1", "-frames:v", "1",
    "-pix_fmt", "rgb48be", "-c:v", "png", "-threads", "4", "-update", "1",
    "-y", "source-rgb16.png")

times = {}
decoded = {}
for label, exe in (("fix1", baseline), ("fix2", stage / "greycard.exe")):
    target = f"{label}-lossless16.jxl"
    log = run(exe, "-v", "export", "source-rgb16.png", target, "--cpu", "--no-sidecars",
              "--long-edge", "12000", "--jxl-bits", "16", "--jxl-lossless", "--jxl-effort", "7")
    print(f"\n{label}\n{log}", flush=True)
    (work / f"{label}.log").write_text(log, encoding="utf-8")
    match = re.search(
        r"JPEG XL encode: 12000x8000, 16 bits, quality \d+, effort 7, lossless true, "
        r"mode original, distance 0\.0000, \d+ bytes, ([0-9.]+)s", log
    )
    if not match or "native libjxl" not in log:
        raise RuntimeError(f"{label} did not use the expected JPEG XL encoder settings")
    times[label] = float(match[1])
    probe = json.loads(run(ffprobe, "-v", "error", "-select_streams", "v:0", "-show_entries",
                           "stream=codec_name,width,height,pix_fmt", "-of", "json", target))
    stream = probe["streams"][0]
    if (stream["codec_name"], stream["width"], stream["height"], stream["pix_fmt"]) != (
        "jpegxl", 12000, 8000, "rgb48le"
    ):
        raise RuntimeError(f"Unexpected {label} image: {stream}")
    decoded[label] = run(ffmpeg, "-nostdin", "-v", "error", "-xerror", "-threads", "4",
                         "-i", target, "-frames:v", "1", "-pix_fmt", "rgb48le",
                         "-c:v", "rawvideo", "-f", "hash", "-hash", "sha256", "-").strip()
    if not re.fullmatch(r"SHA256=[0-9a-f]{64}", decoded[label]):
        raise RuntimeError(f"{label} independent pixel decode did not return a digest")
    print(f"{label} decoded RGB16: {decoded[label]}", flush=True)

if decoded["fix1"] != decoded["fix2"]:
    raise RuntimeError("The decoded 16-bit pixel samples differ")
reopened = run(stage / "greycard.exe", "-v", "export", "fix2-lossless16.jxl", "reopened.png",
               "--cpu", "--no-sidecars", "--long-edge", "512")
if "picture 12000x8000" not in reopened:
    raise RuntimeError(reopened)
print(f"Lossless 96 Mpix encoding: {times['fix1']:.3f}s -> {times['fix2']:.3f}s "
      f"({times['fix1'] / times['fix2']:.2f}x faster), decoded RGB16 identical", flush=True)
if times["fix2"] >= times["fix1"]:
    raise RuntimeError("The optimized Windows build did not shorten lossless encoding")

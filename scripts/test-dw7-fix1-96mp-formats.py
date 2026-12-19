import json
import os
from pathlib import Path
import subprocess
import time

package = Path("package/Greycard_DW_0.14.1-dw7-fix1_Windows_x64").resolve()
greycard = package / "greycard.exe"
ffmpeg = package / "dw-ffmpeg/ffmpeg.exe"
ffprobe = package / "dw-ffmpeg/ffprobe.exe"
base = ["--cpu", "--no-sidecars"]
size = (12000, 8000)
fixture = "source-rgb16.png"
rows = []
logs = Path("logs")
logs.mkdir()

def call(args, timeout=240):
    return subprocess.run(
        [str(arg) for arg in args],
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )

def verify(path):
    probe = call([ffprobe, "-v", "error", "-select_streams", "v:0", "-show_entries",
                  "stream=codec_name,width,height,pix_fmt", "-of", "json", path])
    if probe.returncode:
        raise RuntimeError(probe.stderr)
    info = json.loads(probe.stdout)["streams"][0]
    if (info["width"], info["height"]) != size:
        raise RuntimeError(f"Unexpected dimensions: {info}")
    pixels = call([ffmpeg, "-nostdin", "-v", "error", "-xerror", "-threads", "4", "-i", path,
                   "-map", "0:v:0", "-frames:v", "1", "-f", "null", "-"])
    if pixels.returncode:
        raise RuntimeError(pixels.stderr)
    return info["pix_fmt"]

version = call([greycard, "--version"])
assert version.returncode == 0 and version.stdout.strip() == "greycard 0.14.1-dw7-fix1", version
print(version.stdout.strip(), flush=True)
generated = call([ffmpeg, "-nostdin", "-v", "error", "-f", "lavfi", "-i",
                  "testsrc=size=12000x8000:rate=1", "-frames:v", "1", "-pix_fmt", "rgb48be",
                  "-c:v", "png", "-threads", "4", "-update", "1", "-y", fixture])
assert generated.returncode == 0, generated.stderr
assert verify(fixture) == "rgb48be", "The fixture must be 16-bit RGB PNG"

formats = [
    ("JPEG", "jpeg.jpg", [], True),
    ("PNG", "png.png", [], True),
    ("WebP lossless", "webp.webp", [], False),
    ("JPEG XL lossy 16-bit", "jxl-lossy16.jxl",
     ["--jxl-bits", "16", "--jxl-lossy", "--jxl-quality", "95", "--jxl-effort", "7"], True),
    ("JPEG XL lossless 16-bit", "jxl-lossless16.jxl",
     ["--jxl-bits", "16", "--jxl-lossless", "--jxl-effort", "7"], True),
    ("JPEG XL lossless 8-bit", "jxl-lossless8.jxl",
     ["--jxl-bits", "8", "--jxl-lossless", "--jxl-effort", "7"], True),
]
for label, output, settings, accepts in formats:
    started = time.monotonic()
    stage = "export"
    try:
        written = call([greycard, "-v", "export", fixture, output, *base,
                        "--long-edge", "12000", *settings])
        (logs / f"{output}-export.txt").write_text(written.stdout + written.stderr, encoding="utf-8")
        if written.returncode:
            raise RuntimeError(written.stdout + written.stderr)
        stage = "independent decode"
        info = verify(output)
        stage = "reopen"
        opened = call([greycard, "-v", "export", output, f"{output}-preview.png", *base,
                       "--long-edge", "512"])
        reopened = opened.stdout + opened.stderr
        (logs / f"{output}-reopen.txt").write_text(reopened, encoding="utf-8")
        if accepts:
            if opened.returncode or "picture 12000x8000" not in reopened:
                raise RuntimeError(reopened)
        else:
            if not opened.returncode or "is not a RAW, JPEG, PNG or TIFF file" not in reopened:
                raise RuntimeError(reopened)
        backend = ", ".join(
            line.strip() for line in (written.stdout + written.stderr).splitlines()
            if "JPEG XL backend:" in line
        )
        result = f"export=OK (12000x8000, {info}), reopen={'OK' if accepts else 'unsupported'}"
        if backend:
            result += f"; {backend}"
        rows.append((label, result, True))
    except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        rows.append((label, f"{stage}: {str(error).strip()[-2000:]}", False))
    print(f"{label}: {rows[-1][1]} ({time.monotonic() - started:.1f} s)", flush=True)

with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
    summary.write("## Greycard DW7 FIX1 Windows x64, 12000 × 8000\n\n")
    summary.write("| Format | Result |\n| --- | --- |\n")
    for label, result, _ in rows:
        result = result.replace("\n", " ").replace("|", "/")
        summary.write(f"| {label} | {result} |\n")
if not all(ok for _, _, ok in rows):
    raise SystemExit(1)

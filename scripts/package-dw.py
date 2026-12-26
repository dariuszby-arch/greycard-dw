#!/usr/bin/env python3
"""Package Greycard DW from already built, validated binaries."""
import argparse, shutil, tomllib, zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
p = argparse.ArgumentParser()
p.add_argument('--platform', choices=['windows', 'mx'], required=True)
p.add_argument('--binaries', type=Path, required=True)
p.add_argument('--runtime', type=Path, required=True)
p.add_argument('--gcc-runtime', type=Path)
p.add_argument('--pthread', type=Path)
p.add_argument('--ffmpeg-runtime', type=Path)
p.add_argument('--output', type=Path, default=root / 'dist-dw')
a = p.parse_args()
version = tomllib.loads((root / 'Cargo.toml').read_text())['workspace']['package']['version']
name = f'Greycard_DW_{version}_{"Windows_x64" if a.platform == "windows" else "MX_Linux_x86_64"}'
stage = a.output / (name if a.platform == 'windows' else name + '.AppDir')
stage.mkdir(parents=True, exist_ok=True)
for src, dst in [(root/'LICENSE', 'LICENSE'), (root/'README_DW_PL.md', 'README_PL.md'), (root/'target/THIRD-PARTY-NOTICES', 'THIRD-PARTY-NOTICES')]:
    shutil.copy2(src, stage / dst)
if a.platform == 'windows':
    shutil.copy2(root/'packaging/notices/gcc-dw-runtime.txt', stage/'GCC-RUNTIME-NOTICES')
    shutil.copy2(a.binaries / 'greycard-ui.exe', stage / 'Greycard_DW.exe')
    shutil.copy2(a.binaries / 'greycard.exe', stage / 'greycard.exe')
    for dll in a.runtime.glob('*.dll'):
        shutil.copy2(dll, stage / dll.name)
    if a.gcc_runtime:
        for dll in ['libstdc++-6.dll', 'libgcc_s_seh-1.dll']:
            shutil.copy2(a.gcc_runtime / dll, stage / dll)
    if a.pthread:
        shutil.copy2(a.pthread, stage / a.pthread.name)
    # DW10 packages no libjxl-enabled FFmpeg. Older DW workflows can
    # still pass the runtime when building their own versions.
    if a.ffmpeg_runtime:
        for exe in ('ffmpeg.exe', 'ffprobe.exe'):
            if not (a.ffmpeg_runtime / exe).is_file():
                p.error(f'Missing bundled {exe}')
        shutil.copytree(a.ffmpeg_runtime, stage / 'dw-ffmpeg', dirs_exist_ok=True)
    out = a.output / (name + '.zip')
    with zipfile.ZipFile(out, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=8) as z:
        for f in sorted(stage.rglob('*')):
            if f.is_file(): z.write(f, Path(name) / f.relative_to(stage))
else:
    bindir = stage/'usr/bin'
    bindir.mkdir(parents=True, exist_ok=True)
    for src, dst in [('greycard-ui', 'Greycard_DW'), ('greycard', 'greycard')]:
        shutil.copy2(a.binaries / src, bindir / dst)
        (bindir / dst).chmod(0o755)
    shutil.copy2(a.runtime / 'libonnxruntime.so.1.28.0', bindir / 'libonnxruntime.so')
    shutil.copy2(a.runtime / 'libonnxruntime_providers_shared.so', bindir / 'libonnxruntime_providers_shared.so')
    shutil.copy2(root/'assets/icon/greycard.svg', stage/'greycard-dw.svg')
    (stage/'greycard-dw.desktop').write_text('[Desktop Entry]\nType=Application\nName=Greycard DW\nExec=Greycard_DW\nIcon=greycard-dw\nCategories=Graphics;Photography;\nTerminal=false\n')
    (stage/'AppRun').write_text('''#!/bin/sh
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
# The portable MX package uses Microsoft's CPU AI runtime (glibc 2.27),
# because upstream Dawn requires glibc 2.38. Rendering still uses the GPU.
if [ -z "${GREYCARD_ORT_DYLIB:-}" ]; then export GREYCARD_MODELS_CPU=1; fi
if [ "${1:-}" = "--cli" ]; then
    shift
    exec "$here/usr/bin/greycard" "$@"
fi
exec "$here/usr/bin/Greycard_DW" "$@"
''')
    (stage/'AppRun').chmod(0o755)
    out = stage
print(out)

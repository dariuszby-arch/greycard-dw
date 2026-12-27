# §861. An opt-in GCD archive in JPEG XL

DW10 experiment. A frame's GCD is more than its current develop. It contains
history, alternate versions, masks (including brush strokes and learned mask
instructions), retouching, meta, version floors and revision counters. Some
develops additionally name profiles, LUTs, models or cached results. Archiving
the GCD must retain its exact bytes and does not by itself make every external
dependency portable.

## Storage and safety

Use a private JPEG XL top-level box of type `gcd `, separate from Exif and
XMP. This avoids rewriting a camera's TIFF IFDs or MakerNote and is not an
EXIF tag. It contains eight bytes `DWGCD\\0\\x01\\0`, a big-endian
64-bit uncompressed byte count, a 32-byte BLAKE3 digest and one gzip member.
Both compressed and uncompressed lengths are bounded, unknown versions and
duplicate boxes are refused, the JSON object is validated without modifying
it, and non-GCD boxes are copied byte for byte and verified by hash. No image
decode or re-encode is needed. A bare codestream is refused for writing; JPEG
XL containers are supported first. Other tools may discard an unknown box.

All writes are to a new temporary file and verified before non-overwriting
publication for ordinary archive commands. The separate offline sync command
can replace one older copy after saving a verified, non-overwriting backup.
No automatic deletion, auto-application, or modification of the existing
editor storage policy.

## Trial command line

- `greycard gcd embed picture.jxl archived.jxl` (finds the sidecar beside the
  file or under .greycard; different dated copies are selected by save time)
- `greycard gcd verify archived.jxl` (also reports last revision time)
- `greycard gcd sync picture.jxl --backup older.gcd` synchronizes an existing
  image/sidecar pair. Close the editor and any other writers first. The latest
  GCD revision's UTC Unix seconds take precedence, never the file's mtime.
  Identical bytes are a no-op; equal or missing timestamps with different
  bytes are refused rather than guessed. With `--external-primary` (legacy
  external mode), the external GCD is always authoritative, even if older;
  the newer embedded data is backed up before replacement. The non-authoritative
  data is backed up exactly, only its location is replaced, and both copies
  are verified. No new revision is made merely by copying. Two external locations require manual resolution.
  This is offline only; live editor integration needs coordination with
  checked-save, library index, caching and concurrent writers.
- `greycard gcd extract archived.jxl recovered.gcd`
- `greycard gcd remove archived.jxl stripped.jxl`
- `greycard gcd carry source.tif converted.jxl archived.jxl` (transfer the
  original GCD to a new copy of an already-converted JXL; archival only)
- `--gcd explicit.gcd` disambiguates a source; `--max-bytes N` on embed/carry
  caps the complete output. It does not recompress an image to meet the cap.
  A future converter can reserve `embedded_gcd::overhead` before Jixel's target
  search, and must verify the final size.
- `greycard gcd convert output-directory source.tif source.png --bits 16 --lossless --cpu`
  converts a queue to JXL sequentially through the existing headless exporter,
  without reading/writing source edits. If a GCD exists it archives the whole
  payload. `--max-bytes N` reserves the archive overhead before encoding.
  Output names retain the source extension and add .jxl; files never overwrite.
  The conversion uses the selected export color profile, not a guaranteed
  byte-identical source ICC; the conversion is neutral/rendered, not lossless
  preservation of raw samples.

The original file extension is part of the ordinary GCD path:
`picture.jxl.gcd`, not `picture.gcd`. Close the editor before manually
extracting an archive to the exact sidecar path. Only do that for the same
source samples and geometry, or explicitly handle a mismatch; a rendered
export must not automatically apply its old recipe again.

## Before replacing a sidecar

There are direct callers of Sidecar::find/load/save_checked throughout
greycard-library (index, held records, archive, export records), greycard-ui
(rows, checked saves, synchronization, move, deletion, culling, refresh),
greycard-engine (headless, masks and prefetch), and the CLI. The expected
save's identity depends on the sidecar bytes, stat, revisions, and the index.
The default external-sidecar path remains unchanged in this first experiment.

A later storage abstraction must preserve those guards, refresh cache/index
keys, handle concurrent writers and read-only version floors, and make
conflicts explicit. Test external/embedded/both modes, including editing,
history, undo, alternate versions, masks, deletion, sync, folder/RAW companion
moves, archive, and undo of a failed migration. Only allow removing external
GCD after a verified read-back and explicit user choice. Never modify RAW
files by default.

## Conversion

Reuse the existing export engine and the PhotoCraft DW queue model for a
future GUI converter, one output format for the entire queue. Preserve GCD
archives and the requested EXIF/ICC/XMP. Do not silently drop unsupported
data: keep an external copy or refuse the operation. Geometry, sample depth,
RAW processing and a change of profile can invalidate mask/retouch placement
or make the old recipe inappropriate. Explicitly distinguish an editable
source from an already-rendered export. The `carry` and `convert` commands are the first archival transfer and
queue seams, not a fully integrated graphical converter or a cross-format
metadata writer.

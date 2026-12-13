# Greycard DW: JPEG XL export

The DW1 fork of v0.14.1 adds JPEG XL to the common export path, the
export sheet, saved settings and presets, the queue, and `greycard export`.
JPEG quality remains independent. JPEG XL defaults to lossy quality 95,
effort 7, and integer 16-bit samples, with EXIF, XMP, and ICC enabled.

Quality uses libjxl's `JxlEncoderDistanceFromQuality`, clamped to distance
0.01 at lossy 100. Only the explicit lossless setting sets both distance
zero and `JxlEncoderSetFrameLossless`. Effort 1–9 does not change distance.
Lossless guarantees the rendered integer samples, not the original RAW.
The sixteen-bit export is rendered directly to u16, without an u8 stage.
Grayscale uses Modular coding, including in lossy mode, to keep one-channel
output compatible with jxl-oxide 0.12.6's image adapter.

The reference libjxl 0.13 is statically linked through jpegxl-sys 0.14.
An encoder and its at-most-eight-worker pool are owned for one encode;
RAII drops both on errors. Pixel lengths and dimensions are checked before
passing slices to the native API. The queue budgets an estimate of twelve
times the pixels plus 32 MiB for scratch; it is an allowance, not a measured
hard limit on libjxl's allocations.

The existing provenance generators supply the metadata. `Exif` boxes hold
four big-endian zero offset bytes followed by the bare TIFF payload;
`xml ` boxes hold the uncompressed XMP packet. All/No edit/None retain their
meaning, and None overrides the EXIF/XMP switches. This is Greycard's
existing set of generated tags, not a promise to copy every source MakerNote.
The ICC is passed to the encoder without converting the rendered samples.
With ICC disabled, built-in spaces use structured chromaticities and their
transfer function instead; a custom file profile requires embedding its ICC.

The shared picture reader recognizes JXL and registers a jxl-oxide adapter.
The adapter preserves original RGB/gray ICC bytes, adds bounded uncompressed
XMP box reading, and delegates pixel and EXIF decoding. Compressed XMP boxes
in files from other writers are not exposed by this adapter. JXL exports
use uncompressed boxes. Native and image-crate decoders are tested separately.

Settings, export presets, and overwrite-if-changed fingerprints carry the
JPEG XL choices. Old settings keep their old JPEG defaults. Switching to
lossless does not replace the last lossy quality in the saved sheet.

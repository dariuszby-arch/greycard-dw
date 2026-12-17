# §860. An optional DNG geometry switch (2026-12-17)

A user reports an original RAW with corrected distortion and its Adobe
DNG Converter copy first looking straight, then bowed when the develop
replaces the embedded preview. Disabling Lens does not remove it. The
pair is not available, so neither double application nor a fault in the
file or its warp interpretation is established.

## What the DW6 FIX2 source does

- The initial camera picture may be the DNG's embedded JPEG. It is not
  evidence of the geometry of the raw samples.
- `decode/rawler_backend.rs::dng_tags` reads OpcodeList3 from the DNG
  raw-image IFD. rawler's decoder stores those lists but does not apply
  their geometric warps in `raw_image`.
- The engine's Demosaic calls `demosaic_prepared`, not core's complete
  `develop` which also applies DNG warps. There is no automatic second
  call through core's full develop in that stage.
- `stages` schedules the file's Warp before IntoWorking, independently
  of `edit.lens.enabled`. `walk` applies it to camera RGB once; a pair
  of learned/plain images is warped once per image, not twice to one.
- `Lens::over_file` normally suppresses the database's distortion when
  the DNG already supplies a warp. A lens chosen by hand deliberately
  keeps its profile correction. Thus a profile can be stacked by an
  explicit lens choice, but the default is not always double correction.
- The opcode parser skips the legacy WarpRectilinear immediately after
  an optional WarpRectilinear2; both representations are not always
  applied together. Other lists require checking the actual file.

## The explicit switch

`Lens::dng_skip_warp` is false by default and absent from JSON while
false. Older edits load with it off and keep their default serialization
and develop keys. The sparse-edit census includes it, so history,
sidecars, Lens reset, copies and presets retain the choice.

The Lens panel shows the switch only for `.dng`, case insensitive. It
remains clickable with Lens off and no lens profile. A checked switch
omits the embedded geometric correction. The profile remains controlled
by the existing Lens/Profile/Distortion switches: with Lens off, neither
an embedded warp nor a profile distortion runs; with Lens on, the profile
may correct instead. Unchecking restores the old processing.

The engine resolves this before building the shared stage list, by a
local copy of facts with the warp omitted. Original decode facts stay
unchanged. The CA rule is resolved against what actually runs. This
covers the viewport, reduced pictures, masks' bases, edited thumbnails
and export. Merge input handling stays as before. Gain maps, bad-pixel
repair, color matrices and the DNG file itself are untouched.

Tests cover default compatibility, persistence and cache restoration,
each develop purpose, missing profiles and Lens off, ordinary RAWs and
rendered pictures, CA on mosaic and linear DNGs, and clicking the GUI
control while Lens is off. These checks do not replace a visual test
of the reporter's original RAW/DNG pair.

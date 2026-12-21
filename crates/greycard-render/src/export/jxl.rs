//! JPEG XL through the reference libjxl encoder. All native objects
//! are owned for one encode and released on every error path.

use super::{Output, Pixels};
#[cfg(any(windows, test))]
mod fast;
mod max_size;
use anyhow::{Context, Result, bail, ensure};
use jpegxl_sys::color::color_encoding::*;
use jpegxl_sys::common::types::*;
use jpegxl_sys::encoder::encode::*;
use jpegxl_sys::metadata::codestream_header::JxlBasicInfo;
use jpegxl_sys::threads::thread_parallel_runner::*;
use serde::{Deserialize, Serialize};
use std::{ffi::c_void, mem::MaybeUninit, ptr};

/// The options kept separately from JPEG's quality, in sheets and presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JxlSettings {
    pub quality: u8,
    /// Maximum complete file size in bytes, in lossy mode only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    pub lossless: bool,
    pub effort: u8,
    pub bits: u8,
    pub exif: bool,
    pub xmp: bool,
}

impl Default for JxlSettings {
    fn default() -> Self {
        Self {
            quality: 95,
            max_bytes: None,
            lossless: false,
            effort: 7,
            bits: 16,
            exif: true,
            xmp: true,
        }
    }
}

impl JxlSettings {
    pub fn normalized(self) -> Self {
        Self {
            quality: self.quality.clamp(1, 100),
            max_bytes: if self.lossless { None } else { self.max_bytes },
            effort: self.effort.clamp(1, 9),
            bits: if self.bits == 8 { 8 } else { 16 },
            ..self
        }
    }

    /// libjxl's JPEG-style scale. Lossy 100 remains explicitly lossy;
    /// the distinct lossless switch sets both distance zero and lossless.
    pub fn distance(self) -> f32 {
        if self.lossless {
            return 0.0;
        }
        // SAFETY: this pure function accepts any quality in 0..=100.
        unsafe { JxlEncoderDistanceFromQuality(self.quality.clamp(1, 100) as f32) }.max(0.01)
    }
}

struct Encoder {
    enc: *mut JxlEncoder,
    runner: *mut c_void,
}

impl Encoder {
    fn new() -> Result<Self> {
        // SAFETY: null selects libjxl's default memory manager.
        let enc = unsafe { JxlEncoderCreate(ptr::null()) };
        ensure!(!enc.is_null(), "allocating the JPEG XL encoder");
        let mut this = Self {
            enc,
            runner: ptr::null_mut(),
        };
        // Limit workers and their scratch memory on machines with many cores.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        tracing::info!("JPEG XL backend: native libjxl, workers={threads}");
        // SAFETY: the owned runner outlives the encoder and its work.
        this.runner = unsafe { JxlThreadParallelRunnerCreate(ptr::null(), threads) };
        ensure!(!this.runner.is_null(), "allocating JPEG XL worker threads");
        // SAFETY: both objects are live and owned by this guard.
        this.check(
            unsafe { JxlEncoderSetParallelRunner(enc, JxlThreadParallelRunner, this.runner) },
            "worker threads",
        )?;
        Ok(this)
    }

    fn check(&self, status: JxlEncoderStatus, operation: &str) -> Result<()> {
        if status != JxlEncoderStatus::Success {
            // SAFETY: the encoder remains live until this guard is dropped.
            let error = unsafe { JxlEncoderGetError(self.enc) };
            bail!("JPEG XL {operation}: {status:?} ({error:?})");
        }
        Ok(())
    }

    fn add_box(&self, kind: [u8; 4], bytes: &[u8]) -> Result<()> {
        let kind = JxlBoxType(kind.map(|c| c as std::ffi::c_char));
        // SAFETY: libjxl copies both the four-byte type and this valid payload.
        self.check(
            unsafe { JxlEncoderAddBox(self.enc, &kind, bytes.as_ptr(), bytes.len(), false.into()) },
            "metadata",
        )
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: each object was created by its matching constructor;
        // the encoder is destroyed before the runner it borrows.
        unsafe {
            JxlEncoderDestroy(self.enc);
            if !self.runner.is_null() {
                JxlThreadParallelRunnerDestroy(self.runner);
            }
        }
    }
}

/// A JPEG XL always describes its colors. With ICC off, the built-in
/// spaces use structured chromaticities and a transfer function, with
/// no ICC byte payload. An arbitrary file profile needs its ICC.
fn structured(space: &Output) -> Result<JxlColorEncoding> {
    let s = space
        .space()
        .context("JPEG XL with a custom output profile requires Embed profile")?;
    let rgb = s.rgb();
    let grey = s.is_grey();
    Ok(JxlColorEncoding {
        color_space: if grey {
            JxlColorSpace::Gray
        } else {
            JxlColorSpace::Rgb
        },
        white_point: JxlWhitePoint::Custom,
        white_point_xy: if grey {
            [0.3457, 0.3585]
        } else {
            [rgb.white.x, rgb.white.y]
        },
        primaries: JxlPrimaries::Custom,
        primaries_red_xy: [rgb.red.x, rgb.red.y],
        primaries_green_xy: [rgb.green.x, rgb.green.y],
        primaries_blue_xy: [rgb.blue.x, rgb.blue.y],
        transfer_function: if s.gamma().is_some() {
            JxlTransferFunction::Gamma
        } else {
            JxlTransferFunction::SRGB
        },
        // JPEG XL stores the inverse of the profile's decoding gamma.
        gamma: s.gamma().map_or(0.0, |g| 1.0 / g),
        rendering_intent: JxlRenderingIntent::Relative,
    })
}

/// DW4 experiment: XYB only for lossy standard sRGB RGB. Keep the
/// original encoding for lossless, grayscale, wider gamuts and custom ICC.
fn use_original_profile(settings: &JxlSettings, grey: bool, space: &Output, original: bool) -> bool {
    original || settings.lossless || grey || space.space() != Some(super::Space::Srgb)
}

/// Encode finished integer samples. GREYCARD_JXL_MODE=original restores DW3.
#[allow(clippy::too_many_arguments)]
pub(super) fn encode(
    pixels: &Pixels,
    width: u32,
    height: u32,
    grey: bool,
    settings: &JxlSettings,
    space: &Output,
    embed_profile: bool,
    exif: Option<&[u8]>,
    xmp: Option<&str>,
) -> Result<Vec<u8>> {
    let original = std::env::var("GREYCARD_JXL_MODE").is_ok_and(|v| v.eq_ignore_ascii_case("original"));
    let settings = settings.normalized();
    if let Some(limit) = settings.max_bytes {
        ensure!(limit > 0, "JPEG XL maximum file size must be positive");
        let outcome = max_size::search(u64::from(width) * u64::from(height), limit, |quality| {
            let trial = JxlSettings { quality, max_bytes: None, ..settings };
            let bytes = encode_with_mode(
                pixels, width, height, grey, &trial, space, embed_profile, exif, xmp, original,
            )?;
            tracing::info!(
                "JPEG XL size trial: Q{quality}, {} bytes, limit {limit}",
                bytes.len()
            );
            Ok::<_, anyhow::Error>(bytes)
        })?;
        let Some(selected) = outcome.best else {
            bail!(
                "JPEG XL maximum file size of {limit} bytes could not be reached ({} trials, smallest {} bytes); no file written",
                outcome.attempts,
                outcome.smallest.unwrap_or(0)
            );
        };
        ensure!(selected.bytes.len() as u64 <= limit, "JPEG XL size limit exceeded");
        tracing::info!(
            "JPEG XL size target: Q{}, {} bytes / {limit}, {} trials",
            selected.quality, selected.bytes.len(), outcome.attempts
        );
        return Ok(selected.bytes);
    }
    encode_with_mode(pixels, width, height, grey, &settings, space, embed_profile, exif, xmp, original)
}

#[allow(clippy::too_many_arguments)]
fn encode_with_mode(
    pixels: &Pixels,
    width: u32,
    height: u32,
    grey: bool,
    settings: &JxlSettings,
    space: &Output,
    embed_profile: bool,
    exif: Option<&[u8]>,
    xmp: Option<&str>,
    original: bool,
) -> Result<Vec<u8>> {
    let settings = settings.normalized();
    let original_profile = use_original_profile(&settings, grey, space, original);
    let channels = if grey { 1 } else { 3 };
    let (data, len, data_type, bits) = match pixels {
        Pixels::Eight(p) => (p.as_ptr().cast::<c_void>(), p.len(), JxlDataType::Uint8, 8),
        Pixels::Sixteen(p) => (
            p.as_ptr().cast::<c_void>(),
            p.len() * 2,
            JxlDataType::Uint16,
            16,
        ),
    };
    ensure!(
        width > 0 && height > 0,
        "JPEG XL dimensions must be nonzero"
    );
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels as usize))
        .and_then(|n| n.checked_mul(bits / 8))
        .context("JPEG XL dimensions overflow")?;
    ensure!(len == expected, "JPEG XL pixel buffer has the wrong length");
    ensure!(
        settings.bits as usize == bits,
        "JPEG XL sample depth differs from the rendered pixels"
    );
    let started = std::time::Instant::now();
    // Windows only. Keep the native backend for explicit Original mode
    // (including all lossless, grayscale and non-sRGB profiles). For
    // lossy sRGB, bundled FFmpeg uses XYB without ICC, or Original when
    // exact profile embedding is requested.
    #[cfg(windows)]
    if !original_profile
        && !std::env::var("GREYCARD_JXL_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("native"))
        && let Some(exe) = fast::bundled_ffmpeg()
    {
        match fast::encode(&exe, pixels, width, height, &settings, space, embed_profile, exif, xmp) {
            Ok(bytes) => {
                tracing::info!(
                    "JPEG XL encode: {width}x{height}, {bits} bits, quality {}, effort {}, lossless {}, mode {}, distance {:.4}, {} bytes, {:.3}s",
                    settings.quality, settings.effort, settings.lossless,
                    if embed_profile { "original" } else { "XYB" },
                    settings.distance(), bytes.len(), started.elapsed().as_secs_f64()
                );
                return Ok(bytes);
            }
            Err(e) => tracing::warn!("JPEG XL bundled FFmpeg rejected: {e:#}; using native libjxl"),
        }
    }
    // On Windows an explicit Embed profile request must also keep its
    // full ICC when FFmpeg is unavailable/rejected. Native libjxl's XYB
    // path may replace sRGB ICC with equivalent structured fields.
    // Leave the validated MX DW4 policies unchanged.
    #[cfg(windows)]
    let original_profile = original_profile || embed_profile;
    let encoder = Encoder::new()?;
    let enc = encoder.enc;
    // SAFETY: the C initializer initializes every used field; reserved bytes
    // start zeroed. All subsequent pointers refer to live local objects.
    unsafe {
        encoder.check(JxlEncoderUseContainer(enc, true.into()), "container")?;
        let mut basic = MaybeUninit::<JxlBasicInfo>::zeroed();
        JxlEncoderInitBasicInfo(basic.as_mut_ptr());
        let mut basic = basic.assume_init();
        basic.xsize = width;
        basic.ysize = height;
        basic.bits_per_sample = bits as u32;
        basic.num_color_channels = channels;
        // The original ICC still describes source colors, not internal XYB.
        basic.uses_original_profile = original_profile.into();
        encoder.check(JxlEncoderSetBasicInfo(enc, &basic), "image information")?;
        if embed_profile {
            let icc = space.icc()?;
            encoder.check(
                JxlEncoderSetICCProfile(enc, icc.as_ptr(), icc.len()),
                "ICC profile",
            )?;
        } else {
            encoder.check(
                JxlEncoderSetColorEncoding(enc, &structured(space)?),
                "color encoding",
            )?;
        }
        let frame = JxlEncoderFrameSettingsCreate(enc, ptr::null());
        ensure!(!frame.is_null(), "allocating JPEG XL frame settings");
        encoder.check(
            JxlEncoderFrameSettingsSetOption(
                frame,
                JxlEncoderFrameSettingId::Effort,
                settings.effort as i64,
            ),
            "effort",
        )?;
        // Grayscale stays a one-channel Modular image in lossy mode too.
        // This also avoids a VarDCT grayscale channel mismatch in jxl-oxide.
        if grey {
            encoder.check(
                JxlEncoderFrameSettingsSetOption(frame, JxlEncoderFrameSettingId::Modular, 1),
                "grayscale coding",
            )?;
        }
        encoder.check(
            JxlEncoderSetFrameLossless(frame, settings.lossless.into()),
            "lossless mode",
        )?;
        encoder.check(
            JxlEncoderSetFrameDistance(frame, settings.distance()),
            "quality",
        )?;
        let exif = exif.filter(|_| settings.exif);
        let xmp = xmp.filter(|_| settings.xmp);
        if exif.is_some() || xmp.is_some() {
            encoder.check(JxlEncoderUseBoxes(enc), "metadata boxes")?;
            if let Some(tiff) = exif {
                // ISO 18181: a four-byte big-endian offset, followed by TIFF.
                // Greycard's payload is already bare TIFF (no JPEG APP1 prefix).
                let mut payload = vec![0; 4];
                payload.extend_from_slice(tiff);
                encoder.add_box(*b"Exif", &payload)?;
            }
            if let Some(packet) = xmp {
                encoder.add_box(*b"xml ", packet.as_bytes())?;
            }
        }
        let format = JxlPixelFormat {
            num_channels: channels,
            data_type,
            endianness: JxlEndianness::Native,
            align: 0,
        };
        encoder.check(JxlEncoderAddImageFrame(frame, &format, data, len), "pixels")?;
        JxlEncoderCloseInput(enc);
        let mut bytes = vec![0u8; 64 * 1024];
        let mut used = 0;
        loop {
            let mut next = bytes.as_mut_ptr().add(used);
            let mut available = bytes.len() - used;
            let status = JxlEncoderProcessOutput(enc, &mut next, &mut available);
            used = bytes.len() - available;
            if status == JxlEncoderStatus::NeedMoreOutput {
                let size = bytes
                    .len()
                    .checked_mul(2)
                    .context("JPEG XL output is too large")?;
                bytes
                    .try_reserve(size - bytes.len())
                    .context("allocating JPEG XL output")?;
                bytes.resize(size, 0);
            } else {
                encoder.check(status, "encoding")?;
                bytes.truncate(used);
                tracing::info!(
                    "JPEG XL encode: {width}x{height}, {bits} bits, quality {}, effort {}, lossless {}, mode {}, distance {:.4}, {} bytes, {:.3}s",
                    settings.quality,
                    settings.effort,
                    settings.lossless,
                    if original_profile { "original" } else { "XYB" },
                    settings.distance(),
                    used,
                    started.elapsed().as_secs_f64()
                );
                return Ok(bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Metadata, Origin, Rendered, Settings, Space, write};
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn dw4_xyb_mode_is_limited_to_lossy_srgb() {
        let s = JxlSettings::default();
        let srgb: Output = Space::Srgb.into();
        assert!(!use_original_profile(&s, false, &srgb, false));
        assert!(use_original_profile(&s, false, &srgb, true));
        assert!(use_original_profile(&JxlSettings { lossless: true, ..s }, false, &srgb, false));
        assert!(use_original_profile(&s, true, &srgb, false));
        for space in [Space::AdobeRgb, Space::DisplayP3, Space::ProPhotoRgb, Space::Rec2020] {
            assert!(use_original_profile(&s, false, &space.into(), false));
        }
    }

    #[test]
    fn dw4_xyb_and_original_encode_same_rgb16_with_metadata() {
        greycard_core::picture::register_jxl();
        let (w, h) = (128u32, 96u32);
        let mut samples = Vec::new();
        for y in 0..h {
            for x in 0..w {
                samples.extend([
                    (5000 + x * 400) as u16,
                    (8000 + y * 450) as u16,
                    (12000 + (x + y) * 150) as u16,
                ]);
            }
        }
        let p = Pixels::Sixteen(samples.clone());
        let s = JxlSettings::default();
        let dir = super::super::grey_tests::scratch("dw4-xyb-ab");
        for original in [true, false] {
            let bytes = encode_with_mode(&p, w, h, false, &s, &Space::Srgb.into(), true, None, Some("DW4 XMP test"), original).unwrap();
            let img = jxl_oxide::JxlImage::read_with_defaults(std::io::Cursor::new(&bytes)).unwrap();
            assert_eq!(img.image_header().metadata.bit_depth.bits_per_sample(), 16);
            let mut decoder = image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format().unwrap().into_decoder().unwrap();
            assert_eq!(decoder.dimensions(), (w, h));
            assert!(decoder.icc_profile().unwrap().is_some());
            assert_eq!(decoder.xmp_metadata().unwrap().as_deref(), Some(b"DW4 XMP test".as_slice()));
            let back = image::DynamicImage::from_decoder(decoder).unwrap().to_rgb16();
            let mae = back.as_raw().iter().zip(&samples)
                .map(|(&a, &b)| f64::from(a.abs_diff(b))).sum::<f64>() / samples.len() as f64;
            // Broad sanity bound for the lossy color pipeline, not a quality ranking.
            assert!(mae < 3000.0, "original={original}: MAE {mae}");
            let path = dir.join(format!("mode-{original}.jxl"));
            std::fs::write(&path, &bytes).unwrap();
            let opened = greycard_core::picture::decode_picture_path(&path).unwrap();
            assert_eq!(opened.bits, 16);
            assert!(opened.image.data.iter().all(|v| v.is_finite()));
            println!("DW4 original={original}: {} bytes, MAE {mae}", bytes.len());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn dw9_maximum_size_real_encode_and_no_write_when_impossible() {
        use super::super::Format;
        greycard_core::picture::register_jxl();
        let (w, h) = (128u32, 96u32);
        let dir = super::super::grey_tests::scratch("dw9-jxl-max-size");
        for bits in [8u8, 16u8] {
            let count = (w * h * 3) as usize;
            let pixels = if bits == 8 {
                Pixels::Eight((0..count).map(|i| (i * 73 + i / 7) as u8).collect())
            } else {
                Pixels::Sixteen((0..count).map(|i| (i * 997 + i / 7) as u16).collect())
            };
            let rendered = Rendered { width: w, height: h, pixels, picture: None };
            let mut settings = Settings {
                format: Format::Jxl,
                jxl: JxlSettings { quality: 85, effort: 3, bits, ..Default::default() },
                ..Settings::default()
            };
            let origin = Origin::default();
            let path = dir.join(format!("limit-{bits}.jxl"));
            write(&rendered, &settings, &path, None, &origin).unwrap();
            let cap = std::fs::metadata(&path).unwrap().len();
            settings.jxl.max_bytes = Some(cap);
            write(&rendered, &settings, &path, None, &origin).unwrap();
            let accepted = std::fs::read(&path).unwrap();
            assert!(accepted.len() as u64 <= cap);
            let image = image::ImageReader::open(&path).unwrap().into_decoder().unwrap();
            assert_eq!(image.dimensions(), (w, h));
            settings.jxl.max_bytes = Some(1);
            assert!(write(&rendered, &settings, &path, None, &origin).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), accepted);
            let absent = dir.join(format!("impossible-{bits}.jxl"));
            assert!(write(&rendered, &settings, &absent, None, &origin).is_err());
            assert!(!absent.exists());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn quality_and_effort_are_independent_and_lossless_is_explicit() {
        let mut last = f32::INFINITY;
        for quality in 1..=100 {
            let settings = JxlSettings {
                quality,
                ..Default::default()
            };
            assert!(settings.distance() > 0.0 && settings.distance() <= last);
            last = settings.distance();
            assert_eq!(
                settings.distance(),
                JxlSettings {
                    effort: 1,
                    ..settings
                }
                .distance()
            );
            assert_eq!(
                JxlSettings {
                    lossless: true,
                    ..settings
                }
                .distance(),
                0.0
            );
        }
        assert_eq!(JxlSettings::default().quality, 95);
        assert_eq!(JxlSettings::default().bits, 16);
    }

    #[test]
    fn dw3_tiff_and_jxl_keep_baked_edits_and_icc_on_neutral_open() {
        use super::super::{Format, Sharpen, render};
        use crate::finish::Source;
        use greycard_core::image::WorkingImage;
        use greycard_edit::{Edit, NoStores};
        greycard_core::picture::register_jxl();
        let (w, h) = (48, 16);
        let mut image = WorkingImage::new(w, h);
        for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let t = (i % w) as f32 / (w - 1) as f32;
            *px = [0.08 + 0.2 * t, 0.1 + 0.15 * t, 0.12 + 0.1 * t];
        }
        let mut edited = Edit::default();
        edited.light.exposure = 0.7;
        edited.light.tone.contrast = 1.15;
        edited.color.saturation = 0.1;
        edited.output_sharpen.amount = 0.8;
        let dir = super::super::grey_tests::scratch("dw3-tiff-jxl-neutral");
        for space in [
            Space::Srgb,
            Space::AdobeRgb,
            Space::DisplayP3,
            Space::ProPhotoRgb,
            Space::Rec2020,
        ] {
            let settings = Settings {
                format: Format::Tiff,
                space: space.into(),
                sharpen: Sharpen::Off,
                jxl: JxlSettings {
                    lossless: true,
                    effort: 1,
                    bits: 16,
                    ..Default::default()
                },
                ..Settings::default()
            };
            let at = |edit: &Edit, source: Source| {
                render(
                    &image,
                    edit,
                    &NoStores,
                    (w as u32, h as u32),
                    &settings,
                    &Default::default(),
                    1.0,
                    None,
                    source,
                    None,
                    None,
                )
            };
            let baked = at(&edited, Source::SCENE);
            let plain = at(&Edit::default(), Source::SCENE);
            let Pixels::Sixteen(want) = &baked.pixels else {
                panic!("16-bit")
            };
            let Pixels::Sixteen(plain) = &plain.pixels else {
                panic!("16-bit")
            };
            assert_ne!(want, plain, "the RAW edits were actually rendered");
            let mut opened = Vec::new();
            for format in [Format::Tiff, Format::Jxl] {
                let settings = Settings {
                    format,
                    ..settings.clone()
                };
                let path = dir.join(format!("{}.{}", space.name(), format.extension()));
                write(&baked, &settings, &path, None, &Origin::default()).unwrap();
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                let expected_icc = space.icc().unwrap();
                if format == Format::Tiff {
                    // The image crate may omit a small TIFF's large
                    // ICC tag. Greycard reads that tag separately.
                    let bytes = std::fs::read(&path).unwrap();
                    assert!(bytes.windows(expected_icc.len()).any(|p| p == expected_icc));
                } else {
                    assert_eq!(decoder.icc_profile().unwrap(), Some(expected_icc));
                }
                let raw = image::DynamicImage::from_decoder(decoder)
                    .unwrap()
                    .to_rgb16();
                assert_eq!(
                    raw.as_raw(),
                    want,
                    "both formats keep the same edited 16-bit samples"
                );
                opened.push(greycard_core::picture::decode_picture_path(&path).unwrap());
            }
            assert_eq!(
                opened[0].image.data,
                opened[1].image.data,
                "{}: TIFF/JXL decode to the same colors through ICC",
                space.name()
            );
            assert_eq!(
                opened[0].space, opened[1].space,
                "both imports read their ICC"
            );
            let shown = |edit: &Edit| {
                let result = render(
                    &opened[0].image,
                    edit,
                    &NoStores,
                    (w as u32, h as u32),
                    &settings,
                    &Default::default(),
                    1.0,
                    None,
                    Source::Display,
                    None,
                    None,
                );
                let Pixels::Sixteen(samples) = result.pixels else {
                    panic!("16-bit")
                };
                samples
            };
            assert_eq!(
                shown(&Edit::for_picture_neutral()),
                shown(&Edit::for_picture()),
                "the neutral start preserves the already processed image's appearance"
            );
            // Opening uses the actual exported pixels. An untouched
            // picture gets no RAW exposure or scene tone curve again.
            assert_eq!(Source::Display.baseline(&Edit::for_picture().light), 0.0);
            assert!(!Edit::for_picture().sharpen.enabled);
            assert!(!Edit::for_picture().lens.wants_profile());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn lossless_roundtrips_all_integer_samples_in_rgb_and_grey() {
        greycard_core::picture::register_jxl();
        let (w, h) = (256, 2);
        for grey in [false, true] {
            for bits in [8, 16] {
                for effort in [1, 5, 7, 9] {
                    let n = w * h * if grey { 1 } else { 3 };
                    let pixels = if bits == 8 {
                        Pixels::Eight((0..n).map(|i| (i * 73) as u8).collect())
                    } else {
                        Pixels::Sixteen((0..n).map(|i| (i * 997 + i / 7) as u16).collect())
                    };
                    let settings = JxlSettings {
                        bits,
                        effort,
                        lossless: true,
                        ..Default::default()
                    };
                    let space: Output = if grey {
                        Space::GreyGamma22
                    } else {
                        Space::ProPhotoRgb
                    }
                    .into();
                    let bytes = encode(
                        &pixels, w as u32, h as u32, grey, &settings, &space, true, None, None,
                    )
                    .unwrap();
                    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .unwrap();
                    let mut decoder = reader.into_decoder().unwrap();
                    assert_eq!(decoder.dimensions(), (w as u32, h as u32));
                    assert_eq!(decoder.icc_profile().unwrap(), Some(space.icc().unwrap()));
                    let back = image::DynamicImage::from_decoder(decoder).unwrap();
                    match &pixels {
                        Pixels::Eight(p) => assert_eq!(back.as_bytes(), p),
                        Pixels::Sixteen(p) if grey => {
                            assert_eq!(back.as_luma16().unwrap().as_raw(), p)
                        }
                        Pixels::Sixteen(p) => assert_eq!(back.as_rgb16().unwrap().as_raw(), p),
                    }
                }
            }
        }
    }

    #[test]
    fn metadata_toggles_and_policies_and_unicode_paths() {
        let dir = std::env::temp_dir().join(format!("greycard-dw-jxl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = greycard_core::decode::RawMetadata {
            make: "Panasonic".into(),
            model: "S5D".into(),
            exif: Default::default(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let rendered = Rendered {
            width: 8,
            height: 8,
            pixels: Pixels::Sixteen(vec![12345; 8 * 8 * 3]),
            picture: None,
        };
        let origin = Origin {
            edit: Some("DW edit recipe".into()),
            source_name: Some("źródło.RW2".into()),
            ..Default::default()
        };
        for policy in [Metadata::All, Metadata::NoEdit, Metadata::None] {
            for exif in [false, true] {
                for xmp in [false, true] {
                    let settings = Settings {
                        format: super::super::Format::Jxl,
                        metadata: policy,
                        jxl: JxlSettings {
                            lossless: true,
                            exif,
                            xmp,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let path = dir.join("Żółć_zdjęcie.jxl");
                    write(&rendered, &settings, &path, Some(&source), &origin).unwrap();
                    let mut decoder = image::ImageReader::open(&path)
                        .unwrap()
                        .into_decoder()
                        .unwrap();
                    let tags = decoder.exif_metadata().unwrap();
                    let packet = decoder.xmp_metadata().unwrap();
                    assert_eq!(tags.is_some(), exif && policy != Metadata::None);
                    assert_eq!(packet.is_some(), xmp && policy != Metadata::None);
                    if let Some(packet) = packet {
                        let text = String::from_utf8(packet).unwrap();
                        assert!(text.contains("źródło.RW2"));
                        assert_eq!(text.contains("DW edit recipe"), policy == Metadata::All);
                    }
                    if let Some(out) = std::env::var_os("GREYCARD_JXL_TEST_OUTPUT") {
                        let out = std::path::PathBuf::from(out);
                        std::fs::create_dir_all(&out).unwrap();
                        std::fs::copy(
                            &path,
                            out.join(format!("{:?}-exif{exif}-xmp{xmp}.jxl", policy)),
                        )
                        .unwrap();
                    }
                }
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn no_icc_uses_structured_colors_and_rejects_wrong_buffers() {
        greycard_core::picture::register_jxl();
        for space in Space::ALL.into_iter().chain(Space::GREY) {
            let grey = space.is_grey();
            let p = Pixels::Sixteen(vec![31001; 8 * 8 * if grey { 1 } else { 3 }]);
            let bytes = encode(
                &p,
                8,
                8,
                grey,
                &JxlSettings {
                    lossless: true,
                    ..Default::default()
                },
                &space.into(),
                false,
                None,
                None,
            )
            .unwrap();
            let img =
                jxl_oxide::JxlImage::read_with_defaults(std::io::Cursor::new(&bytes)).unwrap();
            assert!(img.original_icc().is_none());
            let decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(decoder.dimensions(), (8, 8));
            let back = image::DynamicImage::from_decoder(decoder).unwrap();
            if grey {
                assert!(
                    back.as_luma16()
                        .unwrap()
                        .as_raw()
                        .iter()
                        .all(|v| *v == 31001)
                );
            } else {
                assert!(
                    back.as_rgb16()
                        .unwrap()
                        .as_raw()
                        .iter()
                        .all(|v| *v == 31001)
                );
            }
        }
        assert!(
            encode(
                &Pixels::Eight(vec![0; 5]),
                8,
                8,
                false,
                &JxlSettings::default(),
                &Space::Srgb.into(),
                true,
                None,
                None
            )
            .is_err()
        );
    }
}

//! JPEG XL through Jixel (pure Rust); no libjxl or external FFmpeg backend.
//! Keep the DW9 encoder interface and complete-file size search unchanged.
use super::{Output, Pixels, Space};
mod max_size;
use anyhow::{Context, Result, anyhow, bail, ensure};
use jixel::{
    CodingTransform, ColorEncoding, EncodeConfig, Primaries, Speed, encode_image,
    encode_image_16bit, encode_image_gray, encode_image_gray_16bit,
};
use serde::{Deserialize, Serialize};
use std::panic::{AssertUnwindSafe, catch_unwind};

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

    /// Jixel's JPEG-style scale. Lossy 100 remains explicitly lossy;
    /// the distinct lossless switch sets both distance zero and lossless.
    pub fn distance(self) -> f32 {
        if self.lossless {
            return 0.0;
        }
        jixel::distance_from_quality(f32::from(self.quality.clamp(1, 100))).max(0.01)
    }
}

/// DW4 experiment: XYB only for lossy standard sRGB RGB. Keep the
/// original encoding for lossless, grayscale, wider gamuts and custom ICC.
fn use_original_profile(
    settings: &JxlSettings,
    grey: bool,
    space: &Output,
    original: bool,
) -> bool {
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
    let original =
        std::env::var("GREYCARD_JXL_MODE").is_ok_and(|v| v.eq_ignore_ascii_case("original"));
    let settings = settings.normalized();
    if let Some(limit) = settings.max_bytes {
        ensure!(limit > 0, "JPEG XL maximum file size must be positive");
        let outcome = max_size::search(u64::from(width) * u64::from(height), limit, |quality| {
            let trial = JxlSettings {
                quality,
                max_bytes: None,
                ..settings
            };
            let bytes = encode_with_mode(
                pixels,
                width,
                height,
                grey,
                &trial,
                space,
                embed_profile,
                exif,
                xmp,
                original,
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
        ensure!(
            selected.bytes.len() as u64 <= limit,
            "JPEG XL size limit exceeded"
        );
        tracing::info!(
            "JPEG XL size target: Q{}, {} bytes / {limit}, {} trials",
            selected.quality,
            selected.bytes.len(),
            outcome.attempts
        );
        return Ok(selected.bytes);
    }
    encode_with_mode(
        pixels,
        width,
        height,
        grey,
        &settings,
        space,
        embed_profile,
        exif,
        xmp,
        original,
    )
}

/// Jixel can name these spaces without an ICC. Gamma and custom profiles
/// need the real ICC rather than being incorrectly labelled as sRGB.
fn named(space: &Output) -> Option<ColorEncoding> {
    match space.space()? {
        Space::Srgb => Some(ColorEncoding::srgb()),
        Space::DisplayP3 => Some(ColorEncoding::display_p3()),
        Space::Rec2020 => Some(ColorEncoding {
            primaries: Primaries::Bt2020,
            ..ColorEncoding::srgb()
        }),
        _ => None,
    }
}

/// The nine DW effort values now select Jixel's real speed tiers. Keep
/// the default and lossless exports at Fast; higher effort is opt-in.
fn speed(settings: &JxlSettings) -> Speed {
    if settings.lossless {
        // DW8/DW9 deliberately optimized lossless exports; the existing
        // effort control is not exposed for lossless. Do not select slow trees.
        return Speed::Fast;
    }
    match settings.effort {
        1..=2 => Speed::UltraFast,
        3..=4 => Speed::Fastest,
        5..=7 => Speed::Fast,
        8 => Speed::Medium,
        _ => Speed::MediumSlow,
    }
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
    ensure!(
        width > 0 && height > 0,
        "JPEG XL dimensions must be nonzero"
    );
    let (w, h) = (width as usize, height as usize);
    let expected = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(if grey { 1 } else { 3 }))
        .context("JPEG XL dimensions overflow")?;
    let (len, bits) = match pixels {
        Pixels::Eight(p) => (p.len(), 8),
        Pixels::Sixteen(p) => (p.len(), 16),
    };
    ensure!(len == expected, "JPEG XL pixel buffer has the wrong length");
    ensure!(
        settings.bits == bits,
        "JPEG XL sample depth differs from the rendered pixels"
    );
    let started = std::time::Instant::now();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let mut config = EncodeConfig::default()
        .with_speed(speed(&settings))
        .with_num_threads(workers)
        .with_lossless(settings.lossless);
    if !settings.lossless {
        config = config.with_distance(settings.distance());
    }
    let color = named(space);
    if let Some(color) = color {
        config = config.with_color_encoding(color);
    }
    if color.is_none() && !embed_profile {
        ensure!(
            space.space().is_some(),
            "JPEG XL with a custom output profile requires Embed profile"
        );
        tracing::info!("JPEG XL: preserving the required ICC for a space Jixel cannot name");
    }
    let keep_icc = embed_profile || color.is_none();
    if keep_icc {
        config = config.with_icc_profile(space.icc()?);
    }
    let original_profile = use_original_profile(&settings, grey, space, original) || keep_icc;
    if original_profile {
        config = config.with_coding_transform(CodingTransform::YCbCr);
    }
    // Avoid multi-frame/experimental layers to retain compatibility with
    // older readers and keep the DW5 thumbnail fallback dependable.
    config = config
        .with_crop_frames(false)
        .with_ink_layer(false)
        .with_vector_layers(false)
        .with_function_fields(false)
        .with_patches(false);
    if let Some(exif) = exif.filter(|_| settings.exif) {
        config = config.with_exif(exif.to_vec());
    }
    if let Some(xmp) = xmp.filter(|_| settings.xmp) {
        config = config.with_xmp(xmp.as_bytes().to_vec());
    }
    tracing::info!("JPEG XL backend: Rust Jixel, workers={workers}");
    let bytes = catch_unwind(AssertUnwindSafe(|| match (pixels, grey) {
        (Pixels::Eight(p), false) => encode_image(p, w, h, &config),
        (Pixels::Eight(p), true) => encode_image_gray(p, w, h, &config),
        (Pixels::Sixteen(p), false) => encode_image_16bit(p, w, h, &config),
        (Pixels::Sixteen(p), true) => encode_image_gray_16bit(p, w, h, &config),
    }))
    .map_err(|_| anyhow!("the JPEG XL encoder panicked"))?
    .map_err(|e| anyhow!("JPEG XL encoder: {e:?}"))?;
    tracing::info!(
        "JPEG XL encode: {width}x{height}, {bits} bits input, quality {}, effort {}, lossless {}, mode {}, distance {:.4}, {} bytes, {:.3}s",
        settings.quality,
        settings.effort,
        settings.lossless,
        if original_profile { "original" } else { "XYB" },
        settings.distance(),
        bytes.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(bytes)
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
        assert!(use_original_profile(
            &JxlSettings {
                lossless: true,
                ..s
            },
            false,
            &srgb,
            false
        ));
        assert!(use_original_profile(&s, true, &srgb, false));
        for space in [
            Space::AdobeRgb,
            Space::DisplayP3,
            Space::ProPhotoRgb,
            Space::Rec2020,
        ] {
            assert!(use_original_profile(&s, false, &space.into(), false));
        }
    }

    #[test]
    fn dw10_xyb_and_original_encode_rgb16_with_metadata() {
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
            let bytes = encode_with_mode(
                &p,
                w,
                h,
                false,
                &s,
                &Space::Srgb.into(),
                original,
                None,
                Some("DW4 XMP test"),
                original,
            )
            .unwrap();
            let img =
                jxl_oxide::JxlImage::read_with_defaults(std::io::Cursor::new(&bytes)).unwrap();
            assert_eq!(img.image_header().metadata.bit_depth.bits_per_sample(), 16);
            let mut decoder = image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(decoder.dimensions(), (w, h));
            assert!(decoder.icc_profile().unwrap().is_some());
            assert_eq!(
                decoder.xmp_metadata().unwrap().as_deref(),
                Some(b"DW4 XMP test".as_slice())
            );
            let back = image::DynamicImage::from_decoder(decoder)
                .unwrap()
                .to_rgb16();
            let mae = back
                .as_raw()
                .iter()
                .zip(&samples)
                .map(|(&a, &b)| f64::from(a.abs_diff(b)))
                .sum::<f64>()
                / samples.len() as f64;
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
    fn dw10_lossy_8_and_16_bit_and_original_icc() {
        greycard_core::picture::register_jxl();
        let (w, h) = (128u32, 96u32);
        for bits in [8u8, 16] {
            for embed in [false, true] {
                let pixels = if bits == 8 {
                    Pixels::Eight((0..w * h * 3).map(|i| (i * 13 + i / 17) as u8).collect())
                } else {
                    Pixels::Sixteen((0..w * h * 3).map(|i| (i * 173 + i / 7) as u16).collect())
                };
                let settings = JxlSettings {
                    quality: 95,
                    bits,
                    ..Default::default()
                };
                let out = encode(
                    &pixels,
                    w,
                    h,
                    false,
                    &settings,
                    &Space::Srgb.into(),
                    embed,
                    None,
                    None,
                )
                .unwrap();
                let raw =
                    jxl_oxide::JxlImage::read_with_defaults(std::io::Cursor::new(&out)).unwrap();
                assert_eq!(
                    raw.image_header().metadata.bit_depth.bits_per_sample(),
                    u32::from(bits)
                );
                assert_eq!(
                    raw.original_icc(),
                    embed.then(|| Space::Srgb.icc().unwrap()).as_deref()
                );
                let decoded = image::ImageReader::new(std::io::Cursor::new(&out))
                    .with_guessed_format()
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                assert_eq!(decoded.dimensions(), (w, h));
                assert_eq!(
                    decoded.color_type(),
                    if bits == 8 {
                        image::ColorType::Rgb8
                    } else {
                        image::ColorType::Rgb16
                    }
                );
                assert!(image::DynamicImage::from_decoder(decoded).is_ok());
            }
        }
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
            let rendered = Rendered {
                width: w,
                height: h,
                pixels,
                picture: None,
            };
            let mut settings = Settings {
                format: Format::Jxl,
                jxl: JxlSettings {
                    quality: 85,
                    effort: 3,
                    bits,
                    ..Default::default()
                },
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
            let image = image::ImageReader::open(&path)
                .unwrap()
                .into_decoder()
                .unwrap();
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
    fn dw10_quality_and_effort_are_independent_and_lossless_is_explicit() {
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
    fn dw10_tiff_and_jxl_keep_baked_edits_and_icc_on_neutral_open() {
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
    fn dw10_lossless_roundtrips_all_integer_samples_in_rgb_and_grey() {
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

    /// Generated, not a private photo. CI also opens it through the editor
    /// and prepares a large thumbnail (the previous 96 MP regression).
    #[test]
    #[ignore = "96 MP fixture; run explicitly in CI"]
    fn dw10_generate_large_jxl() {
        let path = std::path::PathBuf::from(
            std::env::var_os("GREYCARD_DW_LARGE_JXL").expect("fixture path"),
        );
        let (w, h) = (12000u32, 8000u32);
        let mut p = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                p.extend([
                    (x * 5 + y * 3) as u16,
                    (x * 3 + y * 7) as u16,
                    (x * 7 + y * 5) as u16,
                ]);
            }
        }
        let settings = JxlSettings {
            lossless: true,
            bits: 16,
            ..Default::default()
        };
        let bytes = encode(
            &Pixels::Sixteen(p),
            w,
            h,
            false,
            &settings,
            &Space::Srgb.into(),
            true,
            None,
            None,
        )
        .unwrap();
        std::fs::write(&path, bytes).unwrap();
        println!(
            "DW10 generated 96 MP JPEG XL: {} bytes",
            std::fs::metadata(path).unwrap().len()
        );
    }

    #[test]
    fn dw10_metadata_toggles_and_policies_and_unicode_paths() {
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
    fn dw10_named_colors_and_required_icc_and_wrong_buffers() {
        greycard_core::picture::register_jxl();
        for space in Space::ALL.into_iter().chain(Space::GREY) {
            let grey = space.is_grey();
            // Do not use equal RGB channels: Jixel intentionally reduces
            // a neutral RGB-only lossless file to one channel when possible.
            let p = Pixels::Sixteen(if grey {
                vec![31001; 8 * 8]
            } else {
                [31001, 31002, 31003].repeat(8 * 8)
            });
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
            if named(&space.into()).is_some() {
                assert!(img.original_icc().is_none());
            } else {
                assert_eq!(img.original_icc(), Some(space.icc().unwrap().as_slice()));
            }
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
                        .chunks_exact(3)
                        .all(|p| p == [31001, 31002, 31003])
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

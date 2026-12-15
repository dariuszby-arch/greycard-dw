//! DW5: the Windows package carries its own FFmpeg executable. Feed the
//! already-rendered samples, never reread/redevelop the source. Restrict
//! this optional route to lossy standard sRGB. XYB is used without an
//! embedded ICC; Original preserves exact ICC bytes when requested. The
//! native encoder remains the reference/fallback for other formats.
use super::{JxlSettings, Output, Pixels};
use anyhow::{Context, Result, bail, ensure};
use jxl_oxide::{AllocTracker, InitializeResult, JxlImage};
use std::borrow::Cow;
use std::io::Write;
#[cfg(test)]
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SIGNATURE: &[u8; 12] = b"\0\0\0\x0cJXL \r\n\x87\n";
const FTYP: &[u8; 20] = b"\0\0\0\x14ftypjxl \0\0\0\0jxl ";

#[cfg(windows)]
pub(super) fn bundled_ffmpeg() -> Option<PathBuf> {
    // Deliberately no search of PATH, current working directory or user
    // supplied location. The portable package installs these two files.
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join("dw-ffmpeg").join("ffmpeg.exe");
    path.is_file().then_some(path)
}

fn raw_bytes(pixels: &Pixels) -> Cow<'_, [u8]> {
    match pixels {
        Pixels::Eight(p) => Cow::Borrowed(p),
        Pixels::Sixteen(p) if cfg!(target_endian = "little") => {
            // SAFETY: u16 samples are initialized, u8 has alignment 1,
            // and the borrowed slice covers exactly the same allocation.
            Cow::Borrowed(unsafe { std::slice::from_raw_parts(p.as_ptr().cast::<u8>(), p.len() * 2) })
        }
        Pixels::Sixteen(p) => Cow::Owned(p.iter().flat_map(|v| v.to_le_bytes()).collect()),
    }
}

fn tiff_with_icc(path: &Path, pixels: &Pixels, width: u32, height: u32, icc: &[u8]) -> Result<()> {
    use greycard_core::exif::{self, Tags};
    // TIFF directories can reside after the pixel strips. FFmpeg's
    // tiff_pipe demuxer on Windows rejected this nonseekable input.
    // Write to a private temp directory, close before the child opens it,
    // and let its RAII guard remove it on every exit (including errors).
    let mut file = std::fs::File::create(path).context("creating seekable ICC TIFF")?;
    match pixels {
        Pixels::Eight(p) => exif::write_rgb8_tiff_tagged(
            &mut file, width, height, p, Some(icc), Tags::Nothing,
        )?,
        Pixels::Sixteen(p) => exif::write_rgb16_tiff_tagged(
            &mut file, width, height, p, Some(icc), Tags::Nothing,
        )?,
    }
    file.flush()?;
    Ok(())
}

fn write_box(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) -> Result<()> {
    let n = payload.len().checked_add(8).context("JXL box size overflow")?;
    if let Ok(n) = u32::try_from(n) {
        out.extend_from_slice(&n.to_be_bytes());
        out.extend_from_slice(kind);
    } else {
        let n = u64::try_from(payload.len())?.checked_add(16).context("JXL extended box size overflow")?;
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(&n.to_be_bytes());
    }
    out.extend_from_slice(payload);
    Ok(())
}

/// Write the metadata *before* the codestream. This is accepted by
/// older FFmpeg demuxers as well as libjxl/jxl-oxide; some image2
/// demuxers interpret boxes after the codestream as a new packet.
fn put_metadata(out: &mut Vec<u8>, exif: Option<&[u8]>, xmp: Option<&str>) -> Result<()> {
    if let Some(tiff) = exif {
        let mut payload = vec![0u8; 4];
        payload.extend_from_slice(tiff);
        write_box(out, b"Exif", &payload)?;
    }
    if let Some(packet) = xmp {
        write_box(out, b"xml ", packet.as_bytes())?;
    }
    Ok(())
}

/// The FFmpeg encoder normally returns a bare codestream. Build the
/// standard JXL container and add our own EXIF/XMP, with exactly the
/// same payloads and flags as libjxl. If an encoder returns a container,
/// retain its non-metadata boxes and normalize any to-end size first.
fn with_metadata(bytes: Vec<u8>, exif: Option<&[u8]>, xmp: Option<&str>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    if bytes.starts_with(&[0xff, 0x0a]) {
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(FTYP);
        put_metadata(&mut out, exif, xmp)?;
        write_box(&mut out, b"jxlc", &bytes)?;
    } else if bytes.starts_with(SIGNATURE) {
        out.extend_from_slice(SIGNATURE);
        let mut pos = SIGNATURE.len();
        let mut codestream = false;
        while pos < bytes.len() {
            let rest = &bytes[pos..];
            ensure!(rest.len() >= 8, "truncated JXL box");
            let size = u32::from_be_bytes(rest[..4].try_into().unwrap());
            let kind: &[u8; 4] = rest[4..8].try_into().unwrap();
            let (n, header) = match size {
                0 => (rest.len(), 8),
                1 => {
                    ensure!(rest.len() >= 16, "truncated extended JXL box");
                    (usize::try_from(u64::from_be_bytes(rest[8..16].try_into().unwrap()))?, 16)
                }
                n => (n as usize, 8),
            };
            ensure!(n >= header && n <= rest.len(), "invalid JXL box size");
            if !codestream && (kind == b"jxlc" || kind == b"jxlp") {
                put_metadata(&mut out, exif, xmp)?;
                codestream = true;
            }
            // The input contains no EXIF/XMP, but always impose our
            // explicit metadata policy even if a future FFmpeg adds one.
            if kind != b"Exif" && kind != b"xml " && kind != b"brob" {
                if size == 0 {
                    write_box(&mut out, kind, &rest[header..n])?;
                } else {
                    out.extend_from_slice(&rest[..n]);
                }
            }
            pos += n;
        }
        ensure!(codestream, "JXL container has no codestream");
    } else {
        bail!("FFmpeg did not produce JPEG XL");
    }
    Ok(out)
}

fn header(bytes: &[u8]) -> Result<JxlImage> {
    // Validate the small header without decoding the exported photograph.
    let mut pending = JxlImage::builder()
        .alloc_tracker(AllocTracker::with_limit(64 * 1024 * 1024))
        .build_uninit();
    let mut rest = bytes;
    let mut window = 4096usize;
    loop {
        ensure!(!rest.is_empty() && bytes.len() - rest.len() <= 64 * 1024 * 1024
            && window <= 64 * 1024 * 1024, "invalid JPEG XL header");
        let used = pending.feed_bytes(&rest[..window.min(rest.len())])
            .map_err(|e| anyhow::anyhow!("JPEG XL header: {e}"))?;
        rest = rest.get(used..).context("invalid JPEG XL offset")?;
        match pending.try_init().map_err(|e| anyhow::anyhow!("JPEG XL header: {e}"))? {
            InitializeResult::Initialized(img) => return Ok(img),
            InitializeResult::NeedMoreData(next) => pending = next,
        }
        if used == 0 {
            ensure!(window < rest.len(), "truncated JPEG XL header");
            window = window.saturating_mul(2);
        } else {
            window = 4096;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn encode(
    exe: &Path,
    pixels: &Pixels,
    width: u32,
    height: u32,
    settings: &JxlSettings,
    space: &Output,
    embed_profile: bool,
    exif: Option<&[u8]>,
    xmp: Option<&str>,
) -> Result<Vec<u8>> {
    let settings = settings.normalized();
    ensure!(!settings.lossless && space.space() == Some(super::super::Space::Srgb),
        "fast JPEG XL backend requires lossy sRGB RGB");
    let (fmt, bits, len) = match pixels {
        Pixels::Eight(p) => ("rgb24", 8u8, p.len()),
        Pixels::Sixteen(p) => ("rgb48le", 16u8, p.len()),
    };
    let expected = (width as usize).checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3)).context("JXL dimensions overflow")?;
    ensure!(width > 0 && height > 0 && len == expected && bits == settings.bits,
        "invalid RGB samples for fast JPEG XL");
    // libjxl deliberately canonicalizes recognizable ICC profiles to
    // structured color fields in XYB mode (DecideIfWantICC). Exact ICC
    // embedding is therefore an Original-mode encode. The no-profile
    // sRGB route retains XYB and never stages a file.
    let icc = if embed_profile { Some(space.icc()?) } else { None };
    let temp_dir = if embed_profile {
        Some(tempfile::Builder::new().prefix("greycard-jxl-").tempdir()
            .context("creating private ICC staging directory")?)
    } else {
        None
    };
    let tiff = temp_dir.as_ref().map(|dir| dir.path().join("rendered.tif"));
    if let (Some(path), Some(profile)) = (&tiff, &icc) {
        tiff_with_icc(path, pixels, width, height, profile)?;
    }
    let xyb = if embed_profile { "0" } else { "1" };
    let dims = format!("{width}x{height}");
    let distance = settings.distance().to_string();
    let effort = settings.effort.to_string();
    // Match the proven FFmpeg Auto path for typical images; constrain
    // very large images to keep its worker scratch memory manageable.
    let threads = if u64::from(width) * u64::from(height) > 32_000_000 { "8" } else { "0" };
    let mut command = Command::new(exe);
    command.args(["-hide_banner", "-nostdin", "-v", "error"]);
    if let Some(path) = &tiff {
        command.arg("-i").arg(path);
    } else {
        command.args(["-f", "rawvideo", "-pixel_format", fmt, "-video_size", &dims,
            "-color_primaries", "bt709", "-color_trc", "iec61966-2-1", "-colorspace", "rgb",
            "-i", "pipe:0"]);
    }
    command.args(["-map", "0:v:0", "-frames:v", "1", "-an", "-sn", "-dn",
        "-pix_fmt", fmt, "-color_primaries", "bt709", "-color_trc", "iec61966-2-1",
        "-colorspace", "rgb", "-c:v", "libjxl", "-distance", &distance, "-effort", &effort,
        "-xyb", xyb, "-threads", threads, "-f", "image2pipe", "pipe:1"])
        .stdin(if tiff.is_some() { Stdio::null() } else { Stdio::piped() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().context("starting bundled FFmpeg")?;
    let result = if tiff.is_some() {
        // Seekable file input: only the output/error pipes need draining.
        child.wait_with_output().context("waiting for FFmpeg")?
    } else {
        let mut input = child.stdin.take().context("FFmpeg input pipe")?;
        let data = raw_bytes(pixels);
        // Feed and drain concurrently; child stdin closes when the writer
        // returns. No shell, user source reads or pipe deadlock.
        std::thread::scope(|s| -> Result<std::process::Output> {
            let writer = s.spawn(move || input.write_all(&data));
            let output = child.wait_with_output().context("waiting for FFmpeg")?;
            let wrote = writer.join().map_err(|_| anyhow::anyhow!("FFmpeg writer panicked"))?;
            ensure!(output.status.success(), "FFmpeg JPEG XL: {}", String::from_utf8_lossy(&output.stderr));
            wrote.context("feeding FFmpeg")?;
            Ok(output)
        })?
    };
    ensure!(result.status.success(), "FFmpeg JPEG XL: {}", String::from_utf8_lossy(&result.stderr));
    let bytes = with_metadata(result.stdout,
        exif.filter(|_| settings.exif), xmp.filter(|_| settings.xmp))?;
    let img = header(&bytes)?;
    let meta = &img.image_header().metadata;
    ensure!((img.width(), img.height()) == (width,height)
        && meta.bit_depth.bits_per_sample() == u32::from(bits)
        && meta.xyb_encoded == !embed_profile,
        "FFmpeg changed JPEG XL dimensions, bit depth or color encoding mode");
    if let Some(profile) = &icc {
        ensure!(img.original_icc() == Some(profile.as_slice()), "FFmpeg did not preserve the exact ICC profile");
    } else {
        ensure!(img.original_icc().is_none() && meta.colour_encoding.is_srgb(),
            "FFmpeg changed the requested non-embedded sRGB color description");
    }
    tracing::info!("JPEG XL backend: bundled FFmpeg, threads={threads}, ICC={embed_profile}, XYB={}", !embed_profile);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageDecoder;

    #[test]
    fn dw5_jxl_container_wraps_metadata_and_extended_sizes() {
        let raw = vec![0xff,0x0a,1,2,3];
        let exif = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
        let boxed = with_metadata(raw, Some(exif), Some("DW5")).unwrap();
        assert!(boxed.starts_with(SIGNATURE));
        assert!(boxed.windows(4).any(|p| p == b"jxlc"));
        assert!(boxed.windows(exif.len()).any(|p| p == exif));
        assert!(boxed.windows(3).any(|p| p == b"DW5"));
        let at = |kind: &[u8; 4]| boxed.windows(4).position(|b| b == kind).unwrap();
        assert!(at(b"Exif") < at(b"jxlc") && at(b"xml ") < at(b"jxlc"));
        let clean = with_metadata(boxed, None, None).unwrap();
        assert!(!clean.windows(4).any(|p| p == b"Exif" || p == b"xml "));
        let mut to_end = SIGNATURE.to_vec();
        to_end.extend_from_slice(FTYP);
        to_end.extend_from_slice(b"\0\0\0\0jxlc\xff\x0a");
        let b = with_metadata(to_end, None, Some("again")).unwrap();
        assert!(b.windows(5).any(|p| p == b"again"));
        assert!(with_metadata(b"not jxl".to_vec(), None, None).is_err());
    }

    #[test]
    fn dw5_jxl_fast_backend_rgb16_and_metadata() {
        let Some(exe) = std::env::var_os("GREYCARD_DW_TEST_FFMPEG") else {
            eprintln!("no pinned FFmpeg for this test");
            return;
        };
        greycard_core::picture::register_jxl();
        let (w,h) = (320u32,200u32);
        let samples: Vec<u16> = (0..w*h).flat_map(|i| {
            let x=i%w; let y=i/w;
            [(x*170) as u16,(y*250) as u16,((x+y)*100) as u16]
        }).collect();
        let p=Pixels::Sixteen(samples.clone());
        let space: Output=super::super::super::Space::Srgb.into();
        let settings=JxlSettings::default();
        // An empty but valid TIFF directory; EXIF and XMP must survive
        // independently of the codec backend's own metadata handling.
        let exif=b"II*\0\x08\0\0\0\0\0\0\0\0\0";
        for embed in [false,true] {
            // Do not let the native fallback mask a broken packaged
            // encoder in CI. Both modes must really work independently.
            let fast=encode(Path::new(&exe), &p,w,h,&settings,&space,embed,Some(exif),Some("DW5 fast XMP"))
                .unwrap_or_else(|e| panic!("bundled FFmpeg ICC={embed}: {e:#}"));
            {
                let dir = super::super::super::grey_tests::scratch("dw5-fast-ffmpeg-compatibility");
                let path = dir.join("fast-with-metadata.jxl");
                std::fs::write(&path,&fast).unwrap();
                let out = Command::new(Path::new(&exe))
                    .args(["-hide_banner","-nostdin","-v","error","-xerror","-i"])
                    .arg(&path).args(["-frames:v","1","-f","null","-"])
                    .output().unwrap();
                assert!(out.status.success(),"independent FFmpeg decode: {}",String::from_utf8_lossy(&out.stderr));
                greycard_core::testing::remove_dir_retry(&dir);
            }
            let mut decoder=image::ImageReader::new(Cursor::new(&fast))
                .with_guessed_format().unwrap().into_decoder().unwrap();
            assert_eq!(decoder.dimensions(),(w,h));
            assert_eq!(decoder.exif_metadata().unwrap().as_deref(),Some(exif.as_slice()));
            assert_eq!(decoder.xmp_metadata().unwrap().as_deref(),Some(b"DW5 fast XMP".as_slice()));
            let header = header(&fast).unwrap();
            assert_eq!(header.image_header().metadata.xyb_encoded,!embed);
            if embed {
                let expected = space.icc().unwrap();
                assert_eq!(header.original_icc(),Some(expected.as_slice()),"ICC actually stored in codestream");
                assert_eq!(decoder.icc_profile().unwrap(),Some(expected));
            } else {
                assert!(header.original_icc().is_none());
                assert!(header.image_header().metadata.colour_encoding.is_srgb());
            }
            let decoded=image::DynamicImage::from_decoder(decoder).unwrap().to_rgb16();
            let mae=decoded.as_raw().iter().zip(&samples)
                .map(|(&a,&b)|f64::from(a.abs_diff(b))).sum::<f64>()/samples.len() as f64;
            assert!(mae<3000.0,"fast JPEG XL RGB16 mean absolute difference {mae}");
        }
        // Independently exercise the exact-ICC native fallback.
        let native = super::super::encode_with_mode(
            &p,w,h,false,&settings,&space,true,Some(exif),Some("DW5 native ICC"),true
        ).unwrap();
        let expected=space.icc().unwrap();
        let img=header(&native).unwrap();
        assert_eq!(img.original_icc(),Some(expected.as_slice()));
        assert!(!img.image_header().metadata.xyb_encoded);
    }

    #[test]
    #[ignore = "run separately on Windows CI with bundled FFmpeg"]
    fn dw5_jxl_windows_native_vs_fast_benchmark() {
        let exe=PathBuf::from(std::env::var_os("GREYCARD_DW_TEST_FFMPEG").expect("bundled FFmpeg"));
        let(w,h)=(4000u32,2667u32);
        let samples:Vec<u16>=(0..w*h).flat_map(|i| {
            let x=i%w; let y=i/w;
            [((x*13+y*3)%65536) as u16,((x*7+y*19)%65536) as u16,((x*17+y*11)%65536) as u16]
        }).collect();
        let p=Pixels::Sixteen(samples);
        let space:Output=super::super::super::Space::Srgb.into();
        let settings=JxlSettings::default();
        let start=std::time::Instant::now();
        // encode_with_mode is native in tests (test executable has no
        // bundled path), and uses identical rendered pixels.
        let native=super::super::encode_with_mode(&p,w,h,false,&settings,&space,false,None,None,false).unwrap();
        let native_s=start.elapsed().as_secs_f64();
        let start=std::time::Instant::now();
        let fast=encode(&exe,&p,w,h,&settings,&space,false,None,None).unwrap();
        let fast_s=start.elapsed().as_secs_f64();
        println!("DW5 native {native_s:.3}s ({} bytes), FFmpeg {fast_s:.3}s ({} bytes), ratio {:.2}",
            native.len(),fast.len(), native_s/fast_s);
    }
}

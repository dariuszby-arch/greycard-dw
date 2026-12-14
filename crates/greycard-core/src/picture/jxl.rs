//! JPEG XL's image-crate hook, including the uncompressed XMP boxes
//! our exports write. Pixel decoding, ICC, and EXIF are jxl-oxide's.
use image::{ColorType, ImageDecoder, ImageResult};
use std::io::{Read, Seek, SeekFrom};

struct Decoder<R> {
    inner: jxl_oxide::integration::JxlDecoder<R>,
    xmp: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
}

/// Read an uncompressed metadata box without holding the codestream.
/// Extended and to-end boxes are supported; malformed sizes stop the scan.
fn xmp<R: Read + Seek>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let end = reader.seek(SeekFrom::End(0))?;
    reader.rewind()?;
    let mut signature = [0; 12];
    if reader.read_exact(&mut signature).is_err() || signature != *b"\0\0\0\x0cJXL \r\n\x87\n" {
        return Ok(None);
    }
    let mut pos = 12u64;
    while pos <= end.saturating_sub(8) {
        reader.seek(SeekFrom::Start(pos))?;
        let mut header = [0; 8];
        reader.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap());
        let (size, head) = match size {
            0 => (end - pos, 8),
            1 => {
                let mut extended = [0; 8];
                if reader.read_exact(&mut extended).is_err() {
                    return Ok(None);
                }
                (u64::from_be_bytes(extended), 16)
            }
            n => (n as u64, 8),
        };
        if size < head || size > end - pos {
            return Ok(None);
        }
        if &header[4..] == b"xml " {
            let len = size - head;
            // Metadata alone never receives an image-sized allocation.
            if len > 16 * 1024 * 1024 {
                return Ok(None);
            }
            let mut packet = vec![0; len as usize];
            reader.read_exact(&mut packet)?;
            return Ok(Some(packet));
        }
        pos += size;
    }
    Ok(None)
}

impl<R: Read> ImageDecoder for Decoder<R> {
    fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }
    fn color_type(&self) -> ColorType {
        self.inner.color_type()
    }
    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        match &self.icc {
            Some(icc) => Ok(Some(icc.clone())),
            None => self.inner.icc_profile(),
        }
    }
    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        self.inner.exif_metadata()
    }
    fn xmp_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.xmp.clone())
    }
    fn orientation(&mut self) -> ImageResult<image::metadata::Orientation> {
        self.inner.orientation()
    }
    fn set_limits(&mut self, limits: image::Limits) -> ImageResult<()> {
        self.inner.set_limits(limits)
    }
    fn read_image(self, buf: &mut [u8]) -> ImageResult<()> {
        // Some external VarDCT grayscale files trigger a channel assertion
        // in jxl-oxide 0.12.6. A file must fail its decode without unwinding
        // through the application's worker. Our grayscale exports use Modular.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.inner.read_image(buf)))
            .unwrap_or_else(|_| {
                Err(image::ImageError::Decoding(
                    image::error::DecodingError::new(
                        image::error::ImageFormatHint::PathExtension("jxl".into()),
                        "the JPEG XL decoder could not read this image's channel layout",
                    ),
                ))
            })
    }
    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> ImageResult<()> {
        (*self).read_image(buf)
    }
}

/// Parse just enough input for the original profile. jxl-oxide may expose
/// an equivalent generated profile; retaining the original bytes also keeps
/// its description and copyright. CMYK is converted by its image adapter.
fn original_icc<R: Read>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    use jxl_oxide::{InitializeResult, JxlImage};
    let mut uninit = JxlImage::builder().build_uninit();
    let mut buf = vec![0u8; 4096];
    let mut valid = 0;
    let mut total = 0;
    loop {
        let count = reader.read(&mut buf[valid..])?;
        if count == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        total += count;
        if total > 64 * 1024 * 1024 {
            return Err(std::io::Error::other("JPEG XL header is too large"));
        }
        valid += count;
        let used = uninit
            .feed_bytes(&buf[..valid])
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        buf.copy_within(used..valid, 0);
        valid -= used;
        match uninit
            .try_init()
            .map_err(|e| std::io::Error::other(e.to_string()))?
        {
            InitializeResult::NeedMoreData(more) => uninit = more,
            InitializeResult::Initialized(image) => {
                return Ok(image
                    .original_icc()
                    .filter(|icc| icc.get(16..20) != Some(b"CMYK"))
                    .map(<[u8]>::to_vec));
            }
        }
    }
}

pub(super) fn register() {
    image::hooks::register_decoding_hook(
        "jxl".into(),
        Box::new(|mut reader| {
            let xmp = xmp(&mut reader)?;
            reader.rewind()?;
            let icc = original_icc(&mut reader)?;
            reader.rewind()?;
            Ok(Box::new(Decoder {
                icc,
                inner: jxl_oxide::integration::JxlDecoder::new(reader)?,
                xmp,
            }))
        }),
    );
    image::hooks::register_format_detection_hook("jxl".into(), &[0xff, 0x0a], None);
    image::hooks::register_format_detection_hook("jxl".into(), b"\0\0\0\x0cJXL \r\n\x87\n", None);
}

// The editor's read path is independent of the image-crate hook. The latter
// remains for generic callers (watermarks, etc.). In particular, its TIFF-sized
// allocation budget must not be used for JPEG XL's float working planes.
// The bounded feed follows the approach used in PhotoCraft DW / LightCraft.
use super::{Error, Result};
use jxl_oxide::{AllocTracker, AuxBoxData, InitializeResult, JxlImage};

const CHUNK: usize = 4096;
const MAX_HEADER: usize = 64 * 1024 * 1024;
const MAX_CODEC_MEMORY: usize = 2 * 1024 * 1024 * 1024;
const MAX_OUTPUT: usize = 768 * 1024 * 1024;

// Avoid running several full-resolution JXL renders concurrently in the
// thumbnail pool. This lock does not cover JPEG/RAW or other formats.
static DECODE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn matches(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::Decode(format!("JPEG XL: {e}"))
}

fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    let _guard = DECODE_GATE.lock().unwrap_or_else(|e| e.into_inner());
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(err("decoder panicked")))
}

// Initialize from short slices, check dimensions, then finish the container
// (including metadata boxes after the codestream) only when requested.
fn open(bytes: &[u8], full: bool) -> Result<JxlImage> {
    if !matches(bytes) {
        return Err(err("invalid signature"));
    }
    let mut pending = JxlImage::builder()
        .alloc_tracker(AllocTracker::with_limit(MAX_CODEC_MEMORY))
        .build_uninit();
    let mut rest = bytes;
    let mut window = CHUNK;
    let mut img = loop {
        if rest.is_empty() || bytes.len() - rest.len() > MAX_HEADER || window > MAX_HEADER {
            return Err(err("truncated or excessive header"));
        }
        let count = pending
            .feed_bytes(&rest[..rest.len().min(window)])
            .map_err(err)?;
        rest = rest
            .get(count..)
            .ok_or_else(|| err("invalid input offset"))?;
        match pending.try_init().map_err(err)? {
            InitializeResult::Initialized(img) => break img,
            InitializeResult::NeedMoreData(more) => pending = more,
        }
        if count == 0 {
            if window >= rest.len() {
                return Err(err("truncated header"));
            }
            window = window.saturating_mul(2);
        } else {
            window = CHUNK;
        }
    };
    super::within_cap(img.width(), img.height())?;
    if full {
        // Check the upper bound of a single output before rendering.
        let pixels = u64::from(img.width()) * u64::from(img.height());
        let meta = &img.image_header().metadata;
        let bytes_per_sample = if matches!(
            meta.bit_depth,
            jxl_oxide::image::BitDepth::FloatSample { .. }
        ) || meta.bit_depth.bits_per_sample() > 16
        {
            4
        } else if meta.bit_depth.bits_per_sample() > 8 {
            2
        } else {
            1
        };
        let channels = 4u64 + meta.ec_info.len() as u64;
        if pixels
            .saturating_mul(channels)
            .saturating_mul(bytes_per_sample)
            > MAX_OUTPUT as u64
        {
            return Err(err("image exceeds the JPEG XL output memory budget"));
        }
        window = CHUNK;
        while !rest.is_empty() {
            let count = img
                .feed_bytes(&rest[..rest.len().min(window)])
                .map_err(err)?;
            if count == 0 {
                if window >= rest.len() || window >= MAX_HEADER {
                    return Err(err("truncated or excessive container box"));
                }
                window = window.saturating_mul(2);
            } else {
                rest = rest
                    .get(count..)
                    .ok_or_else(|| err("invalid input offset"))?;
                window = CHUNK;
            }
        }
        img.finalize().map_err(err)?;
        if !img.is_loading_done() {
            return Err(err("truncated image"));
        }
    }
    Ok(img)
}

pub(super) fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    guarded(|| {
        let img = open(bytes, false)?;
        Ok((img.width(), img.height()))
    })
}

fn exif_of(img: &JxlImage) -> Option<Vec<u8>> {
    match img.aux_boxes().first_exif().ok()? {
        AuxBoxData::Data(exif) => Some(exif.payload().to_vec()),
        _ => None,
    }
}

pub(super) fn exif(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    guarded(|| Ok(exif_of(&open(bytes, true)?)))
}

pub(super) struct Samples {
    pub image: image::DynamicImage,
    pub icc: Vec<u8>,
    pub exif: Option<Vec<u8>>,
}

pub(super) fn decode(bytes: &[u8]) -> Result<Samples> {
    guarded(|| {
        use image::{DynamicImage, ImageBuffer};
        let started = std::time::Instant::now();
        let mut img = open(bytes, true)?;
        // As in the generic adapter, convert CMYK to RGB.
        let converted_cmyk = img.pixel_format().has_black();
        if converted_cmyk {
            img.request_color_encoding(jxl_oxide::color::EnumColourEncoding::srgb(
                jxl_oxide::color::RenderingIntent::Relative,
            ));
        }
        let meta = &img.image_header().metadata;
        let mut bits = meta.bit_depth.bits_per_sample();
        let mut float = matches!(
            meta.bit_depth,
            jxl_oxide::image::BitDepth::FloatSample { .. }
        );
        for ec in meta.ec_info.iter().filter(|e| e.is_alpha()) {
            bits = bits.max(ec.bit_depth.bits_per_sample());
            float |= matches!(ec.bit_depth, jxl_oxide::image::BitDepth::FloatSample { .. });
        }
        let (w, h) = (img.width(), img.height());
        // RGB/grey samples remain in the file's color encoding. Keep
        // its original matrix/TRC profile, as the generic adapter does;
        // an equivalent generated profile may be interpreted differently
        // by a matrix/TRC reader (notably its adapted white point).
        // A CMYK conversion, however, must use the converted RGB profile.
        let icc = if converted_cmyk {
            img.rendered_icc()
        } else {
            img.original_icc()
                .map(<[u8]>::to_vec)
                .unwrap_or_else(|| img.rendered_icc())
        };
        let exif = exif_of(&img);
        let render = img.render_frame(0).map_err(err)?;
        let mut stream = render.stream();
        let channels = stream.channels() as usize;
        if stream.width() != w || stream.height() != h || !(1..=4).contains(&channels) {
            return Err(err("inconsistent rendered dimensions or channels"));
        }
        let count = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(channels))
            .ok_or_else(|| err("image size overflow"))?;
        // DynamicImage has no float grayscale variant. Like the generic
        // adapter, use u16 in that case, without reducing RGB float precision.
        macro_rules! samples {
            ($ty:ty, $variant:ident) => {{
                let bytes = count
                    .checked_mul(std::mem::size_of::<$ty>())
                    .ok_or_else(|| err("sample size overflow"))?;
                if bytes > MAX_OUTPUT {
                    return Err(err("pixel buffer exceeds memory budget"));
                }
                let mut data = Vec::<$ty>::new();
                data.try_reserve_exact(count).map_err(err)?;
                data.resize(count, 0 as $ty);
                if stream.write_to_buffer(&mut data) != count {
                    return Err(err("incomplete rendered frame"));
                }
                DynamicImage::$variant(
                    ImageBuffer::from_raw(w, h, data)
                        .ok_or_else(|| err("invalid rendered pixel buffer"))?,
                )
            }};
        }
        let image = match (channels, float || bits > 16, bits > 8) {
            (1, false, false) => samples!(u8, ImageLuma8),
            (2, false, false) => samples!(u8, ImageLumaA8),
            (3, false, false) => samples!(u8, ImageRgb8),
            (4, false, false) => samples!(u8, ImageRgba8),
            (1, _, _) => samples!(u16, ImageLuma16),
            (2, _, _) => samples!(u16, ImageLumaA16),
            (3, true, _) => samples!(f32, ImageRgb32F),
            (4, true, _) => samples!(f32, ImageRgba32F),
            (3, false, true) => samples!(u16, ImageRgb16),
            (4, false, true) => samples!(u16, ImageRgba16),
            _ => return Err(err("unsupported channel layout")),
        };
        log::info!(
            "JPEG XL decoded {w}x{h}, {bits} bits, in {:.3}s",
            started.elapsed().as_secs_f64()
        );
        Ok(Samples { image, icc, exif })
    })
}

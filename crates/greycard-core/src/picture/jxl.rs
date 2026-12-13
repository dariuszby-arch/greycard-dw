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

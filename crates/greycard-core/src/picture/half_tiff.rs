//! TIFF's binary16 samples, kept linear and widened to the image crate's float buffers.

use std::io::{Read, Seek};

use half::f16;
use image::error::{DecodingError, LimitError, LimitErrorKind};
use image::{ColorType, ImageDecoder, ImageError, ImageFormat, ImageResult};
use tiff::decoder::{DecodingSampleType, Limits};
use tiff::tags::{PhotometricInterpretation, Tag, Type};

pub(super) fn channels<R: Read + Seek>(decoder: &mut tiff::decoder::Decoder<R>) -> Option<usize> {
    let channels = match decoder.colortype().ok()? {
        tiff::ColorType::Gray(16)
            if decoder
                .find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
                .ok()?
                == Some(PhotometricInterpretation::BlackIsZero.to_u16()) =>
        {
            1
        }
        tiff::ColorType::RGB(16) => 3,
        tiff::ColorType::RGBA(16) => 4,
        _ => return None,
    };
    let layout = decoder.image_buffer_layout().ok()?;
    matches!(layout.sample_type, Some(DecodingSampleType::F16)).then_some(channels)
}

pub(super) struct Decoder<R: Read + Seek> {
    inner: tiff::decoder::Decoder<R>,
    dimensions: (u32, u32),
    channels: usize,
    max_alloc: u64,
}

const MAX_METADATA: usize = 16 << 20;

impl<R: Read + Seek> Decoder<R> {
    pub(super) fn new(reader: R, channels: usize) -> ImageResult<Self> {
        let mut limits = Limits::default();
        limits.ifd_value_size = MAX_METADATA;
        let mut inner = tiff::decoder::Decoder::new(reader)
            .map_err(tiff_error)?
            .with_limits(limits);
        let dimensions = inner.dimensions().map_err(tiff_error)?;
        Ok(Self {
            inner,
            dimensions,
            channels,
            max_alloc: 0,
        })
    }
}

impl<R: Read + Seek> ImageDecoder for Decoder<R> {
    fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    fn color_type(&self) -> ColorType {
        if self.channels == 4 {
            ColorType::Rgba32F
        } else {
            ColorType::Rgb32F
        }
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        let mut ifd = self.inner.image_ifd();
        let tag = Tag::IccProfile;
        let Some(entry) = ifd.find_entry(tag) else {
            return Ok(None);
        };
        if !matches!(entry.field_type(), Type::BYTE | Type::UNDEFINED)
            || entry.count() > MAX_METADATA as u64
        {
            return Ok(None);
        }
        let mut profile = vec![0; entry.count() as usize];
        match ifd
            .find_tag_bytes(tag, &mut profile, 0)
            .map_err(tiff_error)?
        {
            Some(count) if count == profile.len() => Ok(Some(profile)),
            _ => Ok(None),
        }
    }

    fn set_limits(&mut self, mut limits: image::Limits) -> ImageResult<()> {
        limits.check_dimensions(self.dimensions.0, self.dimensions.1)?;
        limits.reserve(self.total_bytes())?;
        self.max_alloc = limits.max_alloc.unwrap_or(u64::MAX);
        Ok(())
    }

    fn read_image(self, buf: &mut [u8]) -> ImageResult<()> {
        if u64::try_from(buf.len()) != Ok(self.total_bytes()) {
            return Err(bad_layout());
        }
        let output_channels = usize::from(self.color_type().channel_count());
        let pixels = buf.len() / (output_channels * 4);
        let sample_bytes = pixels * self.channels * 2;
        let mut inner = self.inner;
        let layout = inner.image_buffer_layout().map_err(tiff_error)?;
        let planar = layout.planes > 1;
        if layout.complete_len != sample_bytes || (planar && layout.planes != self.channels) {
            return Err(bad_layout());
        }

        let remaining = usize::try_from(self.max_alloc).unwrap_or(usize::MAX);
        let intermediate = remaining
            .checked_sub(if planar { sample_bytes } else { 0 })
            .ok_or_else(too_large)?;
        let mut limits = Limits::default();
        limits.ifd_value_size = MAX_METADATA;
        limits.intermediate_buffer_size = intermediate;
        inner = inner.with_limits(limits);

        // Contiguous samples fit in the front of the output. Widen them
        // backward so a 96 MP RGB file needs no separate 576 MB sample buffer.
        // Separate color planes need their own buffer while interleaving.
        let planes = if planar {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(sample_bytes)
                .map_err(|_| too_large())?;
            bytes.resize(sample_bytes, 0);
            inner.read_image_bytes(&mut bytes).map_err(tiff_error)?;
            Some(bytes)
        } else {
            inner
                .read_image_bytes(&mut buf[..sample_bytes])
                .map_err(tiff_error)?;
            None
        };

        for pixel in (0..pixels).rev() {
            for output_channel in (0..output_channels).rev() {
                let channel = output_channel.min(self.channels - 1);
                let index = if planar {
                    channel * pixels + pixel
                } else {
                    pixel * self.channels + channel
                } * 2;
                let source = planes.as_deref().unwrap_or(buf);
                let bits = u16::from_ne_bytes([source[index], source[index + 1]]);
                let wide = f16::from_bits(bits).to_f32();
                let sample = pixel * output_channels + output_channel;
                buf[sample * 4..][..4].copy_from_slice(&wide.to_ne_bytes());
            }
        }
        Ok(())
    }

    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> ImageResult<()> {
        (*self).read_image(buf)
    }
}

fn tiff_error(error: tiff::TiffError) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Tiff.into(), error))
}

fn bad_layout() -> ImageError {
    ImageError::Decoding(DecodingError::new(
        ImageFormat::Tiff.into(),
        "unexpected half-float TIFF sample layout",
    ))
}

fn too_large() -> ImageError {
    ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory))
}

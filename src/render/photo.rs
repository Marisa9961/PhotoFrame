use super::resize::{self, Filter};
use crate::metadata;
use crate::tr;
use anyhow::{Context, Result};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::{
    collections::BTreeMap,
    io::{BufRead, Cursor, Read, Seek},
    path::Path,
};
use zune_jpeg::{JpegDecoder, zune_core::options::DecoderOptions};

const MAX_INPUT_PIXELS: u64 = 100_000_000;

pub struct Photo {
    pub image: DynamicImage,
    pub fields: BTreeMap<String, String>,
}
pub fn load(path: &Path) -> Result<Photo> {
    load_at_edge(path, None)
}

/// Load an oriented, bounded image for previews; export always uses `load`.
pub fn load_preview(path: &Path, max_edge: u32) -> Result<Photo> {
    anyhow::ensure!(max_edge > 0, tr!("errors.preview_size"));
    load_at_edge(path, Some(max_edge))
}

fn load_at_edge(path: &Path, max_edge: Option<u32>) -> Result<Photo> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let DecodedPhoto {
        mut image,
        mut fields,
        orientation,
        dimensions: (w, h),
    } = if let Some(edge) = max_edge.filter(|_| reader.format() == Some(ImageFormat::Jpeg)) {
        load_jpeg_preview(reader.into_inner(), edge)?
    } else {
        decode_photo(reader.into_decoder()?)?
    };
    image.apply_orientation(orientation);
    let dimensions = match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (h, w),
        _ => (w, h),
    };
    if let Some(edge) = max_edge {
        if image.width().max(image.height()) > edge {
            image = resize::fit_dynamic(&image, edge, edge, Filter::Lanczos3);
        }
        // Keep cached previews at 8 bits per channel, including high-precision TIFF inputs.
        image = if image.color().has_alpha() {
            DynamicImage::ImageRgba8(image.into_rgba8())
        } else {
            DynamicImage::ImageRgb8(image.into_rgb8())
        };
    }
    fields.insert(
        "filename".into(),
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    );
    fields.insert("width".into(), dimensions.0.to_string());
    fields.insert("height".into(), dimensions.1.to_string());
    Ok(Photo { image, fields })
}

struct DecodedPhoto {
    image: DynamicImage,
    fields: BTreeMap<String, String>,
    orientation: Orientation,
    dimensions: (u32, u32),
}

pub(crate) fn validate_input_size((width, height): (u32, u32)) -> Result<()> {
    anyhow::ensure!(
        u64::from(width) * u64::from(height) <= MAX_INPUT_PIXELS,
        tr!("errors.input_limit")
    );
    Ok(())
}

fn jpeg_header<R: BufRead + Seek>(reader: R) -> Result<JpegDecoder<R>> {
    // Match the header options used by image's full-resolution JPEG decoder.
    let options = DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    let mut decoder = JpegDecoder::new_with_options(reader, options);
    decoder.decode_headers()?;
    Ok(decoder)
}

fn jpeg_dimensions<R: BufRead + Seek>(decoder: &JpegDecoder<R>) -> Result<(u32, u32)> {
    let info = decoder.info().context(tr!("errors.jpeg_size"))?;
    Ok((u32::from(info.width), u32::from(info.height)))
}

pub(crate) fn input_info(path: &Path) -> Result<((u32, u32), u8)> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    if reader.format() == Some(ImageFormat::Jpeg) {
        // Probe headers through the file reader so jobs waiting for a permit never
        // hold a full compressed JPEG. Four bytes cover any JPEG output color type.
        let decoder = jpeg_header(reader.into_inner())?;
        return Ok((jpeg_dimensions(&decoder)?, 4));
    }
    let decoder = reader.into_decoder()?;
    Ok((decoder.dimensions(), decoder.color_type().bytes_per_pixel()))
}

fn decode_photo(mut decoder: impl ImageDecoder) -> Result<DecodedPhoto> {
    let dimensions = decoder.dimensions();
    validate_input_size(dimensions)?;
    let fields = decoder
        .exif_metadata()
        .ok()
        .flatten()
        .as_deref()
        .map(metadata::parse)
        .unwrap_or_default();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let image = DynamicImage::from_decoder(decoder)?;
    Ok(DecodedPhoto {
        image,
        fields,
        orientation,
        dimensions,
    })
}

fn load_jpeg_preview(mut reader: impl Read, edge: u32) -> Result<DecodedPhoto> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    let header = jpeg_header(Cursor::new(bytes.as_slice()))?;
    let dimensions = jpeg_dimensions(&header)?;
    validate_input_size(dimensions)?;
    if let Ok(image) = decode_jpeg_pixels(&bytes, edge, dimensions) {
        let exif = header.exif().map(Vec::as_slice);
        return Ok(DecodedPhoto {
            image,
            fields: exif.map(metadata::parse).unwrap_or_default(),
            orientation: exif
                .and_then(Orientation::from_exif_chunk)
                .unwrap_or(Orientation::NoTransforms),
            dimensions,
        });
    }

    // Unusual JPEG variants retain the existing decoder using the same file snapshot.
    let fallback = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    decode_photo(fallback.into_decoder()?)
}

fn decode_jpeg_pixels(bytes: &[u8], edge: u32, dimensions: (u32, u32)) -> Result<DynamicImage> {
    let mut decoder = libjpeg_turbo_rs::Decoder::new_with_limits(
        bytes,
        libjpeg_turbo_rs::DecodeLimits {
            max_pixels: MAX_INPUT_PIXELS,
            ..Default::default()
        },
    )?;
    let header = decoder.header();
    anyhow::ensure!(
        (u32::from(header.width), u32::from(header.height)) == dimensions,
        tr!("errors.jpeg_dimensions")
    );
    let scaling = jpeg_preview_scale(
        header.width.max(header.height) as usize,
        edge,
        header.is_lossless,
    );
    decoder.set_scale(scaling);
    decoder.set_output_format(libjpeg_turbo_rs::PixelFormat::Rgb);
    let decoded = decoder.decode_image()?;
    anyhow::ensure!(
        decoded.precision == 8 && decoded.pixel_format == libjpeg_turbo_rs::PixelFormat::Rgb,
        tr!("errors.jpeg_rgb")
    );
    let image =
        image::RgbImage::from_raw(decoded.width as u32, decoded.height as u32, decoded.data)
            .context(tr!("errors.jpeg_pixels"))?;
    Ok(DynamicImage::ImageRgb8(image))
}

fn jpeg_preview_scale(edge: usize, target: u32, lossless: bool) -> libjpeg_turbo_rs::ScalingFactor {
    use libjpeg_turbo_rs::ScalingFactor as Scale;
    if !lossless {
        for denom in [8, 4, 2] {
            let scale = Scale::new(1, denom);
            if scale.scale_dim(edge) >= target as usize {
                return scale;
            }
        }
    }
    Scale::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::FilterType;

    #[test]
    fn jpeg_header_probe_leaves_pixel_data_unread() {
        let bytes = include_bytes!("../../tests/fixtures/progressive-420.jpg");
        let mut reader = Cursor::new(bytes);
        let header = jpeg_header(&mut reader).unwrap();
        assert_eq!(jpeg_dimensions(&header).unwrap(), (257, 129));
        assert!(reader.position() < bytes.len() as u64);
    }

    #[test]
    fn rust_jpeg_preview_allocates_scaled_pixels_before_resampling() {
        let image = image::RgbImage::from_pixel(1600, 1200, image::Rgb([100, 120, 140]));
        let bytes = super::super::encode_jpeg(image, 85).unwrap();
        let preview = decode_jpeg_pixels(&bytes, 320, (1600, 1200)).unwrap();
        assert_eq!((preview.width(), preview.height()), (400, 300));
        assert_eq!(preview.as_bytes().len(), 400 * 300 * 3);
        let pixel = preview.into_rgb8().get_pixel(0, 0).0;
        assert!(pixel[0].abs_diff(100) < 3);
        assert!(pixel[1].abs_diff(120) < 3);
        assert!(pixel[2].abs_diff(140) < 3);
    }

    #[test]
    fn c_generated_progressive_and_cmyk_inputs_use_scaled_rust_decoding() {
        for data in [
            include_bytes!("../../tests/fixtures/progressive-420.jpg").as_slice(),
            include_bytes!("../../tests/fixtures/cmyk.jpg").as_slice(),
        ] {
            let preview = decode_jpeg_pixels(data, 80, (257, 129)).unwrap();
            assert_eq!((preview.width(), preview.height()), (129, 65));
            let full = image::load_from_memory(data)
                .unwrap()
                .resize(129, 65, FilterType::Triangle)
                .into_rgb8();
            let preview = preview.into_rgb8();
            let error: u64 = full
                .as_raw()
                .iter()
                .zip(preview.as_raw())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            assert!(error as f64 / (full.as_raw().len() as f64) < 6.0);
        }
        assert!(decode_jpeg_pixels(b"not a jpeg", 80, (257, 129)).is_err());
    }
}

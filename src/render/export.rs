use super::{ComposeTimings, Engine, ExportCanvas, base::compose_pool, load};
use crate::settings::{Format, RenderSettings};
use crate::tr;
use anyhow::{Context, Result, bail};
use image::{ImageEncoder, RgbImage, RgbaImage};
use libjpeg_turbo_rs::PixelFormat;
use rayon::prelude::*;
use std::{
    fs::OpenOptions,
    io::BufWriter,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct ExportTimings {
    pub decode: Duration,
    pub compose: ComposeTimings,
    pub encode_write: Duration,
    pub total: Duration,
    pub jpeg_encodes: u32,
}
pub struct ExportReport {
    pub path: PathBuf,
    pub timings: ExportTimings,
}

pub fn export(
    engine: &mut Engine,
    source: &Path,
    directory: &Path,
    settings: &RenderSettings,
) -> Result<PathBuf> {
    Ok(export_profiled(engine, source, directory, settings)?.path)
}
pub fn export_profiled(
    engine: &mut Engine,
    source: &Path,
    directory: &Path,
    settings: &RenderSettings,
) -> Result<ExportReport> {
    export_profiled_in_batch(engine, source, directory, settings, true)
}

pub(crate) fn export_profiled_in_batch(
    engine: &mut Engine,
    source: &Path,
    directory: &Path,
    settings: &RenderSettings,
    parallel: bool,
) -> Result<ExportReport> {
    let total = Instant::now();
    let photo = load(source)?;
    let decode = total.elapsed();
    let image = engine.compose_export(&photo, settings, parallel)?;
    drop(photo);
    let mut timings = ExportTimings {
        decode,
        compose: engine.timings.clone(),
        ..ExportTimings::default()
    };
    let stage = Instant::now();
    std::fs::create_dir_all(directory)?;
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    for index in 0..10000 {
        let suffix = if index == 0 {
            String::new()
        } else {
            format!("_{index}")
        };
        let path = directory.join(format!(
            "{stem}_frame{suffix}.{}",
            settings.format.extension()
        ));
        let file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        let result = (|| -> Result<()> {
            let mut writer = BufWriter::new(file);
            match settings.format {
                Format::Jpeg => {
                    let encoded = match &image {
                        ExportCanvas::Rgb(rgb) => encode_jpeg_pixels(
                            rgb.as_raw(),
                            rgb.dimensions(),
                            PixelFormat::Rgb,
                            settings.quality,
                        )?,
                        ExportCanvas::Rgba(rgba) => encode_jpeg_rgba(rgba, settings.quality)?,
                    };
                    timings.jpeg_encodes = 1;
                    std::io::Write::write_all(&mut writer, &encoded)?;
                }
                Format::Png => match &image {
                    ExportCanvas::Rgb(rgb) => write_png_rgb(rgb, &mut writer)?,
                    ExportCanvas::Rgba(rgba) => {
                        write_png_with_parallelism(rgba, &mut writer, parallel)?
                    }
                },
                Format::Webp => match &image {
                    ExportCanvas::Rgb(rgb) => write_webp_rgb(rgb, &mut writer)?,
                    ExportCanvas::Rgba(rgba) => {
                        write_webp_with_parallelism(rgba, &mut writer, parallel)?
                    }
                },
            }
            std::io::Write::flush(&mut writer)?;
            Ok(())
        })();
        if let Err(e) = result {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        timings.encode_write = stage.elapsed();
        timings.total = total.elapsed();
        return Ok(ExportReport { path, timings });
    }
    bail!(tr!("errors.output_duplicates"))
}

/// Encode once at the requested quality, preserving the supplied dimensions.
pub fn encode_jpeg(image: RgbImage, quality: u8) -> Result<Vec<u8>> {
    encode_jpeg_pixels(
        image.as_raw(),
        image.dimensions(),
        PixelFormat::Rgb,
        quality,
    )
}
pub const fn jpeg_backend() -> &'static str {
    "libjpeg-turbo-rs (pure Rust, 4:4:4)"
}

fn is_opaque(image: &RgbaImage) -> bool {
    image
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .all(|px| px[3] == 255)
}

fn rgba_to_rgb(image: &RgbaImage, parallel: bool) -> RgbImage {
    let width = image.width() as usize;
    let height = image.height() as usize;
    let mut rgb = vec![0u8; width * height * 3];
    if parallel
        && width * height >= 512 * 512
        && let Some(pool) = compose_pool()
    {
        let chunk_pixels = width.max(1) * 64;
        pool.install(|| {
            rgb.par_chunks_mut(chunk_pixels * 3)
                .zip(image.as_raw().par_chunks(chunk_pixels * 4))
                .for_each(|(dst_chunk, src_chunk)| {
                    for (dst, src) in dst_chunk
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src_chunk.as_chunks::<4>().0)
                    {
                        *dst = [src[0], src[1], src[2]];
                    }
                });
        });
    } else {
        for (dst, src) in rgb
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(image.as_raw().as_chunks::<4>().0)
        {
            *dst = [src[0], src[1], src[2]];
        }
    }
    RgbImage::from_raw(image.width(), image.height(), rgb)
        .expect("RGB buffer length matches RGBA image dimensions")
}

fn write_png_rgb(rgb: &RgbImage, writer: impl std::io::Write) -> Result<()> {
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        writer,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    encoder.write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(())
}

#[cfg(test)]
fn write_png(image: &RgbaImage, writer: impl std::io::Write) -> Result<()> {
    write_png_with_parallelism(image, writer, false)
}

fn write_png_with_parallelism(
    image: &RgbaImage,
    writer: impl std::io::Write,
    parallel: bool,
) -> Result<()> {
    if is_opaque(image) {
        let rgb = rgba_to_rgb(image, parallel);
        write_png_rgb(&rgb, writer)
    } else {
        let encoder = image::codecs::png::PngEncoder::new_with_quality(
            writer,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Sub,
        );
        encoder.write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(())
    }
}

fn write_webp_rgb(rgb: &RgbImage, writer: impl std::io::Write) -> Result<()> {
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(writer);
    encoder.write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(())
}

#[cfg(test)]
fn write_webp(image: &RgbaImage, writer: impl std::io::Write) -> Result<()> {
    write_webp_with_parallelism(image, writer, false)
}

fn write_webp_with_parallelism(
    image: &RgbaImage,
    writer: impl std::io::Write,
    parallel: bool,
) -> Result<()> {
    if is_opaque(image) {
        let rgb = rgba_to_rgb(image, parallel);
        write_webp_rgb(&rgb, writer)
    } else {
        let encoder = image::codecs::webp::WebPEncoder::new_lossless(writer);
        encoder.write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(())
    }
}

fn encode_jpeg_rgba(image: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    encode_jpeg_pixels(
        image.as_raw(),
        image.dimensions(),
        PixelFormat::Rgba,
        quality,
    )
}

fn encode_jpeg_pixels(
    pixels: &[u8],
    (width, height): (u32, u32),
    format: PixelFormat,
    quality: u8,
) -> Result<Vec<u8>> {
    anyhow::ensure!(width > 0 && height > 0, tr!("errors.jpeg_size"));
    libjpeg_turbo_rs::Encoder::new(pixels, width as usize, height as usize, format)
        .quality(quality.clamp(1, 100))
        .subsampling(libjpeg_turbo_rs::Subsampling::S444)
        .optimize_huffman(false)
        .progressive(false)
        .arithmetic(false)
        .encode()
        .context(tr!("errors.jpeg_encode"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::DynamicImage;

    fn canvas(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([
                (x * 3 % 256) as u8,
                (y * 5 % 256) as u8,
                ((x + y) % 256) as u8,
                ((x * y) % 256) as u8,
            ])
        })
    }

    fn segment(bytes: &[u8], marker: u8) -> &[u8] {
        assert_eq!(&bytes[..2], &[0xff, 0xd8]);
        let mut offset = 2;
        loop {
            assert_eq!(bytes[offset], 0xff);
            let length = u16::from_be_bytes([bytes[offset + 2], bytes[offset + 3]]) as usize;
            if bytes[offset + 1] == marker {
                return &bytes[offset + 4..offset + 2 + length];
            }
            assert_ne!(bytes[offset + 1], 0xda, "Missing JPEG header segment");
            offset += length + 2;
        }
    }

    #[test]
    fn jpeg_encodes_baseline_444_with_requested_quality_and_dimensions() {
        for (width, height, quality) in [(127, 83, 85), (19, 41, 70), (96, 65, 95), (127, 83, 85)] {
            let rgba = canvas(width, height);
            let rgb = DynamicImage::ImageRgba8(rgba.clone()).into_rgb8();
            let bytes = encode_jpeg_rgba(&rgba, quality).unwrap();
            let header = segment(&bytes, 0xc0); // SOF0: baseline, not progressive.
            assert_eq!(header[0], 8);
            assert_eq!(u16::from_be_bytes([header[1], header[2]]) as u32, height);
            assert_eq!(u16::from_be_bytes([header[3], header[4]]) as u32, width);
            assert_eq!(header[5], 3);
            for component in 0..3 {
                assert_eq!(header[7 + component * 3], 0x11);
            }
            // Standard quality scale: luminance DC coefficient = round(16 * scale / 100).
            let scale = if quality < 50 {
                5000 / u32::from(quality)
            } else {
                200 - u32::from(quality) * 2
            };
            assert_eq!(
                segment(&bytes, 0xdb)[1],
                ((16 * scale + 50) / 100).clamp(1, 255) as u8
            );
            assert_eq!(
                image::load_from_memory(&bytes)
                    .unwrap()
                    .into_rgb8()
                    .dimensions(),
                (width, height)
            );
            let rgb_bytes = encode_jpeg(rgb, quality).unwrap();
            assert_eq!(bytes, rgb_bytes, "JPEG encoding discards alpha");
        }
    }

    #[test]
    fn jpeg_empty_input_returns_error() {
        assert!(encode_jpeg(RgbImage::new(0, 0), 85).is_err());
    }

    #[test]
    fn jpeg_quality_matches_the_previous_c_backend_reference() {
        let pixels = RgbImage::from_fn(257, 129, |x, y| {
            image::Rgb([
                (x % 256) as u8,
                (y * 2 % 256) as u8,
                ((x + y) / 2 % 256) as u8,
            ])
        });
        let encoded = encode_jpeg(pixels, 85).unwrap();
        let reference =
            image::load_from_memory(include_bytes!("../../tests/fixtures/baseline-444.jpg"))
                .unwrap()
                .into_rgb8();
        let actual = image::load_from_memory(&encoded).unwrap().into_rgb8();
        let error: u64 = reference
            .as_raw()
            .iter()
            .zip(actual.as_raw())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        assert!(error as f64 / (reference.as_raw().len() as f64) < 1.0);
    }

    #[test]
    fn opaque_png_and_webp_strip_alpha_and_round_trip_losslessly() {
        let image = RgbaImage::from_fn(73, 47, |x, y| {
            image::Rgba([
                (x * 7 % 256) as u8,
                (y * 11 % 256) as u8,
                ((x + y * 3) % 256) as u8,
                255,
            ])
        });
        let expected_rgb = rgba_to_rgb(&image, false);

        let mut png = Vec::new();
        write_png(&image, &mut png).unwrap();
        let decoded_png =
            image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded_png.color(), image::ColorType::Rgb8);
        assert_eq!(decoded_png.into_rgb8(), expected_rgb);

        let mut webp = Vec::new();
        write_webp(&image, &mut webp).unwrap();
        let decoded_webp =
            image::load_from_memory_with_format(&webp, image::ImageFormat::WebP).unwrap();
        assert_eq!(decoded_webp.into_rgb8(), expected_rgb);
    }

    #[test]
    fn translucent_png_and_webp_preserve_alpha_channel() {
        let image = RgbaImage::from_fn(61, 39, |x, y| {
            image::Rgba([
                (x * 5 % 256) as u8,
                (y * 9 % 256) as u8,
                ((x + y) % 256) as u8,
                if x == 30 && y == 19 { 128 } else { 255 },
            ])
        });

        let mut png = Vec::new();
        write_png(&image, &mut png).unwrap();
        let decoded_png =
            image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded_png.color(), image::ColorType::Rgba8);
        assert_eq!(decoded_png.into_rgba8(), image);

        let mut webp = Vec::new();
        write_webp(&image, &mut webp).unwrap();
        let decoded_webp =
            image::load_from_memory_with_format(&webp, image::ImageFormat::WebP).unwrap();
        assert_eq!(decoded_webp.into_rgba8(), image);
    }
}

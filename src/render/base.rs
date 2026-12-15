use super::{ComposeTimings, Layout, Photo, effects::shadow_mask};
use crate::settings::{Background, RenderSettings};
use image::{GrayImage, Rgba, RgbaImage, imageops};
use rayon::{ThreadPool, ThreadPoolBuilder};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

pub(super) struct Layers {
    pub foreground: RgbaImage,
    pub canvas: RgbaImage,
    pub shadow: Option<GrayImage>,
    pub timings: ComposeTimings,
}

pub(super) fn prepare(
    photo: &Photo,
    settings: &RenderSettings,
    layout: &Layout,
    preview: bool,
) -> Layers {
    let worthwhile = u64::from(layout.width) * u64::from(layout.height) >= 256 * 256
        && (settings.style.background == Background::Blur || settings.style.shadow);
    let pool = if preview && worthwhile {
        preview_pool()
    } else {
        None
    };
    prepare_with_pool(photo, settings, layout, pool)
}

fn preview_pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let workers = std::thread::available_parallelism()
            .ok()?
            .get()
            .saturating_sub(1)
            .min(3);
        if workers < 2 {
            return None;
        }
        ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|index| format!("preview-compose-{index}"))
            .build()
            .ok()
    })
    .as_ref()
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let value = work();
    (value, started.elapsed())
}

fn prepare_with_pool(
    photo: &Photo,
    s: &RenderSettings,
    l: &Layout,
    pool: Option<&ThreadPool>,
) -> Layers {
    let foreground = || {
        timed(|| {
            if photo.image.width() == l.photo_w && photo.image.height() == l.photo_h {
                photo.image.to_rgba8()
            } else {
                photo
                    .image
                    .resize_exact(l.photo_w, l.photo_h, imageops::FilterType::Lanczos3)
                    .to_rgba8()
            }
        })
    };
    let background = || timed(|| background(photo, s, l));
    let shadow = || {
        timed(|| {
            s.style.shadow.then(|| {
                let radius =
                    (l.photo_w.min(l.photo_h) as f32 * s.style.radius as f32 / 100.).round() as u32;
                shadow_mask(l, radius)
            })
        })
    };
    let ((foreground, resize), (canvas, background), (shadow, shadow_time)) =
        if let Some(pool) = pool {
            let (foreground, (background, shadow)) =
                pool.install(|| rayon::join(foreground, || rayon::join(background, shadow)));
            (foreground, background, shadow)
        } else {
            (foreground(), background(), shadow())
        };
    Layers {
        foreground,
        canvas,
        shadow,
        timings: ComposeTimings {
            resize,
            background,
            shadow: shadow_time,
            ..ComposeTimings::default()
        },
    }
}

fn background(photo: &Photo, s: &RenderSettings, l: &Layout) -> RgbaImage {
    match s.style.background {
        Background::Solid => RgbaImage::from_pixel(
            l.width,
            l.height,
            Rgba([s.style.color[0], s.style.color[1], s.style.color[2], 255]),
        ),
        Background::Blur => {
            let bg_scale = (480. / l.width.max(l.height) as f32).min(1.);
            let bg = photo.image.resize_to_fill(
                (l.width as f32 * bg_scale).max(1.) as u32,
                (l.height as f32 * bg_scale).max(1.) as u32,
                imageops::FilterType::Triangle,
            );
            let mut bg = bg.blur(s.style.blur as f32 * 0.25).to_rgba8();
            if s.style.background_dim > 0 {
                let keep = 100u32.saturating_sub(s.style.background_dim);
                for pixel in bg.pixels_mut() {
                    for channel in &mut pixel.0[..3] {
                        *channel = (u32::from(*channel) * keep / 100) as u8;
                    }
                }
            }
            if bg.width() == l.width && bg.height() == l.height {
                bg
            } else {
                imageops::resize(&bg, l.width, l.height, imageops::FilterType::Triangle)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::StyleSettings;
    use image::DynamicImage;

    #[test]
    fn parallel_layers_match_serial_pixels_for_backgrounds_shadows_and_alpha() {
        let pool = ThreadPoolBuilder::new().num_threads(3).build().unwrap();
        for alpha in [128, 255] {
            let photo = Photo {
                image: DynamicImage::ImageRgba8(RgbaImage::from_fn(160, 100, |x, y| {
                    Rgba([x as u8, y as u8, 120, alpha])
                })),
                fields: Default::default(),
            };
            for background in [Background::Solid, Background::Blur] {
                for shadow in [false, true] {
                    let settings = RenderSettings {
                        style: StyleSettings {
                            background,
                            shadow,
                            ..Default::default()
                        },
                        ..RenderSettings::default()
                    };
                    let layout = super::super::layout(120, 75, &settings);
                    let serial = prepare_with_pool(&photo, &settings, &layout, None);
                    let parallel = prepare_with_pool(&photo, &settings, &layout, Some(&pool));
                    assert_eq!(parallel.foreground, serial.foreground);
                    assert_eq!(parallel.canvas, serial.canvas);
                    assert_eq!(parallel.shadow, serial.shadow);
                }
            }
        }
    }

    #[test]
    fn original_size_foreground_preserves_exact_pixels_without_resampling() {
        let rgb = image::RgbImage::from_fn(97, 63, |x, y| {
            let hi = ((x + y) % 2) as u8 * 255;
            image::Rgb([hi, (x * 7 % 256) as u8, (y * 11 % 256) as u8])
        });
        let rgba = RgbaImage::from_fn(97, 63, |x, y| {
            let hi = ((x + y) % 2) as u8 * 255;
            Rgba([
                hi,
                (x * 7 % 256) as u8,
                (y * 11 % 256) as u8,
                ((x * 3 + y * 5) % 256) as u8,
            ])
        });
        let settings = RenderSettings {
            style: StyleSettings {
                background: Background::Solid,
                shadow: false,
                ..Default::default()
            },
            ..RenderSettings::default()
        };
        let layout = super::super::layout(97, 63, &settings);
        for image in [DynamicImage::ImageRgb8(rgb), DynamicImage::ImageRgba8(rgba)] {
            let expected = image.to_rgba8();
            let photo = Photo {
                image,
                fields: Default::default(),
            };
            let layers = prepare_with_pool(&photo, &settings, &layout, None);
            assert_eq!(layers.foreground, expected);
        }
    }

    #[test]
    fn blur_background_dims_before_upscaling_and_preserves_uniform_color() {
        let photo = Photo {
            image: DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                800,
                600,
                Rgba([180, 100, 60, 255]),
            )),
            fields: Default::default(),
        };
        for (dim, expected) in [(0, [180, 100, 60, 255]), (38, [111, 62, 37, 255])] {
            let settings = RenderSettings {
                style: StyleSettings {
                    background: Background::Blur,
                    background_dim: dim,
                    shadow: false,
                    ..Default::default()
                },
                ..RenderSettings::default()
            };
            let layout = super::super::layout(800, 600, &settings);
            let layers = prepare_with_pool(&photo, &settings, &layout, None);
            assert_eq!(layers.canvas.dimensions(), (layout.width, layout.height));
            assert_eq!(layers.canvas.get_pixel(0, 0).0, expected);
            assert_eq!(
                layers
                    .canvas
                    .get_pixel(layout.width / 2, layout.height / 2)
                    .0,
                expected
            );
        }
    }
}

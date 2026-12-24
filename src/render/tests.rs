use super::base::upsample_gray;
use super::effects::{inside, row_inset, shadow_mask};
use super::*;
use crate::settings::StyleSettings;
use crate::settings::{Background, Ratio};
use image::{DynamicImage, Pixel, Rgba, imageops};

fn cached_photo() -> Arc<Photo> {
    Arc::new(Photo {
        image: DynamicImage::ImageRgba8(RgbaImage::from_fn(320, 200, |x, y| {
            Rgba([x as u8, y as u8, 120, (x % 256) as u8])
        })),
        fields: [("camera".into(), "Camera A".into())].into(),
    })
}

fn assert_base_reused(engine: &Engine) {
    assert_eq!(engine.timings.resize, Duration::ZERO);
    assert_eq!(engine.timings.background, Duration::ZERO);
    assert_eq!(engine.timings.shadow, Duration::ZERO);
    assert_eq!(engine.timings.photograph, Duration::ZERO);
}

#[test]
fn preview_rounding_preserves_the_cached_canvas_without_resampling() {
    let photo = Arc::new(Photo {
        image: DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            1536,
            1037,
            image::Rgb([100, 120, 140]),
        )),
        fields: Default::default(),
    });
    let settings = RenderSettings {
        style: StyleSettings {
            background: Background::Solid,
            shadow: false,
            title: String::new(),
            subtitle: String::new(),
            ..Default::default()
        },
        ..RenderSettings::default()
    };
    let mut engine = Engine::default();
    let actual = engine
        .compose_cached_preview(&photo, &settings, (1536, 864))
        .unwrap();
    assert_eq!(actual.dimensions(), (1267, 864));
    assert_eq!(&actual, &engine.preview_base.as_ref().unwrap().pixels);
    let warm = engine
        .compose_cached_preview(&photo, &settings, (1536, 864))
        .unwrap();
    assert_base_reused(&engine);
    assert_eq!(&warm, &engine.preview_base.as_ref().unwrap().pixels);
}

#[test]
fn preview_layout_fits_both_axes_without_upscaling_the_photo() {
    for (w, h) in [(1536, 1037), (1536, 1140), (17, 8), (1, 10000), (10000, 1)] {
        for ratio in [
            Ratio::Auto,
            Ratio::Square,
            Ratio::Landscape,
            Ratio::Portrait,
            Ratio::Wide,
        ] {
            let settings = RenderSettings {
                style: StyleSettings {
                    ratio,
                    ..Default::default()
                },
                ..RenderSettings::default()
            };
            for viewport in [(1536, 864), (864, 1536), (137, 93)] {
                let layout = layout::preview_layout(w, h, &settings, viewport);
                assert!(layout.width <= viewport.0 && layout.height <= viewport.1);
                assert!(layout.photo_w <= w && layout.photo_h <= h);
                assert!(layout.x + layout.photo_w <= layout.width);
                assert!(layout.y + layout.photo_h <= layout.height);
            }
        }
    }
    let photo = cached_photo();
    let mut engine = Engine::default();
    let tiny = engine
        .compose_preview(&photo, &RenderSettings::default(), (1, 1))
        .unwrap();
    assert_eq!(tiny.dimensions(), (1, 1));
}

#[test]
fn cached_preview_caption_edits_match_fresh_render_without_rebuilding_base() {
    let photo = cached_photo();
    let mut engine = Engine::default();
    let mut reference = Engine::default();
    let mut settings = RenderSettings {
        style: StyleSettings {
            footer: 30,
            title: "Original".into(),
            subtitle: String::new(),
            ..Default::default()
        },
        ..RenderSettings::default()
    };
    let original = engine
        .compose_cached_preview(&photo, &settings, (400, 400))
        .unwrap();
    for edit in 0..10 {
        match edit {
            0 => settings.style.title = "{camera}".into(),
            1 => settings.style.subtitle = "Second line".into(),
            2 => settings.style.text_color = [20, 200, 90],
            3 => settings.style.font_size = 42,
            4 => settings.style.line_gap = 8,
            5 => settings.style.align = 0,
            6 => settings.style.font_bold = !settings.style.font_bold,
            7 => settings.style.font_italic = !settings.style.font_italic,
            8 => settings.style.font_family = Some("monospace".into()),
            _ => {
                settings.style.force_custom = true;
                settings
                    .style
                    .custom
                    .insert("camera".into(), "Edited camera".into());
                settings.style.uppercase = true;
            }
        }
        let cached = engine
            .compose_cached_preview(&photo, &settings, (400, 400))
            .unwrap();
        assert_base_reused(&engine);
        assert_eq!(
            cached,
            reference
                .compose_preview(&photo, &settings, (400, 400))
                .unwrap()
        );
        assert_ne!(cached, original);
    }
    // Preferences that only affect export must not invalidate the preview base.
    settings.max_edge = 100;
    settings.quality = 50;
    settings.format = crate::settings::Format::Png;
    engine
        .compose_cached_preview(&photo, &settings, (400, 400))
        .unwrap();
    assert_base_reused(&engine);
}

#[test]
fn cached_preview_invalidates_for_each_base_dependency_and_viewport() {
    let photo = cached_photo();
    let mut engine = Engine::default();
    let mut reference = Engine::default();
    let mut settings = RenderSettings::default();
    engine
        .compose_cached_preview(&photo, &settings, (400, 400))
        .unwrap();
    for edit in 0..10 {
        match edit {
            0 => settings.style.padding += 2,
            1 => settings.style.horizontal_padding = Some(12),
            2 => settings.style.footer += 8,
            3 => settings.style.ratio = Ratio::Square,
            4 => settings.style.blur = 15,
            5 => settings.style.background_dim = 70,
            6 => settings.style.radius = 10,
            7 => settings.style.shadow = false,
            8 => settings.style.background = Background::Solid,
            _ => settings.style.color = [12, 34, 56],
        }
        let cached = engine
            .compose_cached_preview(&photo, &settings, (400, 400))
            .unwrap();
        assert!(engine.timings.background > Duration::ZERO);
        assert_eq!(
            cached,
            reference
                .compose_preview(&photo, &settings, (400, 400))
                .unwrap()
        );
    }
    let small = engine
        .compose_cached_preview(&photo, &settings, (120, 80))
        .unwrap();
    assert!(engine.timings.resize > Duration::ZERO);
    assert_eq!(
        small,
        reference
            .compose_preview(&photo, &settings, (120, 80))
            .unwrap()
    );
    engine
        .compose_cached_preview(&photo, &settings, (120, 80))
        .unwrap();
    assert_base_reused(&engine);
}

#[test]
fn cached_preview_replaces_source_and_does_not_affect_export() {
    let mut photo = cached_photo();
    let mut engine = Engine::default();
    let settings = RenderSettings::default();
    let original = engine
        .compose_cached_preview(&photo, &settings, (400, 400))
        .unwrap();
    assert!(Arc::get_mut(&mut photo).is_none());
    let old = Arc::downgrade(&photo);
    let mut replacement = Photo {
        image: photo.image.clone(),
        fields: photo.fields.clone(),
    };
    replacement.image.as_mut_rgba8().unwrap().fill(255);
    photo = Arc::new(replacement);
    let changed = engine
        .compose_cached_preview(&photo, &settings, (400, 400))
        .unwrap();
    assert!(old.upgrade().is_none());
    assert_ne!(original, changed);
    assert_eq!(
        changed,
        Engine::default()
            .compose_preview(&photo, &settings, (400, 400))
            .unwrap()
    );
    let exported = engine.compose(&photo, &settings, false).unwrap();
    assert!(engine.preview_base.is_none());
    assert_eq!(
        exported,
        Engine::default().compose(&photo, &settings, false).unwrap()
    );
}

#[test]
fn oversized_preview_base_is_not_retained() {
    let mut photo = Arc::new(Photo {
        image: DynamicImage::ImageRgb8(image::RgbImage::new(3000, 3000)),
        fields: Default::default(),
    });
    let settings = RenderSettings {
        style: StyleSettings {
            background: Background::Solid,
            padding: 0,
            horizontal_padding: Some(0),
            footer: 0,
            shadow: false,
            radius: 0,
            ..Default::default()
        },
        ..RenderSettings::default()
    };
    let mut engine = Engine::default();
    let output = engine
        .compose_cached_preview(&photo, &settings, (3000, 3000))
        .unwrap();
    assert!(output.as_raw().len() > preview::BASE_BUDGET);
    assert!(engine.preview_base.is_none());
    assert!(Arc::get_mut(&mut photo).is_some());
}

#[test]
fn preview_fits_display_pixels_without_changing_export_settings() {
    let photo = Photo {
        image: DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            2000,
            1200,
            Rgba([100, 120, 140, 255]),
        )),
        fields: Default::default(),
    };
    let settings = RenderSettings {
        style: StyleSettings {
            background: Background::Solid,
            padding: 0,
            horizontal_padding: Some(0),
            footer: 0,
            shadow: false,
            ..Default::default()
        },
        max_edge: 100,
        ..RenderSettings::default()
    };
    let mut engine = Engine::default();
    let preview = engine
        .compose_preview(&photo, &settings, (1920, 1080))
        .unwrap();
    assert!(preview.width() > 1400);
    assert!(preview.width() <= 1920 && preview.height() <= 1080);
    let high_dpi = engine
        .compose_preview(&photo, &settings, (3840, 2160))
        .unwrap();
    assert_eq!(high_dpi.dimensions(), (2000, 1200));
    assert_eq!(settings.max_edge, 100);
    let small = engine
        .compose_preview(&photo, &settings, (120, 240))
        .unwrap();
    assert!(small.width() <= 120 && small.height() <= 240);
    assert!(engine.compose_preview(&photo, &settings, (0, 0)).is_err());
}
#[test]
fn ratios_contain_photo() {
    for (w, h) in [(6000, 4000), (4000, 6000), (1, 10000), (10000, 1)] {
        for ratio in [
            Ratio::Auto,
            Ratio::Square,
            Ratio::Landscape,
            Ratio::Portrait,
            Ratio::Wide,
        ] {
            let s = RenderSettings {
                style: StyleSettings {
                    ratio,
                    ..Default::default()
                },
                ..RenderSettings::default()
            };
            let l = layout(w, h, &s);
            assert!(l.x + w <= l.width);
            assert!(l.y + h + l.footer <= l.height + 1);
            if ratio == Ratio::Square {
                assert_eq!(l.width, l.height);
            }
        }
    }
}
#[test]
fn row_spans_match_the_original_pixel_mask() {
    // Anchor the reference mask before checking every span against it.
    assert!(!inside(0, 0, 100, 100, 10));
    assert!(inside(50, 50, 100, 100, 10));
    for (w, h) in [(1, 1), (2, 3), (17, 8), (80, 60)] {
        for radius in [0, 1, 2, 8, 100] {
            for y in 0..h {
                let inset = row_inset(y, w, h, radius);
                for x in 0..w {
                    assert_eq!(x >= inset && x < w - inset, inside(x, y, w, h, radius));
                }
            }
        }
    }
}
#[test]
fn small_shadow_mask_remains_close_to_full_resolution_reference() {
    let settings = RenderSettings::default();
    let layout = layout(1160, 772, &settings);
    let radius = 15;
    let mut reference = RgbaImage::new(layout.width, layout.height);
    let offset = (layout.photo_w.max(layout.photo_h) / 180).max(1);
    for y in 0..layout.photo_h {
        for x in 0..layout.photo_w {
            if inside(x, y, layout.photo_w, layout.photo_h, radius) {
                reference.put_pixel(layout.x + x, layout.y + y + offset, Rgba([0, 0, 0, 110]));
            }
        }
    }
    let scale = 480. / layout.width.max(layout.height) as f32;
    let reference = imageops::resize(
        &reference,
        (layout.width as f32 * scale) as u32,
        (layout.height as f32 * scale) as u32,
        imageops::FilterType::Triangle,
    );
    let reference = imageops::blur(&reference, 1160. / 65. * scale);
    let reference = imageops::resize(
        &reference,
        layout.width,
        layout.height,
        imageops::FilterType::Triangle,
    );
    let compact = shadow_mask(&layout, radius);
    assert!(compact.width().max(compact.height()) <= 480);
    let optimized = upsample_gray(&compact, layout.width, layout.height);
    let difference = reference
        .pixels()
        .zip(optimized.pixels())
        .map(|(a, b)| u64::from(a[3].abs_diff(b[0])))
        .sum::<u64>();
    assert!(difference as f64 / (layout.width as f64 * layout.height as f64) < 1.5);
}

#[test]
fn export_layout_fits_max_edge_precisely_across_ratios_and_edge_cases() {
    for (w, h) in [
        (6000, 4000),
        (1536, 1037),
        (1536, 1140),
        (600, 400),
        (160, 100),
        (17, 8),
        (1, 10000),
        (10000, 1),
    ] {
        for ratio in [
            Ratio::Auto,
            Ratio::Square,
            Ratio::Landscape,
            Ratio::Portrait,
            Ratio::Wide,
        ] {
            for max_edge in [0, 117, 200, 205, 1000, 2048] {
                let mut settings = RenderSettings {
                    style: StyleSettings {
                        ratio,
                        ..Default::default()
                    },
                    max_edge,
                    ..RenderSettings::default()
                };
                settings.normalize();
                let l = export_layout(w, h, &settings);
                if max_edge == 0 {
                    assert_eq!(l, layout(w, h, &settings));
                } else {
                    assert!(
                        l.width.max(l.height) <= max_edge,
                        "w={w} h={h} ratio={ratio:?} max_edge={max_edge} got {}x{}",
                        l.width,
                        l.height
                    );
                }
                assert!(l.photo_w <= w && l.photo_h <= h);
                assert!(l.x + l.photo_w <= l.width);
                assert!(l.y + l.photo_h <= l.height);
                if ratio == Ratio::Square {
                    assert_eq!(l.width, l.height);
                }
            }
        }
    }

    // (6000, 4000) with default margins and max_edge=2048 previously rounded to 2049x1384.
    let mut overshoot = RenderSettings {
        max_edge: 2048,
        ..RenderSettings::default()
    };
    overshoot.normalize();
    let fitted = export_layout(6000, 4000, &overshoot);
    assert_eq!(fitted.width, 2048);
    assert!(fitted.height <= 2048);

    // (600, 400) with max_edge=205 previously rounded to 206x139; compose must match export_layout directly.
    let mut compose_settings = RenderSettings {
        style: StyleSettings {
            background: Background::Solid,
            shadow: false,
            title: String::new(),
            subtitle: String::new(),
            ..Default::default()
        },
        max_edge: 205,
        ..RenderSettings::default()
    };
    compose_settings.normalize();
    let expected_layout = export_layout(600, 400, &compose_settings);
    assert!(expected_layout.width <= 205 && expected_layout.height <= 205);
    let photo = Photo {
        image: DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            600,
            400,
            image::Rgb([80, 120, 160]),
        )),
        fields: Default::default(),
    };
    let mut engine = Engine::default();
    let composed = engine.compose(&photo, &compose_settings, false).unwrap();
    assert_eq!(
        composed.dimensions(),
        (expected_layout.width, expected_layout.height)
    );

    // Extreme tiny max_edge still falls back cleanly without exceeding max_edge.
    let tiny_settings = RenderSettings {
        max_edge: 1,
        ..compose_settings
    };
    let tiny = engine.compose(&photo, &tiny_settings, false).unwrap();
    assert_eq!(tiny.dimensions(), (1, 1));
}

#[test]
fn original_size_export_preserves_exact_pixels_without_degradation() {
    let source = RgbaImage::from_fn(121, 83, |x, y| {
        let checker = ((x + y) % 2) as u8 * 255;
        Rgba([checker, (x * 13 % 256) as u8, (y * 17 % 256) as u8, 255])
    });
    let photo = Photo {
        image: DynamicImage::ImageRgba8(source.clone()),
        fields: Default::default(),
    };
    let settings = RenderSettings {
        style: StyleSettings {
            background: Background::Solid,
            padding: 0,
            horizontal_padding: Some(0),
            footer: 0,
            radius: 0,
            shadow: false,
            title: String::new(),
            subtitle: String::new(),
            ..Default::default()
        },
        max_edge: 0,
        ..RenderSettings::default()
    };
    let mut engine = Engine::default();
    let composed = engine.compose(&photo, &settings, false).unwrap();
    assert_eq!(composed, source);
}

#[test]
fn opaque_shadow_blend_matches_image_blend_behavior() {
    for c in 0u8..=255 {
        for alpha in 1u8..=255 {
            let mut fast = [c, c, c, 255];
            blend_black_over_opaque(&mut fast, alpha);
            let mut reference = Rgba([c, c, c, 255]);
            reference.blend(&Rgba([0, 0, 0, alpha]));
            assert_eq!(fast[3], 255);
            assert!(
                fast[0] >= reference[0] && fast[0] - reference[0] <= 1,
                "c={c}, alpha={alpha}, fast={}, ref={}",
                fast[0],
                reference[0]
            );
            // Only exact integer multiples of 255 can differ by 1 due to f32 truncation underflow.
            let product = u32::from(c) * u32::from(255 - alpha);
            if product % 255 != 0 {
                assert_eq!(fast[0], reference[0], "c={c}, alpha={alpha}");
            }
        }
    }
    let mut full_shadow = [200, 150, 100, 255];
    blend_black_over_opaque(&mut full_shadow, 255);
    assert_eq!(full_shadow, [0, 0, 0, 255]);

    // Translucent canvas pixel continues to use generic Rgba::blend.
    let mut translucent = [200, 150, 100, 128];
    let mut expected = Rgba(translucent);
    expected.blend(&Rgba([0, 0, 0, 110]));
    if translucent[3] == 255 {
        blend_black_over_opaque(&mut translucent, 110);
    } else {
        Rgba::from_slice_mut(&mut translucent).blend(&Rgba([0, 0, 0, 110]));
    }
    assert_eq!(translucent, expected.0);
}

#[test]
fn bgra_cached_preview_matches_swapped_rgba_bit_for_bit_across_effects_captions_and_logos() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-output")
        .join(format!(
            "bgra-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let logo = directory.join("logo.png");
    RgbaImage::from_fn(24, 24, |x, y| {
        Rgba([
            (x * 10) as u8,
            (y * 10) as u8,
            220,
            if x < 12 { 140 } else { 255 },
        ])
    })
    .save(&logo)
    .unwrap();

    let rgb_photo = Arc::new(Photo {
        image: DynamicImage::ImageRgb8(image::RgbImage::from_fn(320, 200, |x, y| {
            image::Rgb([(x * 3 % 256) as u8, (y * 5 % 256) as u8, 210])
        })),
        fields: [("camera".into(), "Nikon Z8".into())].into(),
    });
    let rgba_photo = cached_photo();

    let mut rgba_engine = Engine::default();
    let mut bgra_engine = Engine::default();
    for photo in [&rgb_photo, &rgba_photo] {
        for background in [Background::Solid, Background::Blur] {
            for shadow in [false, true] {
                let mut settings = RenderSettings {
                    style: StyleSettings {
                        background,
                        shadow,
                        radius: 6,
                        footer: 14,
                        color: [30, 80, 190],
                        text_color: [240, 120, 40],
                        title: "{camera}".into(),
                        subtitle: "50mm f/1.8".into(),
                        logo: Some(logo.clone()),
                        ..Default::default()
                    },
                    ..RenderSettings::default()
                };
                let mut expected = rgba_engine
                    .compose_cached_preview(photo, &settings, (300, 300))
                    .unwrap();
                for px in expected.as_mut().as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                let actual = bgra_engine
                    .compose_cached_preview_bgra(photo, &settings, (300, 300))
                    .unwrap();
                assert_eq!(actual, expected, "bg={background:?} shadow={shadow}");

                // Editing captions must reuse the cached BGRA base and still match bit-for-bit.
                settings.style.title = "Edited Caption".into();
                let mut expected_edit = rgba_engine
                    .compose_cached_preview(photo, &settings, (300, 300))
                    .unwrap();
                for px in expected_edit.as_mut().as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                let actual_edit = bgra_engine
                    .compose_cached_preview_bgra(photo, &settings, (300, 300))
                    .unwrap();
                assert_base_reused(&bgra_engine);
                assert_eq!(actual_edit, expected_edit);
            }
        }
    }

    // Switching channel orders on the same Engine must never reuse the opposite format's base.
    let settings = RenderSettings::default();
    let mut expected_bgra = bgra_engine
        .compose_cached_preview(&rgb_photo, &settings, (300, 300))
        .unwrap();
    for px in expected_bgra.as_mut().as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let switched = bgra_engine
        .compose_cached_preview_bgra(&rgb_photo, &settings, (300, 300))
        .unwrap();
    assert_eq!(switched, expected_bgra);

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn compose_export_rgb_matches_compose_rgba_bit_for_bit_and_preserves_translucent_blur() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-output")
        .join(format!(
            "export-rgb-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let logo = directory.join("logo.png");
    RgbaImage::from_fn(24, 24, |x, y| {
        Rgba([220, (x * 8) as u8, (y * 8) as u8, 160])
    })
    .save(&logo)
    .unwrap();

    let rgb_photo = Photo {
        image: DynamicImage::ImageRgb8(image::RgbImage::from_fn(240, 160, |x, y| {
            image::Rgb([(x * 5 % 256) as u8, (y * 7 % 256) as u8, 190])
        })),
        fields: [("camera".into(), "Nikon Z8".into())].into(),
    };
    let rgba_photo = Photo {
        image: DynamicImage::ImageRgba8(RgbaImage::from_fn(240, 160, |x, y| {
            Rgba([
                (x * 5 % 256) as u8,
                (y * 7 % 256) as u8,
                190,
                if (x + y) % 2 == 0 { 140 } else { 255 },
            ])
        })),
        fields: [("camera".into(), "Nikon Z8".into())].into(),
    };

    let mut engine = Engine::default();
    for (is_rgb, photo) in [(true, &rgb_photo), (false, &rgba_photo)] {
        for background in [Background::Solid, Background::Blur] {
            for shadow in [false, true] {
                for max_edge in [0, 150] {
                    let settings = RenderSettings {
                        style: StyleSettings {
                            background,
                            shadow,
                            radius: 6,
                            footer: 12,
                            color: [40, 90, 150],
                            text_color: [240, 200, 90],
                            title: "{camera}".into(),
                            subtitle: "50mm".into(),
                            logo: Some(logo.clone()),
                            ..Default::default()
                        },
                        max_edge,
                        ..RenderSettings::default()
                    };
                    let rgba = engine.compose(photo, &settings, false).unwrap();
                    let exported = engine.compose_export(photo, &settings, false).unwrap();
                    match (is_rgb, background, exported) {
                        (false, Background::Blur, ExportCanvas::Rgba(actual)) => {
                            assert_eq!(actual, rgba);
                        }
                        (_, _, ExportCanvas::Rgb(actual)) => {
                            assert_eq!(actual.dimensions(), rgba.dimensions());
                            for (rgb_px, rgba_px) in actual
                                .as_raw()
                                .as_chunks::<3>()
                                .0
                                .iter()
                                .zip(rgba.as_raw().as_chunks::<4>().0)
                            {
                                // `image::Rgba::blend` truncates `f32` alpha back to `u8`,
                                // which can yield 254 when blending over an opaque 255 pixel.
                                assert!(rgba_px[3] >= 254);
                                assert_eq!(rgb_px, &rgba_px[..3]);
                            }
                        }
                        _ => panic!(
                            "Unexpected ExportCanvas variant for is_rgb={is_rgb}, background={background:?}"
                        ),
                    }
                }
            }
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

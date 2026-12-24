use crate::tr;
mod base;
mod caption;
mod effects;
mod export;
mod layout;
mod logo;
mod photo;
mod preview;
mod resize;

pub(crate) use export::export_profiled_in_batch;
pub use export::{ExportReport, ExportTimings, encode_jpeg, export, export_profiled, jpeg_backend};
pub(crate) use layout::export_layout;
pub use layout::{Layout, layout};
pub use photo::{Photo, load, load_preview};
pub(crate) use photo::{input_info, validate_input_size};
pub use preview::PreviewCache;

use crate::settings::RenderSettings;
use anyhow::{Result, bail};
use image::{RgbImage, RgbaImage};
use resize::Filter;
use std::{
    io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChannelOrder {
    Rgba,
    Bgra,
}

pub(super) enum ExportCanvas {
    Rgb(RgbImage),
    Rgba(RgbaImage),
}

impl ExportCanvas {
    pub(super) fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgb(img) => img.dimensions(),
            Self::Rgba(img) => img.dimensions(),
        }
    }
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = path.metadata()?;
        Ok(Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    fn is_reliable(&self) -> bool {
        self.modified.is_some()
    }
}

/// Preview stages may overlap; their durations must not be summed as wall time.
#[derive(Clone, Debug, Default)]
pub struct ComposeTimings {
    pub resize: Duration,
    pub background: Duration,
    pub shadow: Duration,
    pub photograph: Duration,
    pub text: Duration,
}
#[derive(Default)]
pub struct Engine {
    captions: caption::CaptionRenderer,
    timings: ComposeTimings,
    preview_base: Option<preview::CachedBase>,
}
impl Engine {
    /// Render for the physical pixels available to the preview, independent of export size.
    pub fn compose_preview(
        &mut self,
        photo: &Photo,
        settings: &RenderSettings,
        viewport: (u32, u32),
    ) -> Result<RgbaImage> {
        self.compose_preview_inner(photo, settings, viewport, None, ChannelOrder::Rgba)
    }

    /// Reuse a bounded, caption-free base for an immutable decoded preview photo.
    /// Switching photos or changing base geometry/effects replaces the single entry.
    pub fn compose_cached_preview(
        &mut self,
        photo: &Arc<Photo>,
        settings: &RenderSettings,
        viewport: (u32, u32),
    ) -> Result<RgbaImage> {
        self.compose_preview_inner(photo, settings, viewport, Some(photo), ChannelOrder::Rgba)
    }

    /// Same as `compose_cached_preview`, emitting GPUI-ready BGRA pixels directly without a swap pass.
    pub fn compose_cached_preview_bgra(
        &mut self,
        photo: &Arc<Photo>,
        settings: &RenderSettings,
        viewport: (u32, u32),
    ) -> Result<RgbaImage> {
        self.compose_preview_inner(photo, settings, viewport, Some(photo), ChannelOrder::Bgra)
    }

    fn compose_preview_inner(
        &mut self,
        photo: &Photo,
        settings: &RenderSettings,
        viewport: (u32, u32),
        source: Option<&Arc<Photo>>,
        order: ChannelOrder,
    ) -> Result<RgbaImage> {
        anyhow::ensure!(
            viewport.0 > 0 && viewport.1 > 0,
            tr!("errors.viewport_size")
        );
        let pixels = self.compose_at_edge(photo, settings, Some(viewport), source, order)?;
        // Only exceptionally tiny viewports cannot contain even a 1 px photo and its frame.
        if pixels.width() > viewport.0 || pixels.height() > viewport.1 {
            Ok(resize::fit_rgba8(
                &pixels,
                viewport.0,
                viewport.1,
                Filter::Lanczos3,
            ))
        } else {
            Ok(pixels)
        }
    }

    pub fn compose(
        &mut self,
        photo: &Photo,
        settings: &RenderSettings,
        preview: bool,
    ) -> Result<RgbaImage> {
        self.compose_at_edge(
            photo,
            settings,
            preview.then_some((1400, 1400)),
            None,
            ChannelOrder::Rgba,
        )
    }

    pub(super) fn compose_export(
        &mut self,
        photo: &Photo,
        settings: &RenderSettings,
        parallel: bool,
    ) -> Result<ExportCanvas> {
        self.timings = ComposeTimings::default();
        let stage = Instant::now();
        let mut s = settings.clone();
        s.normalize();
        self.captions.prepare_font(s.style.font.as_deref())?;
        let l = export_layout(photo.image.width(), photo.image.height(), &s);
        let (w, h) = (l.photo_w, l.photo_h);
        if u64::from(l.width) * u64::from(l.height) > 120_000_000 {
            bail!(tr!("errors.output_limit"));
        }
        self.preview_base = None;
        let setup = stage.elapsed();
        let layers = base::prepare(photo, &s, &l, parallel);
        self.timings = layers.timings.clone();
        self.timings.resize += setup;
        let radius = (w.min(h) as f32 * s.style.radius as f32 / 100.).round() as u32;
        let mut canvas = layers.compose_export(&l, radius, parallel, &mut self.timings);
        let stage = Instant::now();
        self.captions.draw_export(photo, &s, &l, &mut canvas)?;
        self.timings.text = stage.elapsed();
        let (cw, ch) = canvas.dimensions();
        if s.max_edge > 0 && cw.max(ch) > s.max_edge {
            canvas = match canvas {
                ExportCanvas::Rgb(rgb) => ExportCanvas::Rgb(resize::fit_rgb8(
                    &rgb,
                    s.max_edge,
                    s.max_edge,
                    Filter::Lanczos3,
                )),
                ExportCanvas::Rgba(rgba) => ExportCanvas::Rgba(resize::fit_rgba8(
                    &rgba,
                    s.max_edge,
                    s.max_edge,
                    Filter::Lanczos3,
                )),
            };
        }
        Ok(canvas)
    }

    fn compose_at_edge(
        &mut self,
        photo: &Photo,
        settings: &RenderSettings,
        preview_viewport: Option<(u32, u32)>,
        source: Option<&Arc<Photo>>,
        order: ChannelOrder,
    ) -> Result<RgbaImage> {
        self.timings = ComposeTimings::default();
        let stage = Instant::now();
        let mut s = settings.clone();
        s.normalize();
        self.captions.prepare_font(s.style.font.as_deref())?;
        let l = if let Some(viewport) = preview_viewport {
            layout::preview_layout(photo.image.width(), photo.image.height(), &s, viewport)
        } else {
            export_layout(photo.image.width(), photo.image.height(), &s)
        };
        let (w, h) = (l.photo_w, l.photo_h);
        if u64::from(l.width) * u64::from(l.height) > 120_000_000 {
            bail!(tr!("errors.output_limit"));
        }
        let key = preview::BaseKey::new(&l, &s, order);
        let cached = source.and_then(|source| {
            self.preview_base
                .as_ref()
                .filter(|base| Arc::ptr_eq(source, &base.photo) && base.key == key)
        });
        let mut canvas = if let Some(base) = cached {
            base.pixels.clone()
        } else {
            // Release obsolete buffers before allocating their replacement. Export never caches.
            self.preview_base = None;
            let setup = stage.elapsed();
            let layers = base::prepare(photo, &s, &l, true);
            self.timings = layers.timings.clone();
            self.timings.resize += setup;
            let radius = (w.min(h) as f32 * s.style.radius as f32 / 100.).round() as u32;
            let canvas = layers.compose(&l, radius, order, true, &mut self.timings);
            if let Some(source) = source.filter(|_| canvas.as_raw().len() <= preview::BASE_BUDGET) {
                self.preview_base = Some(preview::CachedBase {
                    photo: source.clone(),
                    key,
                    pixels: canvas.clone(),
                });
            }
            canvas
        };
        let stage = Instant::now();
        self.captions.draw(photo, &s, &l, &mut canvas, order)?;
        self.timings.text = stage.elapsed();
        if preview_viewport.is_none()
            && s.max_edge > 0
            && canvas.width().max(canvas.height()) > s.max_edge
        {
            // Only exceptionally tiny max_edge values cannot contain even a 1 px photo and its frame.
            canvas = resize::fit_rgba8(&canvas, s.max_edge, s.max_edge, Filter::Lanczos3);
        }
        Ok(canvas)
    }
}

/// Fast integer src-over blending of `[0, 0, 0, alpha]` over an opaque pixel (`pixel[3] == 255`),
/// matching `image::Rgba::blend`'s truncating integer conversion.
#[inline]
pub(super) fn blend_black_over_opaque(pixel: &mut [u8; 4], alpha: u8) {
    let keep = u32::from(255 - alpha);
    for channel in &mut pixel[..3] {
        *channel = (u32::from(*channel) * keep / 255) as u8;
    }
}

#[inline]
pub(super) fn blend_black_over_opaque_rgb(pixel: &mut [u8; 3], alpha: u8) {
    let keep = u32::from(255 - alpha);
    for channel in pixel {
        *channel = (u32::from(*channel) * keep / 255) as u8;
    }
}

#[cfg(test)]
mod tests;

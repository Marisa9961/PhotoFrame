use super::{
    ChannelOrder, ComposeTimings, ExportCanvas, Layout, Photo, blend_black_over_opaque,
    blend_black_over_opaque_rgb,
    effects::{effect_dimensions, row_inset, shadow_mask},
    resize::{self, Filter},
};
use crate::settings::{Background, RenderSettings};
use image::{DynamicImage, GrayImage, Pixel, RgbImage, Rgba, RgbaImage, imageops};
use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

const WEIGHT_SHIFT: u32 = 8;
const WEIGHT_SCALE: u32 = 1 << WEIGHT_SHIFT;
const ROUND_BIAS: u32 = 1 << (WEIGHT_SHIFT * 2 - 1);
const ROW_PARALLEL_PIXELS: u64 = 512 * 512;
const BAND_ROWS: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Foreground<'a> {
    BorrowedRgb(&'a RgbImage),
    BorrowedRgba(&'a RgbaImage),
    OwnedRgb(RgbImage),
    OwnedRgba(RgbaImage),
}

enum ForegroundRef<'a> {
    Rgb(&'a RgbImage),
    Rgba(&'a RgbaImage),
}

impl Foreground<'_> {
    fn as_ref(&self) -> ForegroundRef<'_> {
        match self {
            Self::BorrowedRgb(img) => ForegroundRef::Rgb(img),
            Self::OwnedRgb(img) => ForegroundRef::Rgb(img),
            Self::BorrowedRgba(img) => ForegroundRef::Rgba(img),
            Self::OwnedRgba(img) => ForegroundRef::Rgba(img),
        }
    }

    pub(super) fn is_opaque(&self) -> bool {
        match self.as_ref() {
            ForegroundRef::Rgb(_) => true,
            ForegroundRef::Rgba(img) => img
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[3] == 255),
        }
    }

    fn write_span_rgba(
        &self,
        y: u32,
        x_start: u32,
        x_end: u32,
        opaque: bool,
        order: ChannelOrder,
        dst: &mut [u8],
    ) {
        let len = (x_end - x_start) as usize;
        if len == 0 {
            return;
        }
        debug_assert_eq!(dst.len(), len * 4);
        match (self.as_ref(), order) {
            (ForegroundRef::Rgb(img), ChannelOrder::Rgba) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 3;
                let src = &img.as_raw()[row_off..row_off + len * 3];
                for (out, rgb) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<3>().0)
                {
                    *out = [rgb[0], rgb[1], rgb[2], 255];
                }
            }
            (ForegroundRef::Rgb(img), ChannelOrder::Bgra) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 3;
                let src = &img.as_raw()[row_off..row_off + len * 3];
                for (out, rgb) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<3>().0)
                {
                    *out = [rgb[2], rgb[1], rgb[0], 255];
                }
            }
            (ForegroundRef::Rgba(img), ChannelOrder::Rgba) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 4;
                let src = &img.as_raw()[row_off..row_off + len * 4];
                if opaque {
                    dst.copy_from_slice(src);
                } else {
                    for (pixel, source) in dst
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        Rgba::from_slice_mut(pixel).blend(Rgba::from_slice(source));
                    }
                }
            }
            (ForegroundRef::Rgba(img), ChannelOrder::Bgra) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 4;
                let src = &img.as_raw()[row_off..row_off + len * 4];
                if opaque {
                    for (pixel, source) in dst
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        *pixel = [source[2], source[1], source[0], source[3]];
                    }
                } else {
                    for (pixel, source) in dst
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        Rgba::from_slice_mut(pixel)
                            .blend(&Rgba([source[2], source[1], source[0], source[3]]));
                    }
                }
            }
        }
    }

    fn write_span_rgb(&self, y: u32, x_start: u32, x_end: u32, opaque: bool, dst: &mut [u8]) {
        let len = (x_end - x_start) as usize;
        if len == 0 {
            return;
        }
        debug_assert_eq!(dst.len(), len * 3);
        match self.as_ref() {
            ForegroundRef::Rgb(img) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 3;
                dst.copy_from_slice(&img.as_raw()[row_off..row_off + len * 3]);
            }
            ForegroundRef::Rgba(img) => {
                let row_off = (y as usize * img.width() as usize + x_start as usize) * 4;
                let src = &img.as_raw()[row_off..row_off + len * 4];
                if opaque {
                    for (out, source) in dst
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        *out = [source[0], source[1], source[2]];
                    }
                } else {
                    for (pixel, source) in dst
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        let mut blended = Rgba([pixel[0], pixel[1], pixel[2], 255]);
                        blended.blend(Rgba::from_slice(source));
                        *pixel = [blended[0], blended[1], blended[2]];
                    }
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Backdrop {
    Solid([u8; 4]),
    BlurRgb(RgbImage),
    BlurRgba(RgbaImage),
}

impl Backdrop {
    fn swap_rb(&mut self) {
        match self {
            Self::Solid(color) => color.swap(0, 2),
            Self::BlurRgb(img) => {
                for px in img.as_mut().as_chunks_mut::<3>().0 {
                    px.swap(0, 2);
                }
            }
            Self::BlurRgba(img) => {
                for px in img.as_mut().as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
            }
        }
    }
}

pub(super) struct Layers<'a> {
    pub foreground: Foreground<'a>,
    pub backdrop: Backdrop,
    pub shadow: Option<GrayImage>,
    pub timings: ComposeTimings,
}

impl Layers<'_> {
    /// Fuse backdrop upsampling, shadow blending, and foreground placement into a single pass,
    /// skipping backdrop/shadow work inside opaque photo spans.
    pub(super) fn compose(
        mut self,
        layout: &Layout,
        radius: u32,
        order: ChannelOrder,
        parallel: bool,
        timings: &mut ComposeTimings,
    ) -> RgbaImage {
        let stage = Instant::now();
        if order == ChannelOrder::Bgra {
            self.backdrop.swap_rb();
        }
        let row_bytes = layout.width as usize * 4;
        let mut raw = vec![0u8; row_bytes * layout.height as usize];
        let opaque = self.foreground.is_opaque();
        let plan = BackdropPlan::new(&self.backdrop, self.shadow.as_ref(), layout);

        if let Some(pool) = row_parallel_pool(layout, parallel) {
            timings.background += stage.elapsed();
            let stage = Instant::now();
            let foreground = &self.foreground;
            pool.install(|| {
                raw.par_chunks_mut(row_bytes * BAND_ROWS)
                    .enumerate()
                    .for_each_init(
                        || plan.new_scratch(),
                        |scratch, (chunk_idx, band)| {
                            let y_start = (chunk_idx * BAND_ROWS) as u32;
                            for (dy, row) in band.chunks_exact_mut(row_bytes).enumerate() {
                                compose_row_rgba(
                                    y_start + dy as u32,
                                    row,
                                    layout,
                                    radius,
                                    opaque,
                                    order,
                                    foreground,
                                    &plan,
                                    scratch,
                                );
                            }
                        },
                    );
            });
            timings.photograph += stage.elapsed();
        } else {
            let mut scratch = plan.new_scratch();
            for y in 0..layout.y {
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                plan.prepare_row(y, &mut scratch);
                plan.fill_span_rgba(row, 0, layout.width as usize, &scratch);
            }
            timings.background += stage.elapsed();

            let stage = Instant::now();
            for py in 0..layout.photo_h {
                let y = layout.y + py;
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                compose_photo_row_rgba(
                    y,
                    py,
                    row,
                    layout,
                    radius,
                    opaque,
                    order,
                    &self.foreground,
                    &plan,
                    &mut scratch,
                );
            }
            timings.photograph += stage.elapsed();

            let stage = Instant::now();
            for y in (layout.y + layout.photo_h)..layout.height {
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                plan.prepare_row(y, &mut scratch);
                plan.fill_span_rgba(row, 0, layout.width as usize, &scratch);
            }
            timings.background += stage.elapsed();
        }

        RgbaImage::from_raw(layout.width, layout.height, raw)
            .expect("canvas buffer length matches layout dimensions")
    }

    /// Emit a compact 3-channel `RgbImage` when the backdrop guarantees an opaque canvas,
    /// avoiding alpha-byte expansion during composition and `rgba_to_rgb` copies on PNG/WebP export.
    pub(super) fn compose_export(
        self,
        layout: &Layout,
        radius: u32,
        parallel: bool,
        timings: &mut ComposeTimings,
    ) -> ExportCanvas {
        if matches!(self.backdrop, Backdrop::Solid(_) | Backdrop::BlurRgb(_)) {
            ExportCanvas::Rgb(self.compose_rgb(layout, radius, parallel, timings))
        } else {
            ExportCanvas::Rgba(self.compose(layout, radius, ChannelOrder::Rgba, parallel, timings))
        }
    }

    fn compose_rgb(
        self,
        layout: &Layout,
        radius: u32,
        parallel: bool,
        timings: &mut ComposeTimings,
    ) -> RgbImage {
        let stage = Instant::now();
        let row_bytes = layout.width as usize * 3;
        let mut raw = vec![0u8; row_bytes * layout.height as usize];
        let opaque = self.foreground.is_opaque();
        let plan = BackdropPlan::new(&self.backdrop, self.shadow.as_ref(), layout);

        if let Some(pool) = row_parallel_pool(layout, parallel) {
            timings.background += stage.elapsed();
            let stage = Instant::now();
            let foreground = &self.foreground;
            pool.install(|| {
                raw.par_chunks_mut(row_bytes * BAND_ROWS)
                    .enumerate()
                    .for_each_init(
                        || plan.new_scratch(),
                        |scratch, (chunk_idx, band)| {
                            let y_start = (chunk_idx * BAND_ROWS) as u32;
                            for (dy, row) in band.chunks_exact_mut(row_bytes).enumerate() {
                                compose_row_rgb(
                                    y_start + dy as u32,
                                    row,
                                    layout,
                                    radius,
                                    opaque,
                                    foreground,
                                    &plan,
                                    scratch,
                                );
                            }
                        },
                    );
            });
            timings.photograph += stage.elapsed();
        } else {
            let mut scratch = plan.new_scratch();
            for y in 0..layout.y {
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                plan.prepare_row(y, &mut scratch);
                plan.fill_span_rgb(row, 0, layout.width as usize, &scratch);
            }
            timings.background += stage.elapsed();

            let stage = Instant::now();
            for py in 0..layout.photo_h {
                let y = layout.y + py;
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                compose_photo_row_rgb(
                    y,
                    py,
                    row,
                    layout,
                    radius,
                    opaque,
                    &self.foreground,
                    &plan,
                    &mut scratch,
                );
            }
            timings.photograph += stage.elapsed();

            let stage = Instant::now();
            for y in (layout.y + layout.photo_h)..layout.height {
                let row = &mut raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
                plan.prepare_row(y, &mut scratch);
                plan.fill_span_rgb(row, 0, layout.width as usize, &scratch);
            }
            timings.background += stage.elapsed();
        }

        RgbImage::from_raw(layout.width, layout.height, raw)
            .expect("RGB canvas buffer length matches layout dimensions")
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_row_rgba(
    y: u32,
    row: &mut [u8],
    layout: &Layout,
    radius: u32,
    opaque: bool,
    order: ChannelOrder,
    foreground: &Foreground<'_>,
    plan: &BackdropPlan<'_>,
    scratch: &mut RowScratch,
) {
    if y < layout.y || y >= layout.y + layout.photo_h {
        plan.prepare_row(y, scratch);
        plan.fill_span_rgba(row, 0, layout.width as usize, scratch);
    } else {
        compose_photo_row_rgba(
            y,
            y - layout.y,
            row,
            layout,
            radius,
            opaque,
            order,
            foreground,
            plan,
            scratch,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_photo_row_rgba(
    y: u32,
    py: u32,
    row: &mut [u8],
    layout: &Layout,
    radius: u32,
    opaque: bool,
    order: ChannelOrder,
    foreground: &Foreground<'_>,
    plan: &BackdropPlan<'_>,
    scratch: &mut RowScratch,
) {
    let (w, h) = (layout.photo_w, layout.photo_h);
    let inset = row_inset(py, w, h, radius);
    let left_end = (layout.x + inset) as usize;
    let right_start = (layout.x + w - inset) as usize;
    if opaque {
        if left_end > 0 || right_start < layout.width as usize {
            plan.prepare_row(y, scratch);
            if left_end > 0 {
                plan.fill_span_rgba(&mut row[..left_end * 4], 0, left_end, scratch);
            }
            if right_start < layout.width as usize {
                plan.fill_span_rgba(
                    &mut row[right_start * 4..],
                    right_start,
                    layout.width as usize,
                    scratch,
                );
            }
        }
        foreground.write_span_rgba(
            py,
            inset,
            w - inset,
            true,
            order,
            &mut row[left_end * 4..right_start * 4],
        );
    } else {
        plan.prepare_row(y, scratch);
        plan.fill_span_rgba(row, 0, layout.width as usize, scratch);
        foreground.write_span_rgba(
            py,
            inset,
            w - inset,
            false,
            order,
            &mut row[left_end * 4..right_start * 4],
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_row_rgb(
    y: u32,
    row: &mut [u8],
    layout: &Layout,
    radius: u32,
    opaque: bool,
    foreground: &Foreground<'_>,
    plan: &BackdropPlan<'_>,
    scratch: &mut RowScratch,
) {
    if y < layout.y || y >= layout.y + layout.photo_h {
        plan.prepare_row(y, scratch);
        plan.fill_span_rgb(row, 0, layout.width as usize, scratch);
    } else {
        compose_photo_row_rgb(
            y,
            y - layout.y,
            row,
            layout,
            radius,
            opaque,
            foreground,
            plan,
            scratch,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_photo_row_rgb(
    y: u32,
    py: u32,
    row: &mut [u8],
    layout: &Layout,
    radius: u32,
    opaque: bool,
    foreground: &Foreground<'_>,
    plan: &BackdropPlan<'_>,
    scratch: &mut RowScratch,
) {
    let (w, h) = (layout.photo_w, layout.photo_h);
    let inset = row_inset(py, w, h, radius);
    let left_end = (layout.x + inset) as usize;
    let right_start = (layout.x + w - inset) as usize;
    if opaque {
        if left_end > 0 || right_start < layout.width as usize {
            plan.prepare_row(y, scratch);
            if left_end > 0 {
                plan.fill_span_rgb(&mut row[..left_end * 3], 0, left_end, scratch);
            }
            if right_start < layout.width as usize {
                plan.fill_span_rgb(
                    &mut row[right_start * 3..],
                    right_start,
                    layout.width as usize,
                    scratch,
                );
            }
        }
        foreground.write_span_rgb(
            py,
            inset,
            w - inset,
            true,
            &mut row[left_end * 3..right_start * 3],
        );
    } else {
        plan.prepare_row(y, scratch);
        plan.fill_span_rgb(row, 0, layout.width as usize, scratch);
        foreground.write_span_rgb(
            py,
            inset,
            w - inset,
            false,
            &mut row[left_end * 3..right_start * 3],
        );
    }
}

#[derive(Clone, Copy)]
struct BilinearTap {
    i0: u32,
    i1: u32,
    w0: u16,
    w1: u16,
}

fn bilinear_taps(src_len: u32, dst_len: u32) -> Vec<BilinearTap> {
    let mut taps = Vec::with_capacity(dst_len as usize);
    if src_len <= 1 {
        taps.resize(
            dst_len as usize,
            BilinearTap {
                i0: 0,
                i1: 0,
                w0: WEIGHT_SCALE as u16,
                w1: 0,
            },
        );
        return taps;
    }
    if src_len == dst_len {
        for i in 0..dst_len {
            taps.push(BilinearTap {
                i0: i,
                i1: i,
                w0: WEIGHT_SCALE as u16,
                w1: 0,
            });
        }
        return taps;
    }
    let scale = f64::from(src_len) / f64::from(dst_len);
    let max = f64::from(src_len - 1);
    for dst in 0..dst_len {
        let pos = ((f64::from(dst) + 0.5) * scale - 0.5).clamp(0.0, max);
        let i0 = pos.floor() as u32;
        let i1 = (i0 + 1).min(src_len - 1);
        let w1 = ((pos - f64::from(i0)) * f64::from(WEIGHT_SCALE)).round() as u16;
        let w0 = WEIGHT_SCALE as u16 - w1;
        taps.push(BilinearTap { i0, i1, w0, w1 });
    }
    taps
}

enum BackdropKind<'a> {
    Solid([u8; 4]),
    SolidShadow {
        color: [u8; 4],
        shadow: &'a GrayImage,
    },
    BlurRgb(&'a RgbImage),
    BlurRgbShadow {
        bg: &'a RgbImage,
        shadow: &'a GrayImage,
    },
    BlurRgba(&'a RgbaImage),
    BlurRgbaShadow {
        bg: &'a RgbaImage,
        shadow: &'a GrayImage,
    },
}

enum RowScratch {
    None,
    Shadow(Vec<u16>),
    Rgb(Vec<[u16; 3]>),
    Rgba(Vec<[u16; 4]>),
    RgbaShadow {
        bg_v: Vec<[u16; 4]>,
        shadow_v: Vec<u16>,
    },
}

struct BackdropPlan<'a> {
    x_taps: Vec<BilinearTap>,
    y_taps: Vec<BilinearTap>,
    kind: BackdropKind<'a>,
}

impl<'a> BackdropPlan<'a> {
    fn new(backdrop: &'a Backdrop, shadow: Option<&'a GrayImage>, layout: &Layout) -> Self {
        let (dims, kind) = match (backdrop, shadow) {
            (&Backdrop::Solid(color), None) => (None, BackdropKind::Solid(color)),
            (&Backdrop::Solid(color), Some(shadow)) => (
                Some(shadow.dimensions()),
                BackdropKind::SolidShadow { color, shadow },
            ),
            (Backdrop::BlurRgb(bg), None) => (Some(bg.dimensions()), BackdropKind::BlurRgb(bg)),
            (Backdrop::BlurRgb(bg), Some(shadow)) => {
                debug_assert_eq!(bg.dimensions(), shadow.dimensions());
                (
                    Some(bg.dimensions()),
                    BackdropKind::BlurRgbShadow { bg, shadow },
                )
            }
            (Backdrop::BlurRgba(bg), None) => (Some(bg.dimensions()), BackdropKind::BlurRgba(bg)),
            (Backdrop::BlurRgba(bg), Some(shadow)) => {
                debug_assert_eq!(bg.dimensions(), shadow.dimensions());
                (
                    Some(bg.dimensions()),
                    BackdropKind::BlurRgbaShadow { bg, shadow },
                )
            }
        };
        let (x_taps, y_taps) = match dims {
            Some((src_w, src_h)) => (
                bilinear_taps(src_w, layout.width),
                bilinear_taps(src_h, layout.height),
            ),
            None => (Vec::new(), Vec::new()),
        };
        Self {
            x_taps,
            y_taps,
            kind,
        }
    }

    fn new_scratch(&self) -> RowScratch {
        match self.kind {
            BackdropKind::Solid(_) => RowScratch::None,
            BackdropKind::SolidShadow { shadow, .. } => {
                RowScratch::Shadow(vec![0; shadow.width() as usize])
            }
            BackdropKind::BlurRgb(bg) => RowScratch::Rgb(vec![[0; 3]; bg.width() as usize]),
            BackdropKind::BlurRgbShadow { bg, .. } => {
                RowScratch::Rgba(vec![[0; 4]; bg.width() as usize])
            }
            BackdropKind::BlurRgba(bg) => RowScratch::Rgba(vec![[0; 4]; bg.width() as usize]),
            BackdropKind::BlurRgbaShadow { bg, shadow } => RowScratch::RgbaShadow {
                bg_v: vec![[0; 4]; bg.width() as usize],
                shadow_v: vec![0; shadow.width() as usize],
            },
        }
    }

    fn prepare_row(&self, y: u32, scratch: &mut RowScratch) {
        let Some(&y_tap) = self.y_taps.get(y as usize) else {
            return;
        };
        let (w0, w1) = (u32::from(y_tap.w0), u32::from(y_tap.w1));
        match (&self.kind, scratch) {
            (BackdropKind::Solid(_), _) => {}
            (BackdropKind::SolidShadow { shadow, .. }, RowScratch::Shadow(shadow_v)) => {
                interp_gray_row(shadow, y_tap.i0, y_tap.i1, w0, w1, shadow_v);
            }
            (BackdropKind::BlurRgb(bg), RowScratch::Rgb(bg_v)) => {
                interp_rgb_row(bg, y_tap.i0, y_tap.i1, w0, w1, bg_v);
            }
            (BackdropKind::BlurRgbShadow { bg, shadow }, RowScratch::Rgba(packed_v)) => {
                interp_rgb_shadow_row(bg, shadow, y_tap.i0, y_tap.i1, w0, w1, packed_v);
            }
            (BackdropKind::BlurRgba(bg), RowScratch::Rgba(bg_v)) => {
                interp_rgba_row(bg, y_tap.i0, y_tap.i1, w0, w1, bg_v);
            }
            (
                BackdropKind::BlurRgbaShadow { bg, shadow },
                RowScratch::RgbaShadow { bg_v, shadow_v },
            ) => {
                interp_rgba_row(bg, y_tap.i0, y_tap.i1, w0, w1, bg_v);
                interp_gray_row(shadow, y_tap.i0, y_tap.i1, w0, w1, shadow_v);
            }
            _ => unreachable!("scratch buffer always matches BackdropPlan kind"),
        }
    }

    fn fill_span_rgba(&self, dst: &mut [u8], x_start: usize, x_end: usize, scratch: &RowScratch) {
        if x_start >= x_end {
            return;
        }
        debug_assert_eq!(dst.len(), (x_end - x_start) * 4);
        match (&self.kind, scratch) {
            (BackdropKind::Solid(color), _) => {
                for px in dst.as_chunks_mut::<4>().0 {
                    *px = *color;
                }
            }
            (BackdropKind::SolidShadow { color, .. }, RowScratch::Shadow(shadow_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<4>().0.iter_mut().zip(taps) {
                    let alpha = sample_u16(shadow_v, *tap);
                    let mut px = *color;
                    if alpha > 0 {
                        blend_black_over_opaque(&mut px, alpha);
                    }
                    *out = px;
                }
            }
            (BackdropKind::BlurRgb(_), RowScratch::Rgb(bg_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<4>().0.iter_mut().zip(taps) {
                    let p0 = bg_v[tap.i0 as usize];
                    let p1 = bg_v[tap.i1 as usize];
                    let (w0, w1) = (u32::from(tap.w0), u32::from(tap.w1));
                    *out = [
                        ((u32::from(p0[0]) * w0 + u32::from(p1[0]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[1]) * w0 + u32::from(p1[1]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[2]) * w0 + u32::from(p1[2]) * w1 + ROUND_BIAS) >> 16) as u8,
                        255,
                    ];
                }
            }
            (BackdropKind::BlurRgbShadow { .. }, RowScratch::Rgba(packed_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<4>().0.iter_mut().zip(taps) {
                    let p0 = packed_v[tap.i0 as usize];
                    let p1 = packed_v[tap.i1 as usize];
                    let (w0, w1) = (u32::from(tap.w0), u32::from(tap.w1));
                    let mut px = [
                        ((u32::from(p0[0]) * w0 + u32::from(p1[0]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[1]) * w0 + u32::from(p1[1]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[2]) * w0 + u32::from(p1[2]) * w1 + ROUND_BIAS) >> 16) as u8,
                        255,
                    ];
                    let alpha =
                        ((u32::from(p0[3]) * w0 + u32::from(p1[3]) * w1 + ROUND_BIAS) >> 16) as u8;
                    if alpha > 0 {
                        blend_black_over_opaque(&mut px, alpha);
                    }
                    *out = px;
                }
            }
            (BackdropKind::BlurRgba(_), RowScratch::Rgba(bg_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<4>().0.iter_mut().zip(taps) {
                    *out = sample_rgba(bg_v, *tap);
                }
            }
            (BackdropKind::BlurRgbaShadow { .. }, RowScratch::RgbaShadow { bg_v, shadow_v }) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<4>().0.iter_mut().zip(taps) {
                    let mut px = sample_rgba(bg_v, *tap);
                    let alpha = sample_u16(shadow_v, *tap);
                    if alpha > 0 {
                        if px[3] == 255 {
                            blend_black_over_opaque(&mut px, alpha);
                        } else {
                            Rgba::from_slice_mut(&mut px).blend(&Rgba([0, 0, 0, alpha]));
                        }
                    }
                    *out = px;
                }
            }
            _ => unreachable!("scratch buffer always matches BackdropPlan kind"),
        }
    }

    fn fill_span_rgb(&self, dst: &mut [u8], x_start: usize, x_end: usize, scratch: &RowScratch) {
        if x_start >= x_end {
            return;
        }
        debug_assert_eq!(dst.len(), (x_end - x_start) * 3);
        match (&self.kind, scratch) {
            (BackdropKind::Solid(color), _) => {
                let rgb = [color[0], color[1], color[2]];
                for px in dst.as_chunks_mut::<3>().0 {
                    *px = rgb;
                }
            }
            (BackdropKind::SolidShadow { color, .. }, RowScratch::Shadow(shadow_v)) => {
                let base = [color[0], color[1], color[2]];
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<3>().0.iter_mut().zip(taps) {
                    let alpha = sample_u16(shadow_v, *tap);
                    let mut px = base;
                    if alpha > 0 {
                        blend_black_over_opaque_rgb(&mut px, alpha);
                    }
                    *out = px;
                }
            }
            (BackdropKind::BlurRgb(_), RowScratch::Rgb(bg_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<3>().0.iter_mut().zip(taps) {
                    let p0 = bg_v[tap.i0 as usize];
                    let p1 = bg_v[tap.i1 as usize];
                    let (w0, w1) = (u32::from(tap.w0), u32::from(tap.w1));
                    *out = [
                        ((u32::from(p0[0]) * w0 + u32::from(p1[0]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[1]) * w0 + u32::from(p1[1]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[2]) * w0 + u32::from(p1[2]) * w1 + ROUND_BIAS) >> 16) as u8,
                    ];
                }
            }
            (BackdropKind::BlurRgbShadow { .. }, RowScratch::Rgba(packed_v)) => {
                let taps = &self.x_taps[x_start..x_end];
                for (out, tap) in dst.as_chunks_mut::<3>().0.iter_mut().zip(taps) {
                    let p0 = packed_v[tap.i0 as usize];
                    let p1 = packed_v[tap.i1 as usize];
                    let (w0, w1) = (u32::from(tap.w0), u32::from(tap.w1));
                    let mut px = [
                        ((u32::from(p0[0]) * w0 + u32::from(p1[0]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[1]) * w0 + u32::from(p1[1]) * w1 + ROUND_BIAS) >> 16) as u8,
                        ((u32::from(p0[2]) * w0 + u32::from(p1[2]) * w1 + ROUND_BIAS) >> 16) as u8,
                    ];
                    let alpha =
                        ((u32::from(p0[3]) * w0 + u32::from(p1[3]) * w1 + ROUND_BIAS) >> 16) as u8;
                    if alpha > 0 {
                        blend_black_over_opaque_rgb(&mut px, alpha);
                    }
                    *out = px;
                }
            }
            _ => unreachable!("compose_rgb is only called for opaque backdrops"),
        }
    }
}

#[inline]
fn sample_u16(row: &[u16], tap: BilinearTap) -> u8 {
    let v0 = u32::from(row[tap.i0 as usize]);
    let v1 = u32::from(row[tap.i1 as usize]);
    ((v0 * u32::from(tap.w0) + v1 * u32::from(tap.w1) + ROUND_BIAS) >> 16) as u8
}

#[inline]
fn sample_rgba(row: &[[u16; 4]], tap: BilinearTap) -> [u8; 4] {
    let p0 = row[tap.i0 as usize];
    let p1 = row[tap.i1 as usize];
    let (w0, w1) = (u32::from(tap.w0), u32::from(tap.w1));
    [
        ((u32::from(p0[0]) * w0 + u32::from(p1[0]) * w1 + ROUND_BIAS) >> 16) as u8,
        ((u32::from(p0[1]) * w0 + u32::from(p1[1]) * w1 + ROUND_BIAS) >> 16) as u8,
        ((u32::from(p0[2]) * w0 + u32::from(p1[2]) * w1 + ROUND_BIAS) >> 16) as u8,
        ((u32::from(p0[3]) * w0 + u32::from(p1[3]) * w1 + ROUND_BIAS) >> 16) as u8,
    ]
}

fn interp_gray_row(src: &GrayImage, y0: u32, y1: u32, w0: u32, w1: u32, out: &mut [u16]) {
    let stride = src.width() as usize;
    let raw = src.as_raw();
    let r0 = &raw[y0 as usize * stride..(y0 as usize + 1) * stride];
    let r1 = &raw[y1 as usize * stride..(y1 as usize + 1) * stride];
    for ((dst, &a), &b) in out.iter_mut().zip(r0).zip(r1) {
        *dst = (u32::from(a) * w0 + u32::from(b) * w1) as u16;
    }
}

fn interp_rgb_row(src: &RgbImage, y0: u32, y1: u32, w0: u32, w1: u32, out: &mut [[u16; 3]]) {
    let stride = src.width() as usize * 3;
    let raw = src.as_raw();
    let r0 = &raw[y0 as usize * stride..(y0 as usize + 1) * stride];
    let r1 = &raw[y1 as usize * stride..(y1 as usize + 1) * stride];
    for ((dst, a), b) in out
        .iter_mut()
        .zip(r0.as_chunks::<3>().0)
        .zip(r1.as_chunks::<3>().0)
    {
        *dst = [
            (u32::from(a[0]) * w0 + u32::from(b[0]) * w1) as u16,
            (u32::from(a[1]) * w0 + u32::from(b[1]) * w1) as u16,
            (u32::from(a[2]) * w0 + u32::from(b[2]) * w1) as u16,
        ];
    }
}

fn interp_rgb_shadow_row(
    bg: &RgbImage,
    shadow: &GrayImage,
    y0: u32,
    y1: u32,
    w0: u32,
    w1: u32,
    out: &mut [[u16; 4]],
) {
    let rgb_stride = bg.width() as usize * 3;
    let bg_raw = bg.as_raw();
    let b0 = &bg_raw[y0 as usize * rgb_stride..(y0 as usize + 1) * rgb_stride];
    let b1 = &bg_raw[y1 as usize * rgb_stride..(y1 as usize + 1) * rgb_stride];
    let sh_stride = shadow.width() as usize;
    let sh_raw = shadow.as_raw();
    let s0 = &sh_raw[y0 as usize * sh_stride..(y0 as usize + 1) * sh_stride];
    let s1 = &sh_raw[y1 as usize * sh_stride..(y1 as usize + 1) * sh_stride];
    for ((((dst, a), b), &sa), &sb) in out
        .iter_mut()
        .zip(b0.as_chunks::<3>().0)
        .zip(b1.as_chunks::<3>().0)
        .zip(s0)
        .zip(s1)
    {
        *dst = [
            (u32::from(a[0]) * w0 + u32::from(b[0]) * w1) as u16,
            (u32::from(a[1]) * w0 + u32::from(b[1]) * w1) as u16,
            (u32::from(a[2]) * w0 + u32::from(b[2]) * w1) as u16,
            (u32::from(sa) * w0 + u32::from(sb) * w1) as u16,
        ];
    }
}

fn interp_rgba_row(src: &RgbaImage, y0: u32, y1: u32, w0: u32, w1: u32, out: &mut [[u16; 4]]) {
    let stride = src.width() as usize * 4;
    let raw = src.as_raw();
    let r0 = &raw[y0 as usize * stride..(y0 as usize + 1) * stride];
    let r1 = &raw[y1 as usize * stride..(y1 as usize + 1) * stride];
    for ((dst, a), b) in out
        .iter_mut()
        .zip(r0.as_chunks::<4>().0)
        .zip(r1.as_chunks::<4>().0)
    {
        *dst = [
            (u32::from(a[0]) * w0 + u32::from(b[0]) * w1) as u16,
            (u32::from(a[1]) * w0 + u32::from(b[1]) * w1) as u16,
            (u32::from(a[2]) * w0 + u32::from(b[2]) * w1) as u16,
            (u32::from(a[3]) * w0 + u32::from(b[3]) * w1) as u16,
        ];
    }
}

#[cfg(test)]
pub(super) fn upsample_gray(src: &GrayImage, dst_w: u32, dst_h: u32) -> GrayImage {
    let x_taps = bilinear_taps(src.width(), dst_w);
    let y_taps = bilinear_taps(src.height(), dst_h);
    let mut row_v = vec![0u16; src.width() as usize];
    let mut out = GrayImage::new(dst_w, dst_h);
    let dst_w = dst_w as usize;
    for (y, row) in out.as_mut().chunks_exact_mut(dst_w).enumerate() {
        let y_tap = y_taps[y];
        interp_gray_row(
            src,
            y_tap.i0,
            y_tap.i1,
            u32::from(y_tap.w0),
            u32::from(y_tap.w1),
            &mut row_v,
        );
        for (dst, &tap) in row.iter_mut().zip(&x_taps) {
            *dst = sample_u16(&row_v, tap);
        }
    }
    out
}

pub(super) fn prepare<'a>(
    photo: &'a Photo,
    settings: &RenderSettings,
    layout: &Layout,
    parallel: bool,
) -> Layers<'a> {
    let worthwhile = u64::from(layout.width) * u64::from(layout.height) >= 256 * 256
        && (settings.style.background == Background::Blur || settings.style.shadow);
    let pool = if parallel && worthwhile {
        compose_pool()
    } else {
        None
    };
    prepare_with_pool(photo, settings, layout, pool)
}

fn row_parallel_pool(layout: &Layout, parallel: bool) -> Option<&'static ThreadPool> {
    if !parallel
        || u64::from(layout.width) * u64::from(layout.height) < ROW_PARALLEL_PIXELS
        || (layout.height as usize) < BAND_ROWS * 2
    {
        return None;
    }
    compose_pool()
}

pub(super) fn compose_pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let workers = std::thread::available_parallelism()
            .ok()?
            .get()
            .saturating_sub(1)
            .min(8);
        if workers < 2 {
            return None;
        }
        ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|index| format!("photo-compose-{index}"))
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

fn prepare_foreground<'a>(photo: &'a Photo, l: &Layout) -> Foreground<'a> {
    if photo.image.width() == l.photo_w && photo.image.height() == l.photo_h {
        match &photo.image {
            DynamicImage::ImageRgb8(rgb) => Foreground::BorrowedRgb(rgb),
            DynamicImage::ImageRgba8(rgba) => Foreground::BorrowedRgba(rgba),
            other if !other.color().has_alpha() => Foreground::OwnedRgb(other.to_rgb8()),
            other => Foreground::OwnedRgba(other.to_rgba8()),
        }
    } else if !photo.image.color().has_alpha() {
        Foreground::OwnedRgb(resize::exact_rgb8(
            &photo.image,
            l.photo_w,
            l.photo_h,
            Filter::Lanczos3,
        ))
    } else {
        Foreground::OwnedRgba(resize::exact_rgba8(
            &photo.image,
            l.photo_w,
            l.photo_h,
            Filter::Lanczos3,
        ))
    }
}

fn prepare_with_pool<'a>(
    photo: &'a Photo,
    s: &RenderSettings,
    l: &Layout,
    pool: Option<&ThreadPool>,
) -> Layers<'a> {
    let foreground = || timed(|| prepare_foreground(photo, l));
    let backdrop = || timed(|| backdrop(photo, s, l));
    let shadow = || {
        timed(|| {
            s.style.shadow.then(|| {
                let radius =
                    (l.photo_w.min(l.photo_h) as f32 * s.style.radius as f32 / 100.).round() as u32;
                shadow_mask(l, radius)
            })
        })
    };
    let ((foreground, resize), (backdrop, background), (shadow, shadow_time)) =
        if let Some(pool) = pool {
            let (foreground, (backdrop, shadow)) =
                pool.install(|| rayon::join(foreground, || rayon::join(backdrop, shadow)));
            (foreground, backdrop, shadow)
        } else {
            (foreground(), backdrop(), shadow())
        };
    Layers {
        foreground,
        backdrop,
        shadow,
        timings: ComposeTimings {
            resize,
            background,
            shadow: shadow_time,
            ..ComposeTimings::default()
        },
    }
}

fn backdrop(photo: &Photo, s: &RenderSettings, l: &Layout) -> Backdrop {
    match s.style.background {
        Background::Solid => {
            Backdrop::Solid([s.style.color[0], s.style.color[1], s.style.color[2], 255])
        }
        Background::Blur => {
            let (bg_w, bg_h) = effect_dimensions(l);
            let sigma = s.style.blur as f32 * 0.25;
            let keep = 100u32.saturating_sub(s.style.background_dim);
            if !photo.image.color().has_alpha() {
                let bg = resize::fill_rgb8(&photo.image, bg_w, bg_h);
                let mut bg = if sigma > 0. {
                    imageops::fast_blur(&bg, sigma)
                } else {
                    bg
                };
                if s.style.background_dim > 0 {
                    for pixel in bg.pixels_mut() {
                        for channel in &mut pixel.0 {
                            *channel = (u32::from(*channel) * keep / 100) as u8;
                        }
                    }
                }
                Backdrop::BlurRgb(bg)
            } else {
                let bg = resize::fill_rgba8(&photo.image, bg_w, bg_h);
                let mut bg = if sigma > 0. {
                    imageops::fast_blur(&bg, sigma)
                } else {
                    bg
                };
                if s.style.background_dim > 0 {
                    for pixel in bg.pixels_mut() {
                        for channel in &mut pixel.0[..3] {
                            *channel = (u32::from(*channel) * keep / 100) as u8;
                        }
                    }
                }
                Backdrop::BlurRgba(bg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::StyleSettings;
    use image::{DynamicImage, Rgb};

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
                    assert_eq!(parallel.backdrop, serial.backdrop);
                    assert_eq!(parallel.shadow, serial.shadow);
                }
            }
        }
    }

    #[test]
    fn original_size_foreground_borrows_without_resampling_or_copying() {
        let rgb = RgbImage::from_fn(97, 63, |x, y| {
            let hi = ((x + y) % 2) as u8 * 255;
            Rgb([hi, (x * 7 % 256) as u8, (y * 11 % 256) as u8])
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
        let rgb_photo = Photo {
            image: DynamicImage::ImageRgb8(rgb.clone()),
            fields: Default::default(),
        };
        let rgb_layers = prepare_with_pool(&rgb_photo, &settings, &layout, None);
        assert!(matches!(rgb_layers.foreground, Foreground::BorrowedRgb(_)));
        let rgba_photo = Photo {
            image: DynamicImage::ImageRgba8(rgba.clone()),
            fields: Default::default(),
        };
        let rgba_layers = prepare_with_pool(&rgba_photo, &settings, &layout, None);
        assert!(matches!(
            rgba_layers.foreground,
            Foreground::BorrowedRgba(_)
        ));
    }

    #[test]
    fn blur_background_stays_compact_and_fused_composition_preserves_uniform_color() {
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
            let Backdrop::BlurRgba(ref compact) = layers.backdrop else {
                panic!("Expected compact BlurRgba backdrop");
            };
            assert!(compact.width().max(compact.height()) <= 480);
            let mut timings = layers.timings.clone();
            let canvas = layers.compose(&layout, 0, ChannelOrder::Rgba, false, &mut timings);
            assert_eq!(canvas.dimensions(), (layout.width, layout.height));
            assert_eq!(canvas.get_pixel(0, 0).0, expected);
            assert_eq!(
                canvas.get_pixel(layout.width - 1, layout.height - 1).0,
                expected
            );
        }
    }

    #[test]
    fn fused_composition_matches_explicit_upscaled_reference_across_modes() {
        for is_rgb in [true, false] {
            let photo = if is_rgb {
                Photo {
                    image: DynamicImage::ImageRgb8(RgbImage::from_fn(600, 400, |x, y| {
                        Rgb([
                            ((x * 255) / 600) as u8,
                            ((y * 255) / 400) as u8,
                            (((x + y) * 127) / 1000) as u8,
                        ])
                    })),
                    fields: Default::default(),
                }
            } else {
                Photo {
                    image: DynamicImage::ImageRgba8(RgbaImage::from_fn(600, 400, |x, y| {
                        Rgba([
                            ((x * 255) / 600) as u8,
                            ((y * 255) / 400) as u8,
                            (((x + y) * 127) / 1000) as u8,
                            if (x + y) % 3 == 0 { 160 } else { 255 },
                        ])
                    })),
                    fields: Default::default(),
                }
            };
            for background in [Background::Solid, Background::Blur] {
                for shadow in [false, true] {
                    for radius in [0, 8] {
                        let settings = RenderSettings {
                            style: StyleSettings {
                                background,
                                shadow,
                                radius,
                                padding: 5,
                                horizontal_padding: Some(8),
                                footer: 6,
                                ..Default::default()
                            },
                            ..RenderSettings::default()
                        };
                        let layout = super::super::layout(600, 400, &settings);
                        let layers = prepare_with_pool(&photo, &settings, &layout, None);
                        let r = (layout.photo_w.min(layout.photo_h) as f32 * radius as f32 / 100.)
                            .round() as u32;

                        // Build explicit full-resolution reference from the same compact layers.
                        let mut reference = match &layers.backdrop {
                            Backdrop::Solid(c) => {
                                RgbaImage::from_pixel(layout.width, layout.height, Rgba(*c))
                            }
                            Backdrop::BlurRgb(bg) => DynamicImage::ImageRgb8(imageops::resize(
                                bg,
                                layout.width,
                                layout.height,
                                imageops::FilterType::Triangle,
                            ))
                            .to_rgba8(),
                            Backdrop::BlurRgba(bg) => imageops::resize(
                                bg,
                                layout.width,
                                layout.height,
                                imageops::FilterType::Triangle,
                            ),
                        };
                        if let Some(mask) = &layers.shadow {
                            let full_mask = imageops::resize(
                                mask,
                                layout.width,
                                layout.height,
                                imageops::FilterType::Triangle,
                            );
                            for (px, &a) in reference
                                .as_mut()
                                .as_chunks_mut::<4>()
                                .0
                                .iter_mut()
                                .zip(full_mask.as_raw())
                            {
                                if a > 0 {
                                    if px[3] == 255 {
                                        blend_black_over_opaque(px, a);
                                    } else {
                                        Rgba::from_slice_mut(px).blend(&Rgba([0, 0, 0, a]));
                                    }
                                }
                            }
                        }
                        let fg_rgba = photo.image.to_rgba8();
                        let opaque = layers.foreground.is_opaque();
                        for py in 0..layout.photo_h {
                            let inset = row_inset(py, layout.photo_w, layout.photo_h, r);
                            for px in inset..(layout.photo_w - inset) {
                                let src = fg_rgba.get_pixel(px, py);
                                let dst = reference.get_pixel_mut(layout.x + px, layout.y + py);
                                if opaque {
                                    *dst = *src;
                                } else {
                                    dst.blend(src);
                                }
                            }
                        }

                        let mut timings = layers.timings.clone();
                        let actual =
                            layers.compose(&layout, r, ChannelOrder::Rgba, false, &mut timings);
                        assert_eq!(actual.dimensions(), reference.dimensions());
                        let mut max_diff = 0u8;
                        let mut sum_diff = 0u64;
                        for (&a, &b) in actual.as_raw().iter().zip(reference.as_raw()) {
                            let diff = a.abs_diff(b);
                            max_diff = max_diff.max(diff);
                            sum_diff += u64::from(diff);
                        }
                        let mean = sum_diff as f64 / actual.as_raw().len() as f64;
                        assert!(
                            max_diff <= 2 && mean < 0.25,
                            "is_rgb={is_rgb} bg={background:?} shadow={shadow} radius={radius}: max_diff={max_diff}, mean={mean:.4}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn row_parallel_composition_matches_serial_bit_for_bit_across_modes() {
        let rgb_photo = Photo {
            image: DynamicImage::ImageRgb8(RgbImage::from_fn(640, 480, |x, y| {
                Rgb([
                    ((x * 255) / 640) as u8,
                    ((y * 255) / 480) as u8,
                    (((x ^ y) * 3) & 255) as u8,
                ])
            })),
            fields: Default::default(),
        };
        let rgba_photo = Photo {
            image: DynamicImage::ImageRgba8(RgbaImage::from_fn(640, 480, |x, y| {
                Rgba([
                    ((x * 255) / 640) as u8,
                    ((y * 255) / 480) as u8,
                    (((x ^ y) * 3) & 255) as u8,
                    if (x + y) % 3 == 0 { 150 } else { 255 },
                ])
            })),
            fields: Default::default(),
        };

        for photo in [&rgb_photo, &rgba_photo] {
            for background in [Background::Solid, Background::Blur] {
                for shadow in [false, true] {
                    for blur in [0, 70] {
                        let settings = RenderSettings {
                            style: StyleSettings {
                                background,
                                shadow,
                                blur,
                                radius: 6,
                                padding: 5,
                                horizontal_padding: Some(8),
                                footer: 6,
                                ..Default::default()
                            },
                            ..RenderSettings::default()
                        };
                        let layout = super::super::layout(640, 480, &settings);
                        assert!(
                            u64::from(layout.width) * u64::from(layout.height)
                                >= ROW_PARALLEL_PIXELS
                        );
                        let r =
                            (layout.photo_w.min(layout.photo_h) as f32 * 6. / 100.).round() as u32;

                        for order in [ChannelOrder::Rgba, ChannelOrder::Bgra] {
                            let serial = prepare(photo, &settings, &layout, false).compose(
                                &layout,
                                r,
                                order,
                                false,
                                &mut ComposeTimings::default(),
                            );
                            let parallel = prepare(photo, &settings, &layout, true).compose(
                                &layout,
                                r,
                                order,
                                true,
                                &mut ComposeTimings::default(),
                            );
                            assert_eq!(
                                parallel, serial,
                                "bg={background:?} shadow={shadow} blur={blur} order={order:?}"
                            );
                        }

                        let serial_export = prepare(photo, &settings, &layout, false)
                            .compose_export(&layout, r, false, &mut ComposeTimings::default());
                        let parallel_export = prepare(photo, &settings, &layout, true)
                            .compose_export(&layout, r, true, &mut ComposeTimings::default());
                        match (serial_export, parallel_export) {
                            (ExportCanvas::Rgb(s), ExportCanvas::Rgb(p)) => assert_eq!(p, s),
                            (ExportCanvas::Rgba(s), ExportCanvas::Rgba(p)) => assert_eq!(p, s),
                            _ => panic!("Mismatched ExportCanvas variants"),
                        }
                    }
                }
            }
        }
    }
}

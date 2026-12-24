use crate::ui::theme::Palette;
mod icon;
mod input;

pub(super) use icon::{Icon, line_icon};
pub(crate) use input::init;
pub(super) use input::{Changed, TextInput};

use gpui::{prelude::*, *};
use std::sync::Arc;

pub(super) fn col() -> Div {
    div().flex().flex_col()
}
pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}

pub(super) fn render_bgra_image(pixels: image::RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

pub(super) fn render_dynamic_image(image: &image::DynamicImage) -> Arc<RenderImage> {
    let bgra = match image {
        image::DynamicImage::ImageRgb8(rgb) => {
            let mut raw = vec![0u8; rgb.width() as usize * rgb.height() as usize * 4];
            for (dst, src) in raw
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(rgb.as_raw().as_chunks::<3>().0)
            {
                *dst = [src[2], src[1], src[0], 255];
            }
            image::RgbaImage::from_raw(rgb.width(), rgb.height(), raw)
                .expect("BGRA buffer length matches RGB image dimensions")
        }
        image::DynamicImage::ImageRgba8(rgba) => {
            let mut raw = vec![0u8; rgba.as_raw().len()];
            for (dst, src) in raw
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(rgba.as_raw().as_chunks::<4>().0)
            {
                *dst = [src[2], src[1], src[0], src[3]];
            }
            image::RgbaImage::from_raw(rgba.width(), rgba.height(), raw)
                .expect("BGRA buffer length matches RGBA image dimensions")
        }
        other => {
            let mut pixels = other.to_rgba8();
            let raw: &mut [u8] = pixels.as_mut();
            for px in raw.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            pixels
        }
    };
    render_bgra_image(bgra)
}

impl Palette {
    pub(super) fn section(&self, text: impl AsRef<str>) -> Div {
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.text))
            .child(text.as_ref().to_owned())
    }
    pub(super) fn panel_card(&self) -> Div {
        col()
            .p_3()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(self.border))
            .bg(rgb(self.card))
    }
    pub(super) fn panel_heading(
        &self,
        number: &str,
        title: impl AsRef<str>,
        subtitle: impl AsRef<str>,
    ) -> Div {
        row()
            .gap_2()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(self.muted))
                    .child(number.to_owned()),
            )
            .child(
                col().gap_1().child(self.section(title)).child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(self.muted))
                        .child(subtitle.as_ref().to_owned()),
                ),
            )
    }
    pub(super) fn label(&self, text: impl AsRef<str>) -> Div {
        div()
            .text_xs()
            .text_color(rgb(self.muted))
            .child(text.as_ref().to_owned())
    }
}

pub(super) fn hex(color: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2])
}
pub(super) fn parse_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&s[0..2], 16).ok()?,
        u8::from_str_radix(&s[2..4], 16).ok()?,
        u8::from_str_radix(&s[4..6], 16).ok()?,
    ])
}

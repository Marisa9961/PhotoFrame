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

pub(super) fn render_image(mut pixels: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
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

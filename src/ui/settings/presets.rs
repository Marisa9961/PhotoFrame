use crate::ui::components::{col, row};
use crate::ui::theme::palette;
use crate::ui::{Command, Studio};
use gpui::{prelude::*, *};
use photo_frame::settings::StylePreset;
use photo_frame::tr;
impl Studio {
    pub(in crate::ui) fn style_card(
        &self,
        preset: StylePreset,
        name: impl AsRef<str>,
        description: impl AsRef<str>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = palette(cx);
        let description = description.as_ref().to_owned();
        let active = self.settings.selected_preset == Some(preset);
        let modified = active && self.settings.preset_modified();
        let confirming = modified && self.pending_preset_restore == self.settings.selected_preset;
        let (id, surround, caption) = match preset {
            StylePreset::Light => ("style-card-light", colors.accent_hover, colors.on_accent),
            StylePreset::Dark => ("style-card-dark", colors.canvas, colors.accent_hover),
            StylePreset::Atmosphere => (
                "style-card-atmosphere",
                colors.selected,
                colors.accent_hover,
            ),
            StylePreset::Polaroid => ("style-card-polaroid", colors.text, colors.on_accent),
        };
        col()
            .id(id)
            .flex_1()
            .min_w_0()
            .p_2()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_color(rgb(if active { colors.accent } else { colors.border }))
            .bg(rgb(if active { colors.control } else { colors.card }))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(colors.accent)).bg(rgb(colors.control)))
            .on_click(cx.listener(move |this, _, _, cx| this.command(Command::Preset(preset), cx)))
            .child(
                div()
                    .h(px(32.))
                    .w_full()
                    .rounded_md()
                    .bg(rgb(surround))
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(
                        col()
                            .w(px(58.))
                            .h(px(26.))
                            .gap(px(3.))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(if preset == StylePreset::Polaroid {
                                        17.
                                    } else {
                                        21.
                                    }))
                                    .rounded(px(if preset == StylePreset::Atmosphere {
                                        3.
                                    } else {
                                        0.
                                    }))
                                    .bg(rgb(colors.muted))
                                    .flex()
                                    .items_end()
                                    .justify_end()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w(px(37.))
                                            .h(px(18.))
                                            .rounded_tl(px(18.))
                                            .bg(rgb(colors.on_accent)),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(23.))
                                    .h(px(2.))
                                    .mx_auto()
                                    .rounded_full()
                                    .bg(rgb(caption)),
                            ),
                    ),
            )
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.as_ref().to_owned()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if active { colors.accent } else { colors.border }))
                            .child(if active { "●" } else { "○" }),
                    ),
            )
            .child(
                row()
                    .min_h(px(22.))
                    .gap_1()
                    .justify_between()
                    .when(!confirming, |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .text_size(px(10.))
                                .text_color(rgb(colors.muted))
                                .child(
                                    if modified {
                                        tr!("presets.modified")
                                    } else {
                                        description
                                    }
                                    .to_owned(),
                                ),
                        )
                    })
                    .when(modified && !confirming, |row| {
                        row.child(self.style_restore_button(
                            "restore-style",
                            tr!("presets.restore"),
                            Command::RequestPresetRestore(preset),
                            cx,
                        ))
                    })
                    .when(confirming, |row| {
                        row.child(self.style_restore_button(
                            "confirm-restore-style",
                            tr!("presets.confirm_restore"),
                            Command::ConfirmPresetRestore(preset),
                            cx,
                        ))
                        .child(self.style_restore_button(
                            "cancel-restore-style",
                            tr!("common.cancel"),
                            Command::CancelPresetRestore,
                            cx,
                        ))
                    }),
            )
    }

    fn style_restore_button(
        &self,
        id: &'static str,
        label: String,
        command: Command,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = palette(cx);
        div()
            .id(id)
            .flex_shrink_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.panel))
            .text_color(rgb(colors.accent))
            .text_size(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(colors.hover)).border_color(rgb(colors.accent)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.command(command.clone(), cx);
            }))
            .child(label)
    }
}

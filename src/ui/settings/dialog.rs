use crate::ui::Studio;
use crate::ui::components::{col, row};
use crate::ui::theme::{Appearance, Palette, palette};
use crate::ui::window;
use gpui::{prelude::*, *};
use photo_frame::i18n::Language;
use photo_frame::settings::UiTheme;
use photo_frame::tr;

pub(in crate::ui) struct SettingsDialog {
    parent: WeakEntity<Studio>,
    language: Language,
    pub(in crate::ui) focus_handle: FocusHandle,
    previous_focus: Option<FocusHandle>,
}

impl SettingsDialog {
    pub(in crate::ui) fn new(
        parent: WeakEntity<Studio>,
        language: Language,
        previous_focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            parent,
            language,
            previous_focus,
            focus_handle: cx.focus_handle(),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.parent.update(cx, |parent, cx| {
            parent.settings_dialog = None;
            cx.notify();
        });
        if let Some(focus) = &self.previous_focus {
            window.focus(focus);
        } else {
            window.blur();
        }
    }

    fn change_theme(&mut self, theme: UiTheme, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.parent.update(cx, |parent, cx| {
            parent.settings.ui_theme = theme;
            cx.set_global(Appearance(theme));
            let _ = parent.flush_preferences();
            cx.notify();
        });
        window.refresh();
    }

    fn theme_picker(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = Appearance::current(cx);
        let colors = palette(cx);
        let themes = [
            (UiTheme::Forest, tr!("settings.theme_forest")),
            (UiTheme::Ocean, tr!("settings.theme_ocean")),
            (UiTheme::Lavender, tr!("settings.theme_lavender")),
            (UiTheme::Amber, tr!("settings.theme_amber")),
            (UiTheme::Graphite, tr!("settings.theme_graphite")),
        ];
        row().gap_2().children(
            themes
                .into_iter()
                .enumerate()
                .map(|(index, (theme, name))| {
                    let active = selected == theme;
                    col()
                        .id(("ui-theme", index))
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .px_1()
                        .py_2()
                        .gap_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(if active { colors.accent } else { colors.border }))
                        .bg(rgb(if active { colors.selected } else { colors.card }))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(colors.hover)).border_color(rgb(colors.accent)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change_theme(theme, window, cx);
                        }))
                        .child(
                            div()
                                .size(px(20.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(Palette::for_theme(theme).accent))
                                .when(active, |dot| {
                                    dot.text_xs().text_color(rgb(colors.on_accent)).child("✓")
                                }),
                        )
                        .child(div().text_xs().text_center().child(name))
                }),
        )
    }

    fn change_language(&mut self, language: Language, window: &mut Window, cx: &mut Context<Self>) {
        if language == self.language && language != Language::System {
            return;
        }
        self.language = language;
        language.activate();
        let _ = self.parent.update(cx, |parent, cx| {
            parent.settings.language = language;
            parent.status = tr!("status.ready");
            for input in [
                &parent.title_input,
                &parent.subtitle_input,
                &parent.color_input,
                &parent.template_name,
            ] {
                input.update(cx, |_, cx| cx.notify());
            }
            let _ = parent.flush_preferences();
            cx.notify();
        });
        window.set_window_title(&tr!("app.name"));
        cx.notify();
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        div().id("settings-overlay").absolute().inset_0().top(window::titlebar_height(window)).occlude().bg(rgba((colors.canvas << 8) | 0xcc))
            .flex().items_center().justify_center().p_5().track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(|this,_,window,cx| {
                window.focus(&this.focus_handle); cx.stop_propagation();
            }))
            .on_scroll_wheel(|_,_,cx| cx.stop_propagation())
            .on_drop(|_: &ExternalPaths,_,cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this,event: &KeyDownEvent,window,cx| {
                if event.keystroke.key == "escape" { this.close(window,cx); }
                cx.stop_propagation();
            }))
            .child(col().w(px(560.)).max_w_full().max_h_full().min_h_0()
                .rounded_xl().overflow_hidden().shadow_2xl().border_1().border_color(rgb(colors.strong_border))
                .bg(rgb(colors.panel)).text_color(rgb(colors.text)).text_sm()
                .child(row().px_5().py_4().justify_between().flex_shrink_0().border_b_1().border_color(rgb(colors.border))
                    .child(colors.section(tr!("settings.title")))
                    .child(div().id("close-settings").size(px(30.)).rounded_md().cursor_pointer()
                        .flex().items_center().justify_center().text_color(rgb(colors.muted)).hover(|s|s.bg(rgb(colors.hover)))
                        .on_click(cx.listener(|this,_,window,cx|this.close(window,cx))).child("×")))
                .child(div().id("settings-content").min_h_0().overflow_y_scroll().p_5()
                    .child(col().gap_4()
                        .child(col().gap_2()
                            .child(colors.section(tr!("settings.theme")))
                            .child(self.theme_picker(cx)))
                        .child(div().h(px(1.)).bg(rgb(colors.border)))
                        .child(colors.section(tr!("settings.language")))
                        .child(row().gap_2().children([
                            (Language::System, tr!("settings.system_language")),
                            (Language::English, "English".to_owned()),
                            (Language::SimplifiedChinese, "简体中文".to_owned()),
                        ].into_iter().enumerate().map(|(i,(language,name))| {
                            let active = self.language == language;
                            div().id(("language",i)).flex_1().px_3().py_2().rounded_md().text_center()
                                .bg(rgb(if active {colors.selected} else {colors.control}))
                                .border_1().border_color(rgb(if active {colors.accent} else {colors.border}))
                                .cursor_pointer().hover(|s|s.border_color(rgb(colors.accent)))
                                .on_click(cx.listener(move |this,_,window,cx|this.change_language(language,window,cx)))
                                .child(name)
                        })))
                        .child(colors.label(tr!("settings.language_hint")))
                        .child(div().h(px(1.)).bg(rgb(colors.border)))
                        .child(colors.section(tr!("settings.about")))
                        .child(col().gap_1()
                            .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child(tr!("app.name")))
                            .child(colors.label(tr!("settings.version", version = env!("CARGO_PKG_VERSION")))))
                        .child(colors.label(tr!("settings.description")))
                        .child(row().justify_between().child(colors.label(tr!("settings.author"))).child("Marisa9961"))
                        .child(row().justify_between().child(colors.label(tr!("settings.license"))).child("MIT"))
                        .child(colors.label(tr!("settings.third_party")))
                        .child(colors.label("This software is based in part on the work of the Independent JPEG Group."))))
                .child(row().px_5().py_4().justify_between().flex_shrink_0().border_t_1().border_color(rgb(colors.border))
                    .child(colors.label("© 2026 Marisa9961"))
                    .child(div().id("dismiss-settings").px_5().py_2().rounded_md().bg(rgb(colors.accent)).text_color(rgb(colors.on_accent)).cursor_pointer()
                        .hover(|s|s.bg(rgb(colors.accent_hover))).on_click(cx.listener(|this,_,window,cx|this.close(window,cx))).child(tr!("common.close")))))
    }
}

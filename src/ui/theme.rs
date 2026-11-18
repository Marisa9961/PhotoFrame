use gpui::{App, Global};
use photo_frame::settings::UiTheme;

pub(super) struct Appearance(pub UiTheme);

impl Global for Appearance {}

impl Appearance {
    pub(super) fn current(cx: &App) -> UiTheme {
        cx.global::<Self>().0
    }
}

pub(super) struct Palette {
    pub background: u32,
    pub panel: u32,
    pub canvas: u32,
    pub input: u32,
    pub card: u32,
    pub control: u32,
    pub hover: u32,
    pub selected: u32,
    pub border: u32,
    pub strong_border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub on_accent: u32,
}

impl Palette {
    pub(super) fn for_theme(theme: UiTheme) -> &'static Self {
        match theme {
            UiTheme::Forest => &Self {
                background: 0x101a17,
                panel: 0x19241f,
                canvas: 0x0b1410,
                input: 0x121e17,
                card: 0x1c2a22,
                control: 0x25352d,
                hover: 0x304333,
                selected: 0x344936,
                border: 0x2d3d34,
                strong_border: 0x49614c,
                text: 0xe7ede5,
                muted: 0x98aaa0,
                accent: 0xc4d7b5,
                accent_hover: 0xd7e5cd,
                on_accent: 0x192a1c,
            },
            UiTheme::Ocean => &Self {
                background: 0x111a24,
                panel: 0x192635,
                canvas: 0x0d151e,
                input: 0x131f2c,
                card: 0x1d2d3e,
                control: 0x26394d,
                hover: 0x304860,
                selected: 0x304e68,
                border: 0x304458,
                strong_border: 0x4c6c86,
                text: 0xe5edf5,
                muted: 0x9fb2c6,
                accent: 0xa5d3f6,
                accent_hover: 0xc5e5fc,
                on_accent: 0x142b40,
            },
            UiTheme::Lavender => &Self {
                background: 0x1a1723,
                panel: 0x252133,
                canvas: 0x13101d,
                input: 0x1e192b,
                card: 0x2c263e,
                control: 0x372e4d,
                hover: 0x483960,
                selected: 0x4d3c67,
                border: 0x3f3553,
                strong_border: 0x65547f,
                text: 0xefe9f7,
                muted: 0xb6a8c8,
                accent: 0xdac5f6,
                accent_hover: 0xe9dbfb,
                on_accent: 0x302141,
            },
            UiTheme::Amber => &Self {
                background: 0x211a15,
                panel: 0x30251d,
                canvas: 0x18120e,
                input: 0x281e17,
                card: 0x372a20,
                control: 0x453326,
                hover: 0x573f2c,
                selected: 0x60462d,
                border: 0x4a382b,
                strong_border: 0x76583f,
                text: 0xf5ebe2,
                muted: 0xc2ab97,
                accent: 0xf2c285,
                accent_hover: 0xf8d8ae,
                on_accent: 0x3a2716,
            },
            UiTheme::Graphite => &Self {
                background: 0x181818,
                panel: 0x222222,
                canvas: 0x101010,
                input: 0x1b1b1b,
                card: 0x282828,
                control: 0x333333,
                hover: 0x414141,
                selected: 0x4a4a4a,
                border: 0x383838,
                strong_border: 0x5c5c5c,
                text: 0xededed,
                muted: 0xadadad,
                accent: 0xcfcfcf,
                accent_hover: 0xe3e3e3,
                on_accent: 0x232323,
            },
        }
    }
}

pub(super) fn palette(cx: &App) -> &'static Palette {
    Palette::for_theme(Appearance::current(cx))
}

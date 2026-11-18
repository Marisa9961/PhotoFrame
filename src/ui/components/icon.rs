use gpui::{IntoElement, PathBuilder, Styled, canvas, point, px, rgb};

#[derive(Clone, Copy)]
pub(in crate::ui) enum Icon {
    AddPhoto,
    Export,
    Settings,
    Fit,
    OpenFolder,
}

impl Icon {
    pub(in crate::ui) fn render(self, size: f32, color: u32) -> impl IntoElement {
        let lines: &[&[(f32, f32)]] = match self {
            Self::AddPhoto => &[
                &[(20., 12.), (20., 5.), (3., 5.), (3., 20.), (12., 20.)],
                &[(3., 16.), (8., 11.), (12., 15.), (15., 12.)],
                &[(17.5, 14.), (17.5, 22.)],
                &[(13.5, 18.), (21.5, 18.)],
            ],
            Self::Export => &[
                &[(12., 3.), (12., 15.)],
                &[(8., 11.), (12., 15.), (16., 11.)],
                &[(4., 15.), (4., 21.), (20., 21.), (20., 15.)],
            ],
            Self::Settings => &[
                &[
                    (10., 3.),
                    (14., 3.),
                    (14.5, 6.),
                    (16., 7.),
                    (19., 6.),
                    (21., 9.5),
                    (18.5, 11.),
                    (18.5, 13.),
                    (21., 14.5),
                    (19., 18.),
                    (16., 17.),
                    (14.5, 18.),
                    (14., 21.),
                    (10., 21.),
                    (9.5, 18.),
                    (8., 17.),
                    (5., 18.),
                    (3., 14.5),
                    (5.5, 13.),
                    (5.5, 11.),
                    (3., 9.5),
                    (5., 6.),
                    (8., 7.),
                    (9.5, 6.),
                    (10., 3.),
                ],
                &[
                    (12., 9.),
                    (14., 10.),
                    (15., 12.),
                    (14., 14.),
                    (12., 15.),
                    (10., 14.),
                    (9., 12.),
                    (10., 10.),
                    (12., 9.),
                ],
            ],
            Self::Fit => &[
                &[(4., 9.), (4., 4.), (9., 4.)],
                &[(15., 4.), (20., 4.), (20., 9.)],
                &[(20., 15.), (20., 20.), (15., 20.)],
                &[(9., 20.), (4., 20.), (4., 15.)],
            ],
            Self::OpenFolder => &[
                &[
                    (3., 19.),
                    (3., 5.),
                    (9., 5.),
                    (12., 8.),
                    (19., 8.),
                    (19., 11.),
                ],
                &[(3., 19.), (6., 11.), (22., 11.), (19., 19.), (3., 19.)],
            ],
        };
        line_icon(lines, 24., size, color)
    }
}

pub(in crate::ui) fn line_icon(
    lines: &'static [&'static [(f32, f32)]],
    viewbox: f32,
    size: f32,
    color: u32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = size / viewbox;
            let mut path = PathBuilder::stroke(px(size / 12.));
            for line in lines {
                if let Some((&(x, y), segments)) = line.split_first() {
                    path.move_to(bounds.origin + point(px(x * scale), px(y * scale)));
                    for &(x, y) in segments {
                        path.line_to(bounds.origin + point(px(x * scale), px(y * scale)));
                    }
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(px(size))
    .flex_shrink_0()
}

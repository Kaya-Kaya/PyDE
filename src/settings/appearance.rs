use super::{Settings, window::SettingsView};
use crate::{
    icons::Icon,
    theme::{Appearance, ColorTheme},
};
use gpui::{
    App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    StatefulInteractiveElement, Styled, canvas, div, point, prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, ThemeMode};

struct Preview {
    background: Hsla,
    tokens: [Hsla; 5],
}

impl Preview {
    fn new(theme: ColorTheme, mode: ThemeMode, cx: &App) -> Self {
        let config = theme.palette(mode, cx);
        let style = config.highlight.as_ref().expect("editor theme");
        let foreground = style.editor_foreground.unwrap_or(cx.theme().foreground);
        Self {
            background: style.editor_background.unwrap_or(cx.theme().background),
            tokens: ["keyword", "function", "variable", "string", "comment"].map(|name| {
                style
                    .syntax
                    .style(name)
                    .and_then(|s| s.color)
                    .unwrap_or(foreground)
            }),
        }
    }
}

// Miniature syntax lines use the actual editor colors. Clip each colored
// rectangle to the same diagonal as the background for dual-palette cards.
fn preview(theme: ColorTheme, mode: Appearance, cx: &App) -> impl IntoElement {
    let mode = theme.appearance(mode);
    let first = Preview::new(
        theme,
        if mode == Appearance::Light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        cx,
    );
    let light = (mode == Appearance::System).then(|| Preview::new(theme, ThemeMode::Light, cx));
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let pos = |x: f32, y: f32| {
                bounds.origin + point(bounds.size.width * x, bounds.size.height * y)
            };
            let mut paint = |left: f32, top: f32, right: f32, bottom: f32, token: Option<usize>| {
                let color = |p: &Preview| token.map_or(p.background, |i| p.tokens[i]);
                let rect = gpui::Bounds::from_corners(pos(left, top), pos(right, bottom));
                window.paint_quad(gpui::fill(rect, color(&first)));
                if let Some(light) = &light
                    && right + bottom > 1.
                {
                    let mut path = PathBuilder::fill();
                    path.move_to(pos(right, top.max(1. - right)));
                    path.line_to(pos(right, bottom));
                    path.line_to(pos(left.max(1. - bottom), bottom));
                    if left + bottom > 1. {
                        path.line_to(pos(left, top.max(1. - left)));
                    }
                    if right + top > 1. {
                        path.line_to(pos(left.max(1. - top), top));
                    }
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color(light));
                    }
                }
            };
            paint(0., 0., 1., 1., None);
            for (row, spans) in [
                &[(0.09, 0.21, 0), (0.24, 0.48, 1), (0.51, 0.66, 2)][..],
                &[(0.17, 0.56, 4)],
                &[(0.17, 0.31, 2), (0.34, 0.42, 0), (0.45, 0.80, 3)],
                &[(0.17, 0.29, 0), (0.32, 0.53, 2)],
                &[(0.25, 0.43, 1), (0.46, 0.69, 3)],
                &[(0.17, 0.36, 0), (0.39, 0.59, 2)],
            ]
            .into_iter()
            .enumerate()
            {
                let top = 0.15 + row as f32 * 0.13;
                for &(left, right, token) in spans {
                    paint(left, top, right, top + 0.052, Some(token));
                }
            }
        },
    )
    .w_full()
    .h(px(102.))
}

impl SettingsView {
    pub(super) fn appearance(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = cx.global::<Settings>();
        let selected = settings.theme;
        let active = selected.appearance(settings.appearance);
        let colors = cx.theme();
        let hover = colors.accent;
        let modes = [
            (Appearance::System, "System", Icon::System),
            (Appearance::Dark, "Dark", Icon::Moon),
            (Appearance::Light, "Light", Icon::Sun),
        ];
        let controls = div()
            .flex()
            .w_full()
            .gap_2()
            .children(modes.into_iter().map(|(mode, label, icon)| {
                let enabled = selected.appearance(mode) == mode;
                div()
                    .id(label)
                    .debug_selector(move || label.into())
                    .aria_label(label)
                    .flex_1()
                    .h(px(78.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .when(active == mode, |b| {
                        b.border_color(colors.primary)
                            .bg(colors.accent)
                            .text_color(colors.primary)
                    })
                    .when(!enabled, |b| {
                        b.text_color(colors.muted_foreground).opacity(0.6)
                    })
                    .when(enabled, |b| {
                        b.cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(cx, |s| s.appearance = mode)
                            }))
                    })
                    .child(icon.at(23.))
                    .child(label)
            }));
        let cards = div()
            .grid()
            .grid_cols(2)
            .gap_3()
            .children(ColorTheme::ALL.into_iter().map(|theme| {
                let title = theme.title;
                div()
                    .id(theme.key())
                    .debug_selector(move || theme.key().into())
                    .aria_label(title)
                    .cursor_pointer()
                    .rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .when(selected == theme, |b| b.border_color(colors.primary))
                    .hover(move |b| b.bg(hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.change(cx, |s| s.theme = theme)),
                    )
                    .child(preview(theme, active, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .h(px(34.))
                            .child(title)
                            .when(selected == theme, |b| {
                                b.child(Icon::Check.at(14.).text_color(colors.primary))
                            }),
                    )
            }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child("Mode")
            .child(controls)
            .child(div().mt_3().child("Color theme"))
            .child(
                div()
                    .id("theme-grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(cards),
            )
    }
}

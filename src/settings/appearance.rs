use super::{Settings, window::SettingsView};
use crate::{
    icons::Icon,
    theme::{Appearance, ColorTheme},
};
use gpui::{
    App, AppContext, Context, Entity, Focusable, Hsla, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, StatefulInteractiveElement, Styled, canvas, div, point,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable, ThemeMode,
    input::{Escape, Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
};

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
    pub(super) fn new_slider_input(
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.editing_slider.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Blur => {
                        if this.editing_slider.take().is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        let Some(slider) = this.editing_slider.take() else {
                            return;
                        };
                        let text = input.read(cx).value();
                        if let Ok(number) = text.trim().parse::<f32>()
                            && number.is_finite()
                        {
                            slider.update(cx, |s, cx| {
                                let min = s.min_value();
                                let step = s.step_value();
                                let snapped = min + ((number - min) / step).round() * step;
                                s.set_value(snapped.clamp(min, s.max_value()), window, cx);
                                // Use the same persistence and rollback path as a drag.
                                cx.emit(SliderEvent::Release(s.value()));
                            });
                        }
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => (),
                }
            },
        )
        .detach();
        input
    }

    fn slider_value(
        &self,
        label: &'static str,
        state: &Entity<SliderState>,
        unit: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let cell = div()
            .w(cx.theme().font_size * 4.25)
            .flex_shrink_0()
            .h_6()
            .flex()
            .items_center()
            .justify_end();
        if self.editing_slider.as_ref() == Some(state) {
            return cell
                .debug_selector(|| "slider-input".into())
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    this.editing_slider = None;
                    if this.slider_input.focus_handle(cx).is_focused(window) {
                        this.focus.focus(window, cx);
                    }
                    cx.notify();
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.editing_slider = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
                .gap_1()
                .child(
                    Input::new(&self.slider_input)
                        .small()
                        .w(cx.theme().font_size * 2.75)
                        .aria_label(label),
                )
                .child(unit.trim().to_owned())
                .into_any_element();
        }
        let slider = state.clone();
        cell.id(label)
            .debug_selector(move || label.into())
            .cursor_text()
            .child(format!("{:.0}{unit}", state.read(cx).value().start()))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() != 2 {
                        return;
                    }
                    let value = format!("{:.0}", slider.read(cx).value().start());
                    this.editing_slider = Some(slider.clone());
                    this.slider_input.update(cx, |field, cx| {
                        field.set_value(value, window, cx);
                        field.focus(window, cx);
                        field.select_all(window, cx);
                    });
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(super) fn background_slider(
        window: &gpui::Window,
        cx: &mut Context<Self>,
        get: fn(&Settings) -> f32,
        set: fn(&mut Settings, f32),
    ) -> Entity<SliderState> {
        let initial = get(cx.global::<Settings>());
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(initial)
        });
        cx.subscribe_in(
            &slider,
            window,
            move |this, slider, event: &SliderEvent, window, cx| match event {
                SliderEvent::Change(value) => {
                    let mut preview = cx.global::<Settings>().clone();
                    set(&mut preview, value.start());
                    crate::theme::set_background(preview, cx);
                    cx.notify();
                }
                SliderEvent::Release(value) => {
                    this.change(cx, |settings| set(settings, value.start()));
                    if this.error.is_some() {
                        let saved = cx.global::<Settings>().clone();
                        slider.update(cx, |s, cx| s.set_value(get(&saved), window, cx));
                        crate::theme::set_background(saved, cx);
                    }
                }
            },
        )
        .detach();
        slider
    }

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
            .id("appearance-scroll")
            .debug_selector(|| "appearance-scroll".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().mb_2().child("Mode"))
            .child(controls)
            .child(div().mt_3().mb_2().child("Theme"))
            .child(cards)
            .child(self.fonts.render(cx))
            .child(self.background_controls(cx))
    }

    fn background_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = cx.global::<Settings>();
        let slider = |label: &'static str, state: &Entity<SliderState>, unit: &str| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Slider::new(state).accessibility_label(label).w_full()),
                )
                .child(self.slider_value(label, state, unit, cx))
        };
        let row = |title: &'static str| {
            div().flex().items_center().justify_between().gap_3().child(
                div()
                    .w(cx.theme().font_size * 6.75)
                    .flex_shrink_0()
                    .child(title),
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .mt_3()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                row("Transparency")
                    .when(settings.transparency, |row| {
                        row.child(slider("Transparency", &self.transparency, "%"))
                    })
                    .child(
                        Switch::new("transparency")
                            .checked(settings.transparency)
                            .on_change(cx.listener(|this, enabled: &bool, _, cx| {
                                this.change(cx, |s| s.transparency = *enabled)
                            })),
                    ),
            )
            .when(settings.transparency, |panel| {
                panel.child(
                    row("Blur")
                        .when(
                            settings.background_blur && crate::theme::adjustable_blur(),
                            |row| row.child(slider("Blur radius", &self.radius, "px")),
                        )
                        .child(
                            Switch::new("background-blur")
                                .checked(settings.background_blur)
                                .on_change(cx.listener(|this, enabled: &bool, _, cx| {
                                    this.change(cx, |s| s.background_blur = *enabled)
                                })),
                        ),
                )
            })
    }
}

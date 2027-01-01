use super::{Settings, window::SettingsView};
use crate::{
    icons::Icon,
    theme::{Appearance, ColorTheme},
    workspace::typography,
};
use gpui::{
    App, AppContext, Context, Entity, Focusable, Hsla, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, StatefulInteractiveElement, Styled, canvas, div, point,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable, ThemeMode,
    button::{Button, ButtonVariants},
    input::{Escape, Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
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
fn preview(theme: ColorTheme, mode: Appearance, enabled: bool, cx: &App) -> impl IntoElement {
    let mut first = Preview::new(
        theme,
        if mode == Appearance::Light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        cx,
    );
    if !enabled {
        first.background.s = 0.;
        for color in &mut first.tokens {
            color.s = 0.;
        }
    }
    let light = (mode == Appearance::System).then(|| Preview::new(theme, ThemeMode::Light, cx));
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let pos = |x: f32, y: f32| {
                bounds.origin + point(bounds.size.width * x, bounds.size.height * y)
            };
            // Canvas drawing is not clipped by the card's rounded border. Paint
            // both palettes in one rounded quad so neither can cover the corners.
            let background = if let Some(light) = &light {
                // GPUI scales the gradient direction by the aspect ratio. Account
                // for that so the hard stop follows the syntax lines' x + y = 1.
                let aspect = bounds.size.width / bounds.size.height;
                gpui::linear_gradient(
                    90. + (aspect * aspect).atan().to_degrees(),
                    gpui::linear_color_stop(first.background, 0.5),
                    gpui::linear_color_stop(light.background, 0.5),
                )
            } else {
                first.background.into()
            };
            let radius = window.rem_size() * 0.5 - px(1.);
            window.paint_quad(gpui::fill(bounds, background).corner_radii(gpui::Corners {
                top_left: radius,
                top_right: radius,
                ..Default::default()
            }));
            let mut paint = |left: f32, top: f32, right: f32, bottom: f32, token: usize| {
                let rect = gpui::Bounds::from_corners(pos(left, top), pos(right, bottom));
                window.paint_quad(gpui::fill(rect, first.tokens[token]));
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
                        window.paint_path(path, light.tokens[token]);
                    }
                }
            };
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
                    paint(left, top, right, top + 0.052, token);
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
        settings: &Settings,
        get: fn(&Settings) -> f32,
        set: fn(&mut Settings, f32),
    ) -> Entity<SliderState> {
        let initial = get(settings);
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

    fn variant_button(
        theme: ColorTheme,
        active: Appearance,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let groups = [
            (Appearance::Dark, ThemeMode::Dark, "dark", "Dark"),
            (Appearance::Light, ThemeMode::Light, "light", "Light"),
        ]
        .into_iter()
        .filter(|(appearance, ..)| active == Appearance::System || active == *appearance)
        .filter_map(|(_, mode, key, title)| {
            let choices = theme.variant_choices(mode, cx);
            (!choices.is_empty()).then_some((key, title, choices))
        })
        .collect::<Vec<_>>();
        if groups.is_empty() {
            return None;
        }
        let view = cx.weak_entity();
        let label = format!("{} variants", theme.title);
        Some(
            Button::new("variants")
                .ghost()
                .compact()
                .size(px(26.))
                .debug_selector(move || format!("variants-{}", theme.key()))
                .accessibility_label(label.clone())
                .tooltip(label)
                .child(Icon::Gear.at(14.))
                .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |mut menu, _, cx| {
                    menu = menu
                        .scrollable(true)
                        .max_h(px(290.))
                        .min_w(typography::interface(cx) * 12.);
                    for &(key, title, ref choices) in &groups {
                        menu = menu.label(title);
                        for (label, selected) in choices.iter().cloned() {
                            let handle = view.clone();
                            let name = label.clone();
                            menu = menu.item(
                                PopupMenuItem::element(move |_, cx| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .w_full()
                                        .justify_between()
                                        .gap_2()
                                        .debug_selector(|| format!("{key}-{name}"))
                                        .text_size(typography::interface(cx))
                                        .child(name.clone())
                                        .child(
                                            Icon::Check
                                                .at(12.)
                                                .when(!selected, |icon| icon.invisible()),
                                        )
                                })
                                .accessibility_label(format!("{title}: {label}"))
                                .on_click(move |_, _, cx| {
                                    if selected {
                                        return;
                                    }
                                    let _ = handle.update(cx, |this, cx| {
                                        this.change(cx, |s| {
                                            s.theme_variants
                                                .entry(theme.key().into())
                                                .or_default()
                                                .insert(key.into(), label.clone());
                                        })
                                    });
                                }),
                            );
                        }
                    }
                    menu
                }),
        )
    }

    pub(super) fn appearance(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = Self::values(self.local, cx);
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
                let mode = theme.appearance(active);
                let enabled = active == Appearance::System || mode == active;
                div()
                    .id(theme.key())
                    .debug_selector(move || theme.key().into())
                    .aria_label(title)
                    .rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .when(selected == theme, |b| b.border_color(colors.primary))
                    .when(!enabled, |b| {
                        b.text_color(colors.muted_foreground).opacity(0.6)
                    })
                    .when(enabled, |b| {
                        b.cursor_pointer().hover(move |b| b.bg(hover)).on_click(
                            cx.listener(move |this, _, _, cx| this.change(cx, |s| s.theme = theme)),
                        )
                    })
                    .child(preview(theme, mode, enabled, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl_3()
                            .pr_2()
                            .h(px(34.))
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .when(selected == theme, |b| {
                                b.child(Icon::Check.at(14.).text_color(colors.primary))
                            })
                            .children(Self::variant_button(theme, active, cx)),
                    )
            }));
        div()
            .id("appearance-scroll")
            .debug_selector(|| "appearance-scroll".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .mb_2()
                    .child("Mode")
                    .children(self.reset("appearance.mode", cx)),
            )
            .child(controls)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .mt_3()
                    .mb_2()
                    .child("Theme")
                    .children(self.reset("appearance.theme", cx)),
            )
            .child(cards)
            .child(self.font_controls(&settings, cx))
            .child(self.background_controls(cx))
            .child(self.new_tab_controls(&settings, cx))
            .when(self.local, |panel| {
                let mut overrides = Vec::new();
                for (label, key) in [
                    ("Editor font", "appearance.editor_font"),
                    ("Editor size", "appearance.editor_font_size"),
                    ("Interface font", "appearance.interface_font"),
                    ("Interface size", "appearance.interface_font_size"),
                    ("Transparency", "appearance.transparency"),
                    ("Amount", "appearance.transparency_amount"),
                    ("Blur", "appearance.blur"),
                    ("Radius", "appearance.blur_radius"),
                ] {
                    if let Some(reset) = self.reset(key, cx) {
                        overrides.push(div().flex().gap_2().child(label).child(reset));
                    }
                }
                if let Some(variants) = super::get(
                    &cx.global::<super::Layers>().local,
                    &["appearance", "variants"],
                )
                .and_then(toml::Value::as_table)
                {
                    for (theme, modes) in variants {
                        if let Some(modes) = modes.as_table() {
                            for mode in modes.keys() {
                                let key = format!("appearance.variants.{theme}.{mode}");
                                overrides.push(
                                    div().flex().gap_2().child(format!("{theme} {mode}")).child(
                                        div()
                                            .id(gpui::SharedString::from(key.clone()))
                                            .text_color(colors.blue)
                                            .cursor_pointer()
                                            .child("Reset")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.reset_key(&key, cx)
                                            })),
                                    ),
                                );
                            }
                        }
                    }
                }
                panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .mt_2()
                        .text_size(typography::secondary(cx))
                        .children(overrides),
                )
            })
    }

    fn background_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = Self::values(self.local, cx);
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

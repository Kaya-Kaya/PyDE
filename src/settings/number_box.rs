use super::{Settings, window::SettingsView};
use crate::{icons::Icon, workspace::typography};
use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{
    ActiveTheme, Sizable,
    input::{Escape, Input, InputEvent, InputState},
};

#[derive(Clone, Copy)]
pub(super) struct NumberBox {
    pub label: &'static str,
    pub min: u8,
    pub max: u8,
    pub value: u8,
    pub set: fn(&mut Settings, u8),
}

impl NumberBox {
    fn parse(self, text: &str) -> Option<u8> {
        let n = text.trim().parse::<f64>().ok()?;
        n.is_finite()
            .then(|| n.round().clamp(self.min.into(), self.max.into()) as u8)
    }

    fn step(self, value: u8, up: bool) -> u8 {
        value
            .saturating_add_signed(if up { 1 } else { -1 })
            .clamp(self.min, self.max)
    }
}

impl SettingsView {
    pub(super) fn new_number_input(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.editing_number.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Blur => {
                    if this.editing_number.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.commit_number(window, cx),
                _ => (),
            },
        )
        .detach();
        input
    }

    fn commit_number(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.editing_number.take() else {
            return;
        };
        let text = self.number_input.read(cx).value();
        if let Some(value) = field.parse(&text)
            && value != field.value
        {
            self.change(cx, |s| (field.set)(s, value));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn cancel_number(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_number = None;
        if self.number_input.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn number_box(&self, field: NumberBox, cx: &Context<Self>) -> impl IntoElement {
        let label = field.label;
        let colors = cx.theme();
        let width = colors.font_size * 3.;
        let value = if self.editing_number.is_some_and(|n| n.label == label) {
            div()
                .w(width)
                .on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.cancel_number(window, cx)),
                )
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.cancel_number(window, cx);
                }))
                .capture_key_down(cx.listener(
                    move |this, event: &gpui::KeyDownEvent, window, cx| {
                        let up = match event.keystroke.key.as_str() {
                            "enter" => {
                                cx.stop_propagation();
                                return this.commit_number(window, cx);
                            }
                            "up" => true,
                            "down" => false,
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.number_input.update(cx, |input, cx| {
                            let n = field.parse(&input.value()).unwrap_or(field.value);
                            input.set_value(field.step(n, up).to_string(), window, cx);
                            input.select_all(window, cx);
                        });
                    },
                ))
                .child(
                    Input::new(&self.number_input)
                        .small()
                        .w_full()
                        .aria_label(label),
                )
                .into_any_element()
        } else {
            div()
                .id(label)
                .debug_selector(move || label.into())
                .aria_label(label)
                .w(width)
                .h_6()
                .flex()
                .items_center()
                .justify_center()
                .cursor_text()
                .border_1()
                .border_color(colors.border)
                .rounded_md()
                .bg(colors.background)
                .text_size(typography::interface(cx))
                .child(field.value.to_string())
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.click_count() != 2 {
                            return;
                        }
                        this.editing_number = Some(field);
                        this.number_input.update(cx, |input, cx| {
                            input.set_value(field.value.to_string(), window, cx);
                            input.focus(window, cx);
                            input.select_all(window, cx);
                        });
                        cx.notify();
                    }),
                )
                .into_any_element()
        };
        let arrow = |up| {
            let next = field.step(field.value, up);
            let action = if up { "Increase" } else { "Decrease" };
            div()
                .id(gpui::SharedString::from(format!("{action} {label}")))
                .aria_label(format!("{action} {label}"))
                .debug_selector(move || format!("{action} {label}"))
                .flex()
                .items_center()
                .justify_center()
                .w_5()
                .h_3()
                .rounded_sm()
                .bg(colors.muted)
                .when(next == field.value, |d| {
                    d.text_color(colors.muted_foreground)
                })
                .when(next != field.value, |d| {
                    d.cursor_pointer().hover(|s| s.bg(colors.accent)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.change(cx, |s| (field.set)(s, next))
                        }),
                    )
                })
                .child(if up { Icon::Up } else { Icon::Down }.at(12.))
        };
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap_1()
            .child(value)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(arrow(true))
                    .child(arrow(false)),
            )
    }
}

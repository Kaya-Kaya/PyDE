use super::{Settings, window::SettingsView};
use crate::icons::Icon;
use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{
    ActiveTheme, Sizable,
    input::{Escape, Input, InputEvent, InputState},
};

#[derive(Clone)]
pub(super) struct NumberBox {
    pub input: Entity<InputState>,
    pub label: &'static str,
    pub min: u8,
    pub max: u8,
    pub value: u8,
    pub set: fn(&mut Settings, u8),
}

impl NumberBox {
    fn parse(&self, text: &str) -> Option<u8> {
        let n = text.trim().parse::<f64>().ok()?;
        n.is_finite()
            .then(|| n.round().clamp(self.min.into(), self.max.into()) as u8)
    }

    fn step(&self, value: u8, up: bool) -> u8 {
        value
            .saturating_add_signed(if up { 1 } else { -1 })
            .clamp(self.min, self.max)
    }
}

pub(super) struct NumberInput {
    pub state: Entity<InputState>,
    get: fn(&Settings) -> u8,
}

impl NumberInput {
    pub(super) fn new(
        settings: &Settings,
        get: fn(&Settings) -> u8,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).default_value(get(settings).to_string()));
        let state = input.clone();
        cx.observe_window_activation(window, move |this, window, cx| {
            if !window.is_window_active() && state.focus_handle(cx).is_focused(window) {
                this.focus.focus(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Blur) {
                    Self::restore(
                        &input,
                        get(&SettingsView::values(this.local, cx)),
                        window,
                        cx,
                    );
                }
            },
        )
        .detach();
        Self { state: input, get }
    }

    pub(super) fn sync(
        &self,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) {
        Self::restore(&self.state, (self.get)(settings), window, cx);
    }

    fn restore(
        input: &Entity<InputState>,
        value: u8,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) {
        let value = value.to_string();
        if input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }
}

impl SettingsView {
    pub(super) fn number_box(&self, field: NumberBox, cx: &Context<Self>) -> impl IntoElement {
        let label = field.label;
        let colors = cx.theme();
        let width = colors.font_size * 3.;
        let input = field.input.clone();
        let edit = field.clone();
        let value = div()
            .debug_selector(move || label.into())
            .w(width)
            .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                if input.focus_handle(cx).is_focused(window) {
                    NumberInput::restore(&input, field.value, window, cx);
                    this.focus.focus(window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.focus.focus(window, cx);
            }))
            .capture_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let up = match event.keystroke.key.as_str() {
                        "enter" => {
                            cx.stop_propagation();
                            let text = edit.input.read(cx).value();
                            if let Some(value) = edit.parse(&text) {
                                this.change(cx, |s| (edit.set)(s, value));
                            }
                            this.focus.focus(window, cx);
                            return;
                        }
                        "up" => true,
                        "down" => false,
                        _ => return,
                    };
                    cx.stop_propagation();
                    edit.input.update(cx, |input, cx| {
                        let n = edit.parse(&input.value()).unwrap_or(edit.value);
                        input.set_value(edit.step(n, up).to_string(), window, cx);
                        input.select_all(window, cx);
                    });
                }),
            )
            .child(Input::new(&field.input).small().w_full().aria_label(label));
        let arrow = |up| {
            let next = field.step(field.value, up);
            let input = field.input.clone();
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
                    d.cursor_pointer()
                        .hover(|s| s.bg(colors.accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change(cx, |s| (field.set)(s, next));
                            if this.error.is_none() {
                                NumberInput::restore(&input, next, window, cx);
                            }
                        }))
                })
                .child(if up { Icon::Up } else { Icon::Down }.compact())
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

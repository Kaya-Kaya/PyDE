use super::{Settings, window::SettingsView};
use gpui::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    input::{Input, InputEvent, InputState},
    switch::Switch,
};
use std::num::NonZeroU8;

impl SettingsView {
    pub(super) fn width_input(
        window: &mut Window,
        cx: &mut Context<Self>,
        settings: &Settings,
    ) -> Entity<InputState> {
        let initial = settings.tab_size().to_string();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .validate(|s, _| s.is_empty() || s.parse::<NonZeroU8>().is_ok())
        });
        cx.subscribe_in(
            &input,
            window,
            |this, field, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if let Ok(size) = field.read(cx).value().parse::<NonZeroU8>() {
                        this.change(cx, |s| s.tab_size_override = Some(size));
                    }
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    let value = Self::values(this.local, cx).tab_size().to_string();
                    if field.read(cx).value().as_ref() != value {
                        field.update(cx, |f, cx| f.set_value(value, window, cx));
                    }
                }
                _ => (),
            },
        )
        .detach();
        input
    }

    pub(super) fn editor(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = Self::values(self.local, cx);
        let enabled = settings.format_on_save;
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_3()
                    .child("Tab size (spaces)")
                    .children(self.reset("editor.tab_size", cx))
                    .child(
                        div().w(px(68.)).child(
                            Input::new(&self.width)
                                .small()
                                .aria_label("Tab size in spaces"),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .child("Format on save")
                    .children(self.reset("editor.format_on_save", cx))
                    .child(
                        div().debug_selector(|| "format-on-save".into()).child(
                            Switch::new("format-on-save")
                                .checked(enabled)
                                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                    this.change(cx, |s| s.format_on_save = *checked);
                                })),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_3()
                    .child("Always open sidebar")
                    .children(self.reset("sidebar.always_open", cx))
                    .child(
                        Switch::new("sidebar-always-open")
                            .checked(settings.sidebar_always_open)
                            .on_change(cx.listener(|this, v: &bool, _, cx| {
                                this.change(cx, |s| s.sidebar_always_open = *v)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_3()
                    .child("Open a new tab when the last tab closes")
                    .children(self.reset("editor.new_tab_on_last_close", cx))
                    .child(
                        Switch::new("new-tab-on-last-close")
                            .checked(settings.new_tab_on_last_close)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.change(cx, |s| s.new_tab_on_last_close = *checked)
                            })),
                    ),
            )
            .when(!settings.new_tab_on_last_close, |body| {
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .mt_3()
                        .pl_5()
                        .child("Open a new tab in projects with no tabs")
                        .children(self.reset("editor.new_tab_on_project_open", cx))
                        .child(
                            Switch::new("new-tab-on-project-open")
                                .checked(settings.new_tab_on_project_open)
                                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                    this.change(cx, |s| s.new_tab_on_project_open = *checked)
                                })),
                        ),
                )
            })
    }
}

use super::{number_box::NumberBox, window::SettingsView};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, switch::Switch};
use std::num::NonZeroU8;

impl SettingsView {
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
                    .child(self.number_box(
                        NumberBox {
                            input: self.width.state.clone(),
                            label: "Tab size in spaces",
                            value: settings.tab_size() as u8,
                            min: 1,
                            max: u8::MAX,
                            set: |s, n| s.tab_size_override = NonZeroU8::new(n),
                        },
                        cx,
                    )),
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

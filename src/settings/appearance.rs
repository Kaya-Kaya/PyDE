use super::{Settings, window::SettingsView};
use crate::{icons::Icon, theme::ColorTheme};
use gpui::{Context, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder, px};
use gpui_component::{
    Sizable,
    button::Button,
    menu::{DropdownMenu, PopupMenuItem},
};

fn title(theme: ColorTheme) -> &'static str {
    match theme {
        ColorTheme::RosePine => "Rosé Pine",
        ColorTheme::Light => "Light",
        ColorTheme::Dark => "Dark",
    }
}

impl SettingsView {
    pub(super) fn appearance(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = cx.global::<Settings>().theme;
        let view = cx.weak_entity();
        let selector = Button::new("color-theme")
            .small()
            .w(px(154.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(title(selected))
                    .child(Icon::Down.at(11.)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(154.));
                for theme in ColorTheme::ALL {
                    let handle = view.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Icon::Check
                                        .at(12.)
                                        .when(selected != theme, |icon| icon.invisible()),
                                )
                                .child(title(theme))
                        })
                        .accessibility_label(title(theme))
                        .on_click(move |_, _, cx| {
                            let _ =
                                handle.update(cx, |view, cx| view.change(cx, |s| s.theme = theme));
                        }),
                    );
                }
                menu
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .child("Color theme")
            .child(selector)
    }
}

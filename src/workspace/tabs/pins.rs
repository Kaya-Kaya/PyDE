use super::{Tabs, typography};
use crate::icons::Icon;
use gpui::{
    Action, App, Context, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, tooltip::Tooltip};

const LIMIT: usize = 9;

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = pyde, no_json)]
pub(super) struct SwitchPinnedTab(pub(super) usize);

pub(in crate::workspace) fn bind_keys(cx: &mut App) {
    let keys = if cfg!(target_os = "macos") {
        [
            "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
        ]
    } else {
        [
            "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
            "ctrl-9",
        ]
    };
    cx.bind_keys(
        keys.into_iter()
            .enumerate()
            .map(|(index, key)| KeyBinding::new(key, SwitchPinnedTab(index + 1), Some("PydeTabs"))),
    );
}

impl Tabs {
    fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        let destination = if index < self.pin_count {
            self.pin_count -= 1;
            self.pin_count
        } else {
            self.pin_count += 1;
            self.pin_count - 1
        };
        self.move_tab(index, destination, cx);
        if index >= self.pin_count && destination >= self.pin_count {
            self.save_pins(cx);
        }
    }

    pub(super) fn pin_button(
        &self,
        index: usize,
        name: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let pinned = index < self.pin_count;
        let label = if pinned { "Unpin tab" } else { "Pin tab" };
        let colors = cx.theme();
        div()
            .id("pin-tab")
            .invisible()
            .group_hover("file-tab", |button| button.visible())
            .debug_selector(|| format!("pin-tab-{index}"))
            .aria_label(format!("{label}: {name}"))
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .flex_shrink_0()
            .rounded_sm()
            .text_color(if pinned {
                colors.primary
            } else {
                colors.muted_foreground
            })
            .hover(|s| {
                s.bg(colors.foreground.opacity(0.12))
                    .text_color(colors.primary)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_pin(index, cx);
            }))
            .child(Icon::Pin.compact())
    }

    pub(super) fn switch_pin(
        &mut self,
        action: &SwitchPinnedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (1..=self.pin_count.min(LIMIT)).contains(&action.0) {
            self.explorer = None;
            self.activate(action.0 - 1, window, cx);
        }
    }

    pub(super) fn numbers(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let count = self.pin_count.min(LIMIT);
        let colors = cx.theme();
        let gap = px(4.);
        let gaps = gap * count.saturating_sub(1) as f32;
        let width = ((window.viewport_size().width - px(168.) - gaps) / count.max(1) as f32)
            .clamp(px(14.), px(28.));
        div()
            .absolute()
            .top_0()
            .left((window.viewport_size().width - width * count as f32 - gaps) / 2.)
            .h(gpui_component::TITLE_BAR_HEIGHT)
            .flex()
            .gap(gap)
            .items_center()
            .text_size(typography::secondary(cx))
            .children((1..=count).map(|number| {
                let name = self.files[number - 1].name(cx);
                div()
                    .id(("pinned-tab", number))
                    .debug_selector(|| format!("pinned-tab-{number}"))
                    .aria_label(format!("Pinned tab {number}: {name}"))
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(width)
                    .h(px(24.))
                    .rounded_md()
                    .occlude()
                    .cursor_pointer()
                    .when(self.active == number - 1, |b| {
                        b.bg(colors.accent).text_color(colors.primary)
                    })
                    .hover(|b| b.bg(colors.accent))
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.switch_pin(&SwitchPinnedTab(number), window, cx)
                    }))
                    .child(number.to_string())
            }))
    }
}

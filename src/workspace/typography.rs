//! Keep the rem layout grid fixed when changing text sizes.
use crate::settings::Settings;
use gpui::{App, Pixels, px};
use gpui_component::ActiveTheme;

pub(super) fn editor(cx: &App) -> Pixels {
    cx.theme().mono_font_size
}
pub(crate) fn interface(cx: &App) -> Pixels {
    px(cx.global::<Settings>().interface_font_size as f32)
}
pub(crate) fn secondary(cx: &App) -> Pixels {
    interface(cx) - px(2.)
}

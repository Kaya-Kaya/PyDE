//! Shared text sizes for Pyde and GPUI's built-in controls.
use crate::settings::Settings;
use gpui::{App, Pixels, px};
use gpui_component::ActiveTheme;

pub(super) fn editor(cx: &App) -> Pixels {
    cx.theme().mono_font_size
}
pub(crate) fn interface(cx: &App) -> Pixels {
    interface_size(cx.global::<Settings>())
}

fn interface_size(settings: &Settings) -> Pixels {
    px(settings.interface_font_size as f32)
}

// GPUI's completion menu, documentation, inputs, buttons and tooltips use
// text_sm (7/8 rem). Scale their row heights and text together at the root.
pub(crate) fn component_base(settings: &Settings) -> Pixels {
    interface_size(settings) / 0.875
}

pub(super) fn completion_width(cx: &App) -> Pixels {
    component_base(cx.global::<Settings>()) * 20.
}

pub(crate) fn secondary(cx: &App) -> Pixels {
    interface(cx) - px(2.)
}

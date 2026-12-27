//! Theme selection at startup, before the editor and its highlighter are created.
use gpui::App;
use gpui_component::{Theme, ThemeConfig, ThemeMode};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) enum ColorTheme {
    RosePine,
    Light,
    Dark,
}

impl ColorTheme {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "rose-pine" => Some(Self::RosePine),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub fn apply(self, cx: &mut App) {
        match self {
            Self::RosePine => {
                let theme: ThemeConfig =
                    serde_json::from_str(include_str!("../assets/rose-pine.json"))
                        .expect("invalid bundled Rosé Pine theme");
                Theme::update(cx, |current| current.apply_config(&Rc::new(theme)));
            }
            Self::Light => Theme::change(ThemeMode::Light, None, cx),
            Self::Dark => Theme::change(ThemeMode::Dark, None, cx),
        }
    }
}

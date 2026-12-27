//! Theme selection at startup and from Settings.
use gpui::App;
use gpui_component::{Theme, ThemeConfig, ThemeRegistry};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ColorTheme {
    RosePine,
    Light,
    Dark,
}

impl ColorTheme {
    pub const ALL: [Self; 3] = [Self::RosePine, Self::Light, Self::Dark];

    pub fn key(self) -> &'static str {
        match self {
            Self::RosePine => "rose-pine",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.key() == name)
    }

    pub fn apply(self, cx: &mut App) {
        let config = match self {
            Self::RosePine => {
                let theme: ThemeConfig =
                    serde_json::from_str(include_str!("../assets/rose-pine.json"))
                        .expect("invalid bundled Rosé Pine theme");
                Rc::new(theme)
            }
            Self::Light => ThemeRegistry::global(cx).default_light_theme().clone(),
            Self::Dark => ThemeRegistry::global(cx).default_dark_theme().clone(),
        };
        Theme::update(cx, |current| current.apply_config(&config));
    }
}

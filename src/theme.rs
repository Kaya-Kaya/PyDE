//! Theme selection at startup and from Settings.
mod palette;
use gpui::{App, Window};
use gpui_component::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Appearance {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ColorTheme {
    key: &'static str,
    pub title: &'static str,
}

impl ColorTheme {
    pub const DEFAULT: Self = Self::new("default", "Default");
    pub const ALL: [Self; 12] = [
        Self::DEFAULT,
        Self::new("rose-pine", "Rosé Pine"),
        Self::new("catppuccin", "Catppuccin"),
        Self::new("dracula", "Dracula"),
        Self::new("gruvbox", "Gruvbox"),
        Self::new("tokyo-night", "Tokyo Night"),
        Self::new("everforest", "Everforest"),
        Self::new("solarized", "Solarized"),
        Self::new("kanagawa", "Kanagawa"),
        Self::new("ayu", "Ayu"),
        Self::new("github", "GitHub"),
        Self::new("nord", "Nord"),
    ];

    const fn new(key: &'static str, title: &'static str) -> Self {
        Self { key, title }
    }

    pub fn key(self) -> &'static str {
        self.key
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.key() == name)
    }

    pub fn appearance(self, preference: Appearance) -> Appearance {
        if self == Self::DEFAULT {
            return preference;
        }
        let family = palette::bundled(self.key);
        match (family.dark, family.light) {
            (Some(_), None) => Appearance::Dark,
            (None, Some(_)) => Appearance::Light,
            _ => preference,
        }
    }

    pub fn apply(self, preference: Appearance, cx: &mut App) {
        let mode = match self.appearance(preference) {
            Appearance::System => cx.window_appearance().into(),
            Appearance::Light => ThemeMode::Light,
            Appearance::Dark => ThemeMode::Dark,
        };
        self.apply_mode(mode, cx);
    }

    pub fn palette(self, mode: ThemeMode, cx: &App) -> Rc<ThemeConfig> {
        if self == Self::DEFAULT {
            let registry = ThemeRegistry::global(cx);
            return if mode.is_dark() {
                registry.default_dark_theme()
            } else {
                registry.default_light_theme()
            }
            .clone();
        }
        let family = palette::bundled(self.key);
        if mode.is_dark() {
            family.dark.or(family.light)
        } else {
            family.light.or(family.dark)
        }
        .expect("missing palette")
    }

    fn apply_mode(self, mode: ThemeMode, cx: &mut App) {
        let config = self.palette(mode, cx);
        Theme::update(cx, |current| current.apply_config(&config));
    }
}

pub(crate) fn follow_system(window: &Window, cx: &mut App) {
    let sync = |window: &Window, cx: &mut App| {
        let settings = *cx.global::<crate::settings::Settings>();
        let mode = ThemeMode::from(window.appearance());
        if settings.theme.appearance(settings.appearance) == Appearance::System
            && Theme::global(cx).mode != mode
        {
            settings.theme.apply_mode(mode, cx);
        }
    };
    sync(window, cx);
    window
        .observe_window_appearance(move |window, cx| sync(window, cx))
        .detach();
}

#[gpui::test]
fn every_theme_switches_editor_and_workspace_together(cx: &mut gpui::TestAppContext) {
    use gpui_component::ActiveTheme;
    cx.update(gpui_component::init);
    for theme in ColorTheme::ALL {
        cx.update(|cx| {
            theme.apply(Appearance::Dark, cx);
            let dark = cx.theme().background;
            assert!(cx.theme().is_dark(), "{}", theme.title);
            let dark_editor = cx.theme().highlight_theme.style.editor_background.unwrap();
            assert_eq!(cx.theme().highlight_theme.appearance, ThemeMode::Dark);
            theme.apply(Appearance::Light, cx);
            if theme.key() == "nord" {
                assert_eq!(cx.theme().background, dark);
                assert_eq!(theme.appearance(Appearance::System), Appearance::Dark);
            } else {
                assert!(!cx.theme().is_dark(), "{}", theme.title);
                assert_ne!(cx.theme().background, dark);
                assert_eq!(cx.theme().highlight_theme.appearance, ThemeMode::Light);
                assert_ne!(
                    cx.theme().highlight_theme.style.editor_background,
                    Some(dark_editor)
                );
                assert_eq!(theme.appearance(Appearance::System), Appearance::System);
            }
        });
    }
}

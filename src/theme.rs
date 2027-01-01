//! Theme selection at startup and from Settings.
#[cfg(target_os = "macos")]
mod macos;
mod palette;
use crate::settings::Settings;
use gpui::{App, Window, WindowBackgroundAppearance};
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
    pub const ALL: [Self; 14] = [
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
        Self::new("pink-candy", "Pink Candy"),
        Self::new("vscode", "VS Code"),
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
        match (family.dark.is_empty(), family.light.is_empty()) {
            (false, true) => Appearance::Dark,
            (true, false) => Appearance::Light,
            _ => preference,
        }
    }

    pub fn variant_choices(self, mode: ThemeMode, cx: &App) -> Vec<(String, bool)> {
        if self == Self::DEFAULT {
            return Vec::new();
        }
        let family = palette::bundled(self.key);
        let variants = family.variants(mode);
        if variants.len() < 2 {
            return Vec::new();
        }
        let selected = self.palette(mode, cx);
        variants
            .iter()
            .map(|v| (v.label.clone(), Rc::ptr_eq(&v.config, &selected)))
            .collect()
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
        let variants = family.variants(mode);
        cx.try_global::<Settings>()
            .and_then(|settings| settings.theme_variants.get(self.key))
            .and_then(|choices| choices.get(if mode.is_dark() { "dark" } else { "light" }))
            .and_then(|label| variants.iter().find(|v| v.label == *label))
            .or_else(|| variants.first())
            .or_else(|| family.dark.first().or(family.light.first()))
            .expect("missing palette")
            .config
            .clone()
    }

    fn apply_mode(self, mode: ThemeMode, cx: &mut App) {
        let config = self.palette(mode, cx);
        let settings = cx.try_global::<Settings>().cloned();
        let fonts = settings.as_ref().map(|s| s.resolved_fonts(cx));
        Theme::update(cx, |current| {
            current.apply_config(&config);
            if let (Some((editor, interface)), Some(s)) = (fonts, &settings) {
                current.font_size = crate::workspace::typography::component_base(s);
                current.mono_font_family = editor;
                current.font_family = interface;
                current.mono_font_size = gpui::px(s.editor_font_size as f32);
            }
        });
        if let Some(settings) = settings {
            set_background(settings, cx);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Backdrop(WindowBackgroundAppearance, u8);
impl gpui::Global for Backdrop {}

pub(crate) fn adjustable_blur() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

impl Backdrop {
    fn new(settings: &Settings) -> Self {
        let mode = backdrop(settings);
        Self(
            mode,
            if mode == WindowBackgroundAppearance::Blurred {
                settings.blur_radius
            } else {
                0
            },
        )
    }

    fn apply(self, window: &Window, previous: Option<Self>) {
        #[cfg(target_os = "macos")]
        if adjustable_blur() {
            // The radius replaces the fixed visual effect, rather than stacking two blurs.
            let surface = if self.0 == WindowBackgroundAppearance::Blurred {
                WindowBackgroundAppearance::Transparent
            } else {
                self.0
            };
            if previous.map(|old| old.0) != Some(self.0) {
                window.set_background_appearance(surface);
            }
            if (self.1 != 0 || previous.is_some_and(|old| old.1 != 0))
                && !macos::set_radius(window, self.1)
            {
                window.set_background_appearance(self.0);
            }
            return;
        }
        if previous.map(|old| old.0) != Some(self.0) {
            window.set_background_appearance(self.0);
        }
    }
}

// With transparency on, let the window's single tinted surface show through
// panel headers instead of stacking additional backgrounds over it.
pub(crate) fn panel_background(cx: &App, color: gpui::Hsla) -> gpui::Hsla {
    if cx
        .try_global::<Backdrop>()
        .is_some_and(|b| b.0 != WindowBackgroundAppearance::Opaque)
    {
        gpui::transparent_black()
    } else {
        color
    }
}

pub(crate) fn set_background(settings: Settings, cx: &mut App) {
    let opacity = if settings.transparency {
        settings.background_opacity
    } else {
        1.
    };
    let next = Backdrop::new(&settings);
    let changed = cx.try_global::<Backdrop>().is_none_or(|b| b.0 != next.0);
    let theme = Theme::global_mut(cx);
    theme.tokens.background.background = theme.background.opacity(opacity).into();
    // The editor paints its own gutter and caret row over the root. Rebuild
    // from the original palette when toggling or switching themes.
    if changed
        || (opacity < 1.
            && theme
                .highlight_theme
                .style
                .editor_gutter_background
                .is_none())
    {
        let original = if theme.is_dark() {
            &theme.dark_theme
        } else {
            &theme.light_theme
        };
        if let Some(style) = &original.highlight {
            let mut style = style.clone();
            if opacity < 1. {
                style.editor_gutter_background = Some(gpui::transparent_black());
                style.editor_active_line = Some(theme.foreground.opacity(0.06));
            }
            std::sync::Arc::make_mut(&mut theme.highlight_theme).style = style;
        }
    }
    if cx.try_global::<Backdrop>() != Some(&next) {
        cx.set_global(next);
    }
    cx.refresh_windows();
}

pub(crate) fn backdrop(settings: &Settings) -> WindowBackgroundAppearance {
    if !settings.transparency || settings.background_opacity >= 1. {
        WindowBackgroundAppearance::Opaque
    } else if settings.background_blur {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Transparent
    }
}

pub(crate) fn follow_system(window: &mut Window, cx: &mut App) {
    let current = std::cell::Cell::new(*cx.global::<Backdrop>());
    current.get().apply(window, None);
    window
        .observe_global::<Backdrop>(cx, move |window, cx| {
            let next = *cx.global::<Backdrop>();
            next.apply(window, Some(current.replace(next)));
        })
        .detach();
    let sync = |window: &Window, cx: &mut App| {
        let settings = cx.global::<crate::settings::Settings>();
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

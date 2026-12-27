use crate::theme::ColorTheme;
use serde::Deserialize;
use std::num::NonZeroU8;

#[derive(Default, Deserialize)]
struct Preferences {
    theme: Option<String>,
    format_on_save: Option<bool>,
    tab_size: Option<NonZeroU8>,
}

pub(crate) struct Settings {
    pub theme: ColorTheme,
    pub format_on_save: bool,
    pub tab_size_override: Option<NonZeroU8>,
}

impl gpui::Global for Settings {}

impl Default for Settings {
    fn default() -> Self {
        Self::from_preferences(Preferences::default())
    }
}

impl Settings {
    fn defaults() -> &'static Preferences {
        static DEFAULTS: std::sync::LazyLock<Preferences> = std::sync::LazyLock::new(|| {
            serde_json::from_str(include_str!("../assets/default-settings.json"))
                .expect("invalid bundled settings")
        });
        &DEFAULTS
    }

    pub fn tab_size(&self) -> usize {
        self.tab_size_override
            .or(Self::defaults().tab_size)
            .expect("missing tab_size")
            .get() as usize
    }

    fn from_preferences(user: Preferences) -> Self {
        let theme = user
            .theme
            .as_deref()
            .and_then(ColorTheme::parse)
            .or_else(|| {
                Self::defaults()
                    .theme
                    .as_deref()
                    .and_then(ColorTheme::parse)
            })
            .expect("invalid bundled theme");
        Self {
            theme,
            format_on_save: user
                .format_on_save
                .or(Self::defaults().format_on_save)
                .expect("missing format_on_save"),
            tab_size_override: user.tab_size,
        }
    }

    pub fn load() -> Self {
        let Some(dir) = dirs::config_dir() else {
            return Self::default();
        };
        let path = dir.join("pyde/settings.json");
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(settings) => return Self::from_preferences(settings),
                Err(err) => eprintln!("{}: {err}", path.display()),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
            Err(err) => eprintln!("{}: {err}", path.display()),
        }
        Self::default()
    }
}

#[gpui::test]
fn configured_theme_reaches_the_editor_and_workspace(cx: &mut gpui::TestAppContext) {
    use gpui_component::{ActiveTheme, ThemeMode};
    cx.update(gpui_component::init);
    for (config, mode) in [
        (r#"{"theme":"light"}"#, ThemeMode::Light),
        (r#"{"theme":"dark"}"#, ThemeMode::Dark),
        (r#"{"tab_size":2}"#, ThemeMode::Dark),
    ] {
        let settings = Settings::from_preferences(serde_json::from_str(config).unwrap());
        cx.update(|cx| {
            settings.theme.apply(cx);
            assert_eq!(cx.theme().mode, mode);
            assert_eq!(cx.theme().highlight_theme.appearance, mode);
        });
    }
    cx.update(|cx| {
        assert_eq!(cx.theme().background, gpui::rgb(0x191724).into());
        assert_eq!(
            cx.theme().highlight_theme.style.editor_background,
            Some(cx.theme().background)
        );
    });
}

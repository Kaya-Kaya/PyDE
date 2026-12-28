mod appearance;
mod editor;
mod shortcuts;
mod window;

use crate::theme::{Appearance, ColorTheme};
use serde::Deserialize;
use std::num::NonZeroU8;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
pub(crate) use window::init;

#[derive(Default, Deserialize)]
struct Preferences {
    theme: Option<String>,
    appearance: Option<Appearance>,
    transparency: Option<bool>,
    blur_radius: Option<u8>,
    background_opacity: Option<f32>,
    background_blur: Option<bool>,
    format_on_save: Option<bool>,
    tab_size: Option<NonZeroU8>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Settings {
    pub theme: ColorTheme,
    pub appearance: Appearance,
    pub transparency: bool,
    pub blur_radius: u8,
    pub background_opacity: f32,
    pub background_blur: bool,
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
            serde_json::from_str(include_str!("../../assets/default-settings.json"))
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
        // Earlier settings stored the built-in palette as the theme name.
        let legacy_mode = match user.theme.as_deref() {
            Some("light") => Some(Appearance::Light),
            Some("dark") => Some(Appearance::Dark),
            _ => None,
        };
        let theme = user
            .theme
            .as_deref()
            .and_then(ColorTheme::parse)
            .or_else(|| legacy_mode.map(|_| ColorTheme::DEFAULT))
            .or_else(|| {
                Self::defaults()
                    .theme
                    .as_deref()
                    .and_then(ColorTheme::parse)
            })
            .expect("invalid bundled theme");
        Self {
            theme,
            // Before the master switch, any opacity below 100% enabled transparency.
            transparency: user
                .transparency
                .or_else(|| user.background_opacity.map(|a| a < 1.))
                .or(Self::defaults().transparency)
                .expect("missing transparency"),
            blur_radius: user
                .blur_radius
                .or(Self::defaults().blur_radius)
                .expect("missing blur_radius")
                .min(100),
            background_opacity: user
                .background_opacity
                .or(Self::defaults().background_opacity)
                .expect("missing background_opacity")
                .clamp(0., 1.),
            background_blur: user
                .background_blur
                .or(Self::defaults().background_blur)
                .expect("missing background_blur"),
            appearance: user
                .appearance
                .or(legacy_mode)
                .or(Self::defaults().appearance)
                .expect("missing appearance"),
            format_on_save: user
                .format_on_save
                .or(Self::defaults().format_on_save)
                .expect("missing format_on_save"),
            tab_size_override: user.tab_size,
        }
    }

    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("pyde/settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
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

    // Patch just the changed preferences. In particular, leave an implicit tab
    // width unset so Ruff continues to follow the project's configuration.
    fn persist(&self, previous: Self, path: &Path) -> anyhow::Result<()> {
        Self::patch(path, |values| {
            if self.theme != previous.theme || self.appearance != previous.appearance {
                values.insert("theme".into(), self.theme.key().into());
                values.insert("appearance".into(), serde_json::json!(self.appearance));
            }
            if self.tab_size_override != previous.tab_size_override {
                values.insert("tab_size".into(), self.tab_size().into());
            }
            if self.transparency != previous.transparency {
                values.insert("transparency".into(), self.transparency.into());
            }
            if self.blur_radius != previous.blur_radius {
                values.insert("blur_radius".into(), self.blur_radius.into());
            }
            if self.background_opacity != previous.background_opacity {
                values.insert(
                    "background_opacity".into(),
                    serde_json::json!(self.background_opacity),
                );
            }
            if self.background_blur != previous.background_blur {
                values.insert("background_blur".into(), self.background_blur.into());
            }
            if self.format_on_save != previous.format_on_save {
                values.insert("format_on_save".into(), self.format_on_save.into());
            }
        })
    }

    fn patch(
        path: &Path,
        update: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
    ) -> anyhow::Result<()> {
        let mut values = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(err) => return Err(err.into()),
        };
        update(&mut values);
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid settings path"))?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, &values)?;
        writeln!(file)?;
        file.persist(path)?;
        Ok(())
    }
}

#[test]
fn changing_theme_preserves_partial_settings_and_unknown_keys() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"format_on_save":false,"other":42}"#)?;
    let previous = Settings::from_preferences(serde_json::from_slice(&fs::read(&path)?)?);
    Settings {
        theme: ColorTheme::parse("rose-pine").unwrap(),
        appearance: Appearance::Light,
        ..previous
    }
    .persist(previous, &path)?;
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(
        saved,
        serde_json::json!({"format_on_save":false,"other":42,"theme":"rose-pine","appearance":"light"})
    );
    fs::write(&path, "{")?;
    assert!(previous.persist(previous, &path).is_err());
    assert_eq!(fs::read_to_string(path)?, "{");
    Ok(())
}

#[gpui::test]
fn configured_theme_reaches_the_editor_and_workspace(cx: &mut gpui::TestAppContext) {
    use gpui_component::{ActiveTheme, ThemeMode};
    cx.update(gpui_component::init);
    for (config, mode) in [
        (r#"{"theme":"light"}"#, ThemeMode::Light),
        (r#"{"theme":"dark"}"#, ThemeMode::Dark),
        (
            r#"{"theme":"rose-pine","appearance":"light"}"#,
            ThemeMode::Light,
        ),
        (
            r#"{"theme":"rose-pine","appearance":"dark"}"#,
            ThemeMode::Dark,
        ),
    ] {
        let settings = Settings::from_preferences(serde_json::from_str(config).unwrap());
        cx.update(|cx| {
            settings.theme.apply(settings.appearance, cx);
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
        ColorTheme::DEFAULT.apply(Appearance::Dark, cx);
        assert_ne!(cx.theme().background, gpui::rgb(0x191724).into());
        assert_eq!(cx.theme().mode, ThemeMode::Dark);
    });
}

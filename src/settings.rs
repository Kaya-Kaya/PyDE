use serde::Deserialize;
use std::num::NonZeroU8;

#[derive(Default, Deserialize)]
struct Preferences {
    format_on_save: Option<bool>,
    tab_size: Option<NonZeroU8>,
}

pub(crate) struct Settings {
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
        Self {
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

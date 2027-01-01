mod appearance;
mod editor;
mod fonts;
mod new_tab;
mod number_box;
mod shortcuts;
pub(crate) use shortcuts::palette_bindings;
mod window;

use crate::{
    project::metadata,
    theme::{Appearance, ColorTheme},
};
use anyhow::{Context as _, Result};
use gpui::App;
use std::{
    collections::BTreeMap,
    num::NonZeroU8,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use toml::{Table, Value};
pub(crate) use window::{OpenSettings, init};

type ThemeVariants = BTreeMap<String, BTreeMap<String, String>>;
static DEFAULTS: LazyLock<Table> = LazyLock::new(|| {
    include_str!("../../assets/default-settings.toml")
        .parse()
        .expect("invalid bundled defaults")
});

#[derive(Clone, PartialEq)]
pub(crate) struct Settings {
    pub editor_font: Option<String>,
    pub interface_font: Option<String>,
    pub editor_font_size: u8,
    pub interface_font_size: u8,
    pub theme: ColorTheme,
    pub theme_variants: ThemeVariants,
    pub new_tab: new_tab::Visibility,
    pub appearance: Appearance,
    pub sidebar_always_open: bool,
    pub warn_on_early_exit: bool,
    pub transparency: bool,
    pub blur_radius: u8,
    pub background_opacity: f32,
    pub background_blur: bool,
    pub format_on_save: bool,
    pub new_tab_on_last_close: bool,
    pub new_tab_on_project_open: bool,
    pub tab_size_override: Option<NonZeroU8>,
}
impl gpui::Global for Settings {}
impl Default for Settings {
    fn default() -> Self {
        Self::from_preferences(Table::new())
    }
}

fn merge(base: &mut Table, overlay: &Table) {
    for (key, value) in overlay {
        if let (Some(Value::Table(old)), Value::Table(new)) = (base.get_mut(key), value) {
            merge(old, new);
        } else {
            base.insert(key.clone(), value.clone());
        }
    }
}

fn load(path: Option<&Path>) -> Table {
    let Some(path) = path else {
        return Table::new();
    };
    metadata::read(path)
        .and_then(|s| Ok(s.parse()?))
        .unwrap_or_else(|err| {
            eprintln!("{}: {err}", path.display());
            Table::new()
        })
}

#[derive(Default)]
struct Layers {
    global: Table,
    local: Table,
    path: Option<PathBuf>,
}
impl gpui::Global for Layers {}

impl Layers {
    fn effective(&self) -> Table {
        let mut values = self.global.clone();
        let mut local = self.local.clone();
        if let Some(terminal) = local.get_mut("terminal").and_then(Value::as_table_mut) {
            terminal.remove("warn_on_early_exit");
        }
        merge(&mut values, &local);
        values
    }
    fn layer(&self, local: bool) -> &Table {
        if local { &self.local } else { &self.global }
    }
    fn read(path: Option<PathBuf>) -> Self {
        Self {
            global: load(Settings::path().as_deref()),
            local: load(path.as_deref()),
            path,
        }
    }
}

pub(crate) fn folder(root: Option<&Path>, cx: &mut App) {
    let path = root.map(|dir| dir.join(".pyde/settings.toml"));
    let layers = Layers::read(path);
    let values = layers.effective();
    let next = Settings::from_preferences(values.clone());
    cx.set_global(layers);
    cx.set_global(next.clone());
    next.theme.apply(next.appearance, cx);
    shortcuts::reload(&values, cx);
}

fn get<'a>(table: &'a Table, keys: &[&str]) -> Option<&'a Value> {
    let (first, rest) = keys.split_first()?;
    rest.iter()
        .try_fold(table.get(*first)?, |v, key| v.get(*key))
}

fn patch(path: &Path, changes: Vec<(Vec<String>, Option<Value>)>) -> Result<()> {
    let mut doc = metadata::read(path)?.parse::<toml_edit::DocumentMut>()?;
    for (keys, value) in changes {
        let (key, parents) = keys.split_last().context("Missing setting name")?;
        let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for k in parents {
            if !table.contains_key(k) {
                table.insert(k, toml_edit::Item::Table(Default::default()));
            }
            table = table
                .get_mut(k)
                .and_then(|v| v.as_table_like_mut())
                .context("Expected settings table")?;
        }
        if let Some(value) = value {
            let mut new = match value {
                Value::String(v) => toml_edit::Value::from(v),
                Value::Boolean(v) => v.into(),
                Value::Integer(v) => v.into(),
                Value::Array(items) => {
                    let mut array = toml_edit::Array::new();
                    for item in items {
                        array.push(item.as_str().context("Expected an item name")?);
                    }
                    toml_edit::Value::Array(array)
                }
                _ => anyhow::bail!("Invalid setting value"),
            };
            if let Some(old) = table.get_mut(key).and_then(|i| i.as_value_mut()) {
                *new.decor_mut() = old.decor().clone();
                *old = new;
            } else {
                table.insert(key, toml_edit::value(new));
            }
        } else {
            table.remove(key);
        }
    }
    if let Some(dir) = path.parent().filter(|p| p.ends_with(".pyde")) {
        metadata::ensure_ignore(dir.parent().context("Missing workspace")?)?;
    }
    metadata::write(path, &doc.to_string())
}

impl Settings {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("pyde/settings.toml"))
    }
    pub fn tab_size(&self) -> usize {
        self.tab_size_override.map_or_else(
            || DEFAULTS["editor"]["tab_size"].as_integer().unwrap() as usize,
            |v| v.get() as usize,
        )
    }
    fn from_preferences(user: Table) -> Self {
        let field = |s: &str, k: &str| get(&user, &[s, k]).unwrap_or(&DEFAULTS[s][k]);
        let appearance = |k: &str| field("appearance", k);
        let number = |key: &str| {
            appearance(key)
                .as_integer()
                .and_then(|n| u8::try_from(n).ok())
                .unwrap_or_else(|| DEFAULTS["appearance"][key].as_integer().unwrap() as u8)
        };
        let boolean = |s: &str, k: &str| {
            field(s, k)
                .as_bool()
                .unwrap_or_else(|| DEFAULTS[s][k].as_bool().unwrap())
        };
        let font = |k: &str| {
            appearance(k)
                .as_str()
                .filter(|s| *s != "Default")
                .map(str::to_owned)
        };
        Self {
            new_tab: new_tab::Visibility::read(&user),
            theme: appearance("theme")
                .as_str()
                .and_then(ColorTheme::parse)
                .unwrap_or(ColorTheme::DEFAULT),
            appearance: appearance("mode")
                .clone()
                .try_into()
                .unwrap_or(Appearance::System),
            theme_variants: get(&user, &["appearance", "variants"])
                .cloned()
                .and_then(|v| v.try_into().ok())
                .unwrap_or_default(),
            editor_font: font("editor_font"),
            interface_font: font("interface_font"),
            editor_font_size: fonts::EDITOR_SIZES.clamp_size(number("editor_font_size")),
            interface_font_size: fonts::INTERFACE_SIZES.clamp_size(number("interface_font_size")),
            sidebar_always_open: boolean("sidebar", "always_open"),
            warn_on_early_exit: boolean("terminal", "warn_on_early_exit"),
            transparency: boolean("appearance", "transparency"),
            blur_radius: number("blur_radius").min(100),
            background_blur: boolean("appearance", "blur"),
            background_opacity: (100 - number("transparency_amount").min(100)) as f32 / 100.,
            format_on_save: boolean("editor", "format_on_save"),
            new_tab_on_last_close: boolean("editor", "new_tab_on_last_close"),
            new_tab_on_project_open: boolean("editor", "new_tab_on_project_open"),
            tab_size_override: get(&user, &["editor", "tab_size"])
                .and_then(Value::as_integer)
                .and_then(|n| u8::try_from(n).ok())
                .and_then(NonZeroU8::new),
        }
    }

    fn persist(&self, old: &Self, path: &Path) -> Result<()> {
        let mut changes = Vec::new();
        let mut set = |section: &str, key: &str, value: Value| {
            changes.push((vec![section.into(), key.into()], Some(value)))
        };
        macro_rules! field {
            ($field:ident,$section:literal,$key:literal,$value:expr) => {
                if self.$field != old.$field {
                    set($section, $key, ($value).into());
                }
            };
        }
        field!(theme, "appearance", "theme", self.theme.key());
        field!(
            appearance,
            "appearance",
            "mode",
            Value::try_from(self.appearance)?
        );
        field!(
            editor_font,
            "appearance",
            "editor_font",
            self.editor_font.as_deref().unwrap_or("Default")
        );
        field!(
            interface_font,
            "appearance",
            "interface_font",
            self.interface_font.as_deref().unwrap_or("Default")
        );
        field!(
            editor_font_size,
            "appearance",
            "editor_font_size",
            self.editor_font_size as i64
        );
        field!(
            interface_font_size,
            "appearance",
            "interface_font_size",
            self.interface_font_size as i64
        );
        field!(
            transparency,
            "appearance",
            "transparency",
            self.transparency
        );
        field!(
            background_opacity,
            "appearance",
            "transparency_amount",
            ((1. - self.background_opacity) * 100.).round() as i64
        );
        field!(background_blur, "appearance", "blur", self.background_blur);
        field!(
            blur_radius,
            "appearance",
            "blur_radius",
            self.blur_radius as i64
        );
        field!(
            warn_on_early_exit,
            "terminal",
            "warn_on_early_exit",
            self.warn_on_early_exit
        );
        field!(
            sidebar_always_open,
            "sidebar",
            "always_open",
            self.sidebar_always_open
        );
        field!(
            format_on_save,
            "editor",
            "format_on_save",
            self.format_on_save
        );
        field!(
            new_tab_on_last_close,
            "editor",
            "new_tab_on_last_close",
            self.new_tab_on_last_close
        );
        field!(
            new_tab_on_project_open,
            "editor",
            "new_tab_on_project_open",
            self.new_tab_on_project_open
        );
        field!(
            tab_size_override,
            "editor",
            "tab_size",
            self.tab_size() as i64
        );
        if self.new_tab.recent_limit != old.new_tab.recent_limit {
            changes.push((
                vec!["appearance".into(), "new_tab".into(), "recent_limit".into()],
                Some(Value::Integer(self.new_tab.recent_limit as i64)),
            ));
        }
        for (key, value) in self.new_tab.changes(&old.new_tab) {
            changes.push((
                vec!["appearance".into(), "new_tab".into(), key],
                Some(value.into()),
            ));
        }
        for (group, order) in &self.new_tab.order {
            if old.new_tab.order.get(group) != Some(order) {
                changes.push((
                    vec![
                        "appearance".into(),
                        "new_tab".into(),
                        "order".into(),
                        group.clone(),
                    ],
                    Some(Value::try_from(order)?),
                ));
            }
        }
        for (family, modes) in &self.theme_variants {
            for (mode, choice) in modes {
                if old.theme_variants.get(family).and_then(|m| m.get(mode)) != Some(choice) {
                    changes.push((
                        vec![
                            "appearance".into(),
                            "variants".into(),
                            family.clone(),
                            mode.clone(),
                        ],
                        Some(choice.clone().into()),
                    ));
                }
            }
        }
        patch(path, changes)
    }

    fn quick_change(keys: &[&str], edit: impl FnOnce(&mut Self), cx: &mut App) -> Result<()> {
        let path = cx
            .try_global::<Layers>()
            .filter(|l| get(&l.local, keys).is_some())
            .and_then(|l| l.path.clone())
            .or_else(Self::path)
            .context("No configuration directory")?;
        let previous = cx.global::<Self>();
        let mut next = previous.clone();
        edit(&mut next);
        next.persist(previous, &path)?;
        Self::refresh(next, cx);
        Ok(())
    }
    pub(crate) fn set_sidebar_mode(always_open: bool, cx: &mut App) -> Result<()> {
        Self::quick_change(
            &["sidebar", "always_open"],
            |s| s.sidebar_always_open = always_open,
            cx,
        )
    }
    pub(crate) fn disable_early_exit_warning(cx: &mut App) -> Result<()> {
        let path = Self::path().context("No configuration directory")?;
        let previous = cx.global::<Self>();
        let mut next = previous.clone();
        next.warn_on_early_exit = false;
        next.persist(previous, &path)?;
        Self::refresh(next, cx);
        Ok(())
    }
    fn refresh(mut next: Self, cx: &mut App) {
        if let Some(layers) = cx.try_global::<Layers>() {
            let layers = Layers::read(layers.path.clone());
            let values = layers.effective();
            next = Self::from_preferences(values.clone());
            cx.set_global(layers);
            shortcuts::reload(&values, cx);
        }
        cx.set_global(next.clone());
        next.theme.apply(next.appearance, cx);
    }
}

#[test]
fn local_overrides_merge_and_preserve_comments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(".pyde/settings.toml");
    let global = "[editor]\ntab_size=2\n[appearance.variants.gruvbox]\nlight='Soft'\n".parse()?;
    metadata::write(
        &path,
        "[editor]\nformat_on_save = true # keep\nunknown=7\n[appearance.variants.gruvbox]\ndark='Hard'\n",
    )?;
    let layers = Layers {
        global,
        local: load(Some(&path)),
        path: Some(path.clone()),
    };
    let old = Settings::from_preferences(layers.effective());
    assert_eq!(old.tab_size(), 2);
    assert_eq!(old.theme_variants["gruvbox"].len(), 2);
    Settings {
        format_on_save: false,
        ..old.clone()
    }
    .persist(&old, &path)?;
    let saved = metadata::read(&path)?;
    assert!(
        saved.contains("false # keep")
            && saved.contains("unknown=7")
            && !saved.contains("tab_size")
    );
    Ok(())
}

#[gpui::test]
fn configured_theme_reaches_the_editor_and_workspace(cx: &mut gpui::TestAppContext) {
    use gpui_component::{ActiveTheme, ThemeMode};
    cx.update(gpui_component::init);
    for (name, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        let settings = Settings::from_preferences(
            format!("[appearance]\ntheme='rose-pine'\nmode='{name}'")
                .parse()
                .unwrap(),
        );
        cx.update(|cx| {
            settings.theme.apply(settings.appearance, cx);
            assert_eq!(cx.theme().mode, mode);
            assert_eq!(cx.theme().highlight_theme.appearance, mode);
        });
    }
    cx.update(|cx| assert_eq!(cx.theme().background, gpui::rgb(0x191724).into()));
}

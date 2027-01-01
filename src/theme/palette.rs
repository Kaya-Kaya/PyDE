//! PyDE's GPUI mappings for the adapted palettes in assets/palettes.json.
//! Sources and permissions: THIRD_PARTY_NOTICES.md.
use gpui_component::{ThemeConfig, ThemeMode};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Deserialize)]
struct Palette {
    name: String,
    base: String,
    surface: String,
    overlay: String,
    border: String,
    selection: String,
    text: String,
    muted: String,
    accent: String,
    red: String,
    yellow: String,
    green: String,
    blue: String,
    purple: String,
    keyword: String,
    function: String,
    string: String,
    number: String,
    r#type: String,
    line: Option<String>,
    gutter: Option<String>,
    caret: Option<String>,
    list_border: Option<String>,
    boolean: Option<String>,
    operator: Option<String>,
    property: Option<String>,
    variable: Option<String>,
    active_gutter: Option<String>,
    comment: Option<String>,
    popover: Option<String>,
    accent_text: Option<String>,
    accent_hover: Option<String>,
    active_surface: Option<String>,
}

impl Palette {
    fn config(&self, mode: ThemeMode) -> Rc<ThemeConfig> {
        let gutter = self.gutter.as_ref().unwrap_or(&self.muted);
        let comment = self.comment.as_ref().unwrap_or(&self.muted);
        let active_surface = self.active_surface.as_ref().unwrap_or(&self.border);
        let mut colors = json!({
            "background": self.base, "foreground": self.text, "border": self.border,
            "caret": self.caret.as_ref().unwrap_or(&self.text), "selection.background": self.selection,
            "accent.background": active_surface, "accent.foreground": self.text,
            "primary.background": self.accent, "primary.foreground": self.accent_text.as_ref().unwrap_or(&self.base),
            "primary.hover.background": self.accent_hover.as_ref().unwrap_or(&self.function),
            "secondary.background": self.overlay, "secondary.foreground": self.text,
            "secondary.hover.background": active_surface, "secondary.active.background": self.selection,
            "muted.background": self.surface, "muted.foreground": self.muted,
            "popover.background": self.popover.as_ref().unwrap_or(&self.surface), "popover.foreground": self.text,
            "input.border": self.border, "ring": self.accent, "drag.border": self.blue
        });
        let controls = json!({
            "list.background": self.surface, "list.hover.background": self.overlay,
            "list.active.background": active_surface,
            "list.active.border": self.list_border.as_ref().unwrap_or(&self.blue),
            "list.highlight.foreground": self.blue,
            "scrollbar.background": format!("{}00", self.base),
            "scrollbar.thumb.background": self.border, "scrollbar.thumb.hover.background": gutter,
            "link": self.blue, "link.hover": self.function,
            "danger.background": self.red, "danger.foreground": self.base,
            "warning.background": self.yellow, "info.background": self.blue,
            "success.background": self.green,
            "base.red": self.red, "base.yellow": self.yellow, "base.blue": self.blue,
            "base.green": self.green, "base.magenta": self.purple, "base.cyan": self.r#type
        });
        if let (Some(colors), serde_json::Value::Object(controls)) =
            (colors.as_object_mut(), controls)
        {
            colors.extend(controls);
        }
        let syntax = json!({
            "attribute": {"color": self.purple},
            "boolean": {"color": self.boolean.as_ref().unwrap_or(&self.number)},
            "comment": {"color": comment, "font_style": "italic"},
            "comment.doc": {"color": comment}, "constant": {"color": self.number},
            "constructor": {"color": self.r#type}, "embedded": {"color": self.text},
            "title": {"color": self.blue, "font_weight": 600},
            "emphasis": {"color": self.purple, "font_style": "italic"},
            "emphasis.strong": {"color": self.yellow, "font_weight": 700},
            "link_text": {"color": self.blue},
            "link_uri": {"color": self.r#type, "font_style": "italic"},
            "text.code.span": {"color": self.string},
            "text.literal": {"color": self.string},
            "function": {"color": self.function}, "keyword": {"color": self.keyword},
            "number": {"color": self.number}, "operator": {"color": self.operator.as_ref().unwrap_or(&self.blue)},
            "property": {"color": self.property.as_ref().unwrap_or(&self.blue)}, "punctuation": {"color": self.muted},
            "string": {"color": self.string}, "string.escape": {"color": self.function},
            "string.regex": {"color": self.r#type}, "string.special": {"color": self.red},
            "type": {"color": self.r#type}, "variable": {"color": self.variable.as_ref().unwrap_or(&self.text)},
            "variable.special": {"color": self.red}
        });
        let config = json!({
            "name": self.name, "mode": mode, "colors": colors,
            "highlight": {
                "editor.background": self.base, "editor.foreground": self.text,
                "editor.active_line.background": self.line.as_ref().unwrap_or(&self.overlay),
                "editor.line_number": gutter, "editor.active_line_number": self.active_gutter.as_ref().unwrap_or(&self.text),
                "editor.invisible": self.border, "error": self.red, "warning": self.yellow,
                "info": self.blue, "hint": self.purple, "syntax": syntax
            }
        });
        Rc::new(serde_json::from_value(config).expect("invalid bundled theme"))
    }
}

pub(super) struct Variant {
    pub label: String,
    pub config: Rc<ThemeConfig>,
}

pub(super) struct Family {
    pub dark: Vec<Variant>,
    pub light: Vec<Variant>,
}

impl Family {
    pub fn variants(&self, mode: ThemeMode) -> &[Variant] {
        if mode.is_dark() {
            &self.dark
        } else {
            &self.light
        }
    }
}

#[derive(Deserialize)]
struct Source {
    variant: Option<String>,
    #[serde(default)]
    variants: Vec<serde_json::Map<String, serde_json::Value>>,
    #[serde(flatten)]
    colors: serde_json::Map<String, serde_json::Value>,
}

impl Source {
    fn build(self, mode: ThemeMode) -> Vec<Variant> {
        // Each alternate overrides only the colors it changes from this mode's default.
        let build = |label, colors| {
            let palette: Palette = serde_json::from_value(serde_json::Value::Object(colors))
                .expect("invalid bundled palette");
            Variant {
                label,
                config: palette.config(mode),
            }
        };
        let mut variants = vec![build(self.variant.unwrap_or_default(), self.colors.clone())];
        for mut changes in self.variants {
            let label = changes
                .remove("variant")
                .and_then(|v| v.as_str().map(str::to_owned))
                .expect("missing variant label");
            let mut colors = self.colors.clone();
            colors.extend(changes);
            variants.push(build(label, colors));
        }
        variants
    }
}

pub(super) fn bundled(key: &str) -> Rc<Family> {
    // GPUI owns Rc configs on its UI thread. Cache them for repeated preview draws.
    thread_local! {
        static FAMILIES: BTreeMap<String, Rc<Family>> = {
            let source: BTreeMap<String, BTreeMap<String, Source>> =
                serde_json::from_str(include_str!("../../assets/palettes.json")).expect("invalid theme palettes");
            source.into_iter().map(|(key, mut modes)| (key, Rc::new(Family {
                dark: modes.remove("dark").map(|p| p.build(ThemeMode::Dark)).unwrap_or_default(),
                light: modes.remove("light").map(|p| p.build(ThemeMode::Light)).unwrap_or_default(),
            }))).collect()
        };
    }
    FAMILIES.with(|families| families[key].clone())
}

#[test]
fn bundled_themes_color_markdown_content() {
    for theme in super::ColorTheme::ALL {
        if theme == super::ColorTheme::DEFAULT {
            continue;
        }
        let family = bundled(theme.key());
        for variant in family.dark.iter().chain(&family.light) {
            let style = variant.config.highlight.as_ref().unwrap();
            for role in [
                "title",
                "emphasis",
                "emphasis.strong",
                "link_text",
                "link_uri",
                "text.code.span",
                "text.literal",
            ] {
                let color = style.syntax.style(role).and_then(|s| s.color).unwrap();
                assert_ne!(
                    Some(color),
                    style.editor_foreground,
                    "{} {role}",
                    variant.config.name
                );
            }
        }
    }
}

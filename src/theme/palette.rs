//! Pyde's GPUI mappings for the adapted palettes in assets/palettes.json.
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
}

impl Palette {
    fn config(&self, mode: ThemeMode) -> Rc<ThemeConfig> {
        let gutter = self.gutter.as_ref().unwrap_or(&self.muted);
        let mut colors = json!({
            "background": self.base, "foreground": self.text, "border": self.border,
            "caret": self.caret.as_ref().unwrap_or(&self.text), "selection.background": self.selection,
            "accent.background": self.border, "accent.foreground": self.text,
            "primary.background": self.accent, "primary.foreground": self.base,
            "primary.hover.background": self.function,
            "secondary.background": self.overlay, "secondary.foreground": self.text,
            "secondary.hover.background": self.border, "secondary.active.background": self.selection,
            "muted.background": self.surface, "muted.foreground": self.muted,
            "popover.background": self.surface, "popover.foreground": self.text,
            "input.border": self.border, "ring": self.accent, "drag.border": self.blue
        });
        let controls = json!({
            "list.background": self.surface, "list.hover.background": self.overlay,
            "list.active.background": self.border,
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
            "comment": {"color": self.muted, "font_style": "italic"},
            "comment.doc": {"color": self.muted}, "constant": {"color": self.number},
            "constructor": {"color": self.r#type}, "embedded": {"color": self.text},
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

#[derive(Clone)]
pub(super) struct Family {
    pub dark: Option<Rc<ThemeConfig>>,
    pub light: Option<Rc<ThemeConfig>>,
}

pub(super) fn bundled(key: &str) -> Family {
    // GPUI owns Rc configs on its UI thread. Cache them for repeated preview draws.
    thread_local! {
        static FAMILIES: BTreeMap<String, Family> = {
            let source: BTreeMap<String, BTreeMap<String, Palette>> =
                serde_json::from_str(include_str!("../../assets/palettes.json")).expect("invalid theme palettes");
            source.into_iter().map(|(key, modes)| (key, Family {
                dark: modes.get("dark").map(|p| p.config(ThemeMode::Dark)),
                light: modes.get("light").map(|p| p.config(ThemeMode::Light)),
            })).collect()
        };
    }
    FAMILIES.with(|families| families[key].clone())
}

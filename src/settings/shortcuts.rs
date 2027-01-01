//! Capture GPUI's registered bindings once, retaining action payloads and contexts.
use super::{Settings, window::SettingsView};
use crate::workspace::typography;
use gpui::{
    App, Context, InteractiveElement, IntoElement, KeyBinding, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, StyledExt};
use std::{collections::BTreeMap, path::Path};

type Overrides = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    General,
    Editing,
    PinnedTabs,
    Search,
    Code,
    Movement,
    Selection,
    Deletion,
    Notebook,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::PinnedTabs => "Pinned Tabs",
            Self::Editing => "Editing",
            Self::Search => "Search and Replace",
            Self::Code => "Code Assistance",
            Self::Movement => "Cursor Movement",
            Self::Selection => "Selection",
            Self::Deletion => "Deletion",
            Self::Notebook => "Notebook",
        }
    }
}

struct Shortcut {
    original: KeyBinding,
    id: String,
    label: String,
    context: String,
    default: String,
}

impl Shortcut {
    fn new(original: KeyBinding, cx: &App) -> Self {
        let name = original.action().name();
        let context = original
            .predicate()
            .map(|p| p.to_string())
            .unwrap_or_default();
        let default = original
            .keystrokes()
            .iter()
            .map(|k| k.unparse(cx.platform_info().os))
            .collect::<Vec<_>>()
            .join(" ");
        let id = format!("{name}:{context}:{default}");
        let mut label = String::new();
        for ch in name.rsplit("::").next().unwrap().chars() {
            if ch.is_uppercase() && !label.is_empty() {
                label.push(' ');
            }
            label.push(ch);
        }
        if name == "input::Enter" {
            label = if default == "shift-enter" {
                "Line Break"
            } else {
                "New Line"
            }
            .into();
        } else if name == "input::Escape" {
            label = "Cancel".into();
        } else if name == "pyde::FuzzyFind" {
            label = "Search Files".into();
        } else if name == "pyde::SwitchPinnedTab" {
            label = format!(
                "Switch to Pinned Tab {}",
                default.rsplit('-').next().unwrap()
            );
        }
        Self {
            original,
            id,
            label,
            context,
            default,
        }
    }

    fn keys<'a>(&'a self, overrides: &'a Overrides) -> &'a str {
        overrides.get(&self.id).unwrap_or(&self.default)
    }

    // Prefer the platform shortcut, then dedicated keys over control aliases.
    fn preference(&self, cx: &App) -> u8 {
        let modifiers = self.original.keystrokes()[0].modifiers();
        if modifiers.secondary(cx) {
            0
        } else if modifiers.control || modifiers.platform {
            2
        } else {
            1
        }
    }

    fn binding(&self, overrides: &Overrides, cx: &App) -> KeyBinding {
        let original = &self.original;
        let Some(keys) = overrides.get(&self.id) else {
            return original.clone();
        };
        KeyBinding::load(
            keys,
            original.action().boxed_clone(),
            original.predicate(),
            false,
            original.action_input(),
            cx,
        )
        .ok()
        .filter(|binding| !binding.keystrokes().is_empty())
        .unwrap_or_else(|| original.clone())
    }

    fn group(&self) -> Option<Group> {
        let action = self.original.action().name();
        if self.context.starts_with("Notebook") && action.starts_with("pyde::") {
            return Some(Group::Notebook);
        }
        if action == "ui::Confirm" && self.context == "PopupMenu" {
            return Some(Group::General);
        }
        if self.context != "Input"
            && !action.starts_with("pyde::")
            && action != "menu::ShowContextMenu"
        {
            return None;
        }
        Some(match action {
            "input::Enter" if !matches!(self.default.as_str(), "enter" | "shift-enter") => {
                return None;
            }
            "pyde::OpenSettings"
            | "pyde::ToggleTransparency"
            | "pyde::OpenFiles"
            | "pyde::FuzzyFind"
            | "pyde::Grep"
            | "pyde::ActionPalette"
            | "pyde::OpenFolder"
            | "pyde::NewTab"
            | "pyde::CloseTab"
            | "pyde::CloseProject"
            | "pyde::CloseSettings"
            | "pyde::Save"
            | "input::Escape"
            | "menu::ShowContextMenu" => Group::General,
            "pyde::SwitchPinnedTab" => Group::PinnedTabs,
            "pyde::GrepSubmit"
            | "pyde::GrepBack"
            | "pyde::NextMatch"
            | "pyde::PreviousMatch"
            | "input::Search"
            | "input::Replace" => Group::Search,
            "input::ShowCompletions" | "input::GoToDefinition" | "input::ToggleCodeActions" => {
                Group::Code
            }
            name if name.starts_with("input::Select")
                || name.starts_with("ui::Select")
                || name.starts_with("input::AddCursor") =>
            {
                Group::Selection
            }
            name if name.starts_with("input::Move") => Group::Movement,
            name if name.starts_with("input::Delete") || name == "input::Backspace" => {
                Group::Deletion
            }
            _ => Group::Editing,
        })
    }
}

struct Shortcuts {
    bindings: Vec<Shortcut>,
    overrides: Overrides,
}

impl gpui::Global for Shortcuts {}

pub(crate) fn palette_bindings(
    window: &Window,
    cx: &App,
) -> Vec<(String, String, Box<dyn gpui::Action>)> {
    let Some(map) = cx.try_global::<Shortcuts>() else {
        return Vec::new();
    };
    map.bindings
        .iter()
        .filter_map(|row| {
            row.group()?;
            let action = row.original.action();
            if matches!(
                action.name(),
                "pyde::ActionPalette"
                    | "input::Escape"
                    | "ui::Confirm"
                    | "input::Enter"
                    | "menu::ShowContextMenu"
            ) || !window.is_action_available(action, cx)
                || window
                    .focused(cx)
                    .is_none_or(|focus| window.bindings_for_action_in(action, &focus).is_empty())
            {
                return None;
            }
            let keys = row.keys(&map.overrides);
            let display = Keystroke::parse_with_os(keys, cx.platform_info().os)
                .map(|key| key.display(cx.platform_info().os).to_string())
                .unwrap_or_else(|_| keys.to_owned());
            Some((row.label.clone(), display, action.boxed_clone()))
        })
        .collect()
}

fn overrides(values: &toml::Table) -> Overrides {
    values
        .get("shortcuts")
        .cloned()
        .and_then(|v| v.try_into().ok())
        .unwrap_or_default()
}

pub(super) fn reload(values: &toml::Table, cx: &mut App) {
    let next = overrides(values);
    if cx
        .try_global::<Shortcuts>()
        .is_some_and(|s| s.overrides != next)
    {
        cx.global_mut::<Shortcuts>().overrides = next;
        apply(cx);
    }
}

pub(super) fn init(cx: &mut App, path: Option<&Path>) {
    let mut overrides = overrides(&super::load(path));
    let mut bindings: Vec<Shortcut> = Vec::new();
    for binding in cx.key_bindings().borrow().bindings() {
        let candidate = Shortcut::new(binding.clone(), cx);
        // Compare action payloads too: Enter and Shift+Enter are distinct.
        // NoAction entries suppress individual keys.
        if !binding.action().name().ends_with("::NoAction")
            && let Some(existing) = bindings.iter_mut().find(|b| {
                b.context == candidate.context && b.original.action().partial_eq(binding.action())
            })
        {
            let old_id = if candidate.preference(cx) < existing.preference(cx) {
                std::mem::replace(existing, candidate).id
            } else {
                candidate.id
            };
            if let Some(keys) = overrides.remove(&old_id) {
                overrides.entry(existing.id.clone()).or_insert(keys);
            }
        } else {
            bindings.push(candidate);
        }
    }
    // Share the preference, but retain each control's own action and predicate.
    // Match by action as well as default key: e.g. Up in a number input is
    // Increment, whereas Up in a menu is navigation.
    let primary: BTreeMap<_, _> = bindings
        .iter()
        .filter(|b| b.context == "Input" || b.group().is_some())
        .map(|b| {
            (
                (b.original.action().name().to_owned(), b.default.clone()),
                b.id.clone(),
            )
        })
        .collect();
    for binding in bindings
        .iter_mut()
        .filter(|b| b.context != "Input" && b.group().is_none())
    {
        let action = match binding.original.action().name() {
            "ui::Cancel" => "input::Escape",
            "root::Tab" => "input::IndentInline",
            "root::TabPrev" => "input::OutdentInline",
            "ui::SelectUp" => "input::MoveUp",
            "ui::SelectDown" => "input::MoveDown",
            "ui::SelectLeft" => "input::MoveLeft",
            "ui::SelectRight" => "input::MoveRight",
            "ui::ExtendSelectionUp" => "ui::SelectUp",
            "ui::ExtendSelectionDown" => "ui::SelectDown",
            "zed::NoAction" if binding.default == "enter" => "ui::Confirm",
            other => other,
        };
        if let Some(id) = primary.get(&(action.to_owned(), binding.default.clone())) {
            if let Some(keys) = overrides.remove(&binding.id) {
                overrides.entry(id.clone()).or_insert(keys);
            }
            binding.id.clone_from(id);
        }
    }
    cx.set_global(Shortcuts {
        bindings,
        overrides,
    });
    apply(cx);
}

#[gpui::test]
fn search_navigation_can_be_remapped_independently(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "[shortcuts]\n'pyde::NextMatch:SearchPanel > Input:enter'='f3'\n'ui::Confirm:PopupMenu:enter'='f4'").unwrap();
    cx.update(|cx| {
        crate::workspace::bind_keys(cx);
        init(cx, Some(&path));
        let action = |key, contexts: &[&str]| {
            let stack = contexts
                .iter()
                .map(|s| gpui::KeyContext::parse(s).unwrap())
                .collect::<Vec<_>>();
            let (bindings, _) = cx
                .key_bindings()
                .borrow()
                .bindings_for_input(&[Keystroke::parse(key).unwrap()], &stack);
            bindings.first().map(|b| b.action().name().to_owned())
        };
        assert_eq!(
            action("f3", &["SearchPanel", "Input"]).as_deref(),
            Some("pyde::NextMatch")
        );
        assert_eq!(action("enter", &["Input"]).as_deref(), Some("input::Enter"));
        assert_eq!(action("f4", &["Dialog"]).as_deref(), Some("ui::Confirm"));
    });
}

fn apply(cx: &mut App) {
    let map = cx.global::<Shortcuts>();
    let bindings: Vec<_> = map
        .bindings
        .iter()
        .map(|b| b.binding(&map.overrides, cx))
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

#[gpui::test]
fn remapping_cancel_updates_editor_and_menu_bindings(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "[shortcuts]\n'input::Escape:Input:escape'='ctrl-g'").unwrap();
    cx.update(|cx| {
        init(cx, Some(&path));
        for (context, action) in [
            ("Input", "input::Escape"),
            ("PopupMenu", "ui::Cancel"),
            ("Dialog", "ui::Cancel"),
        ] {
            let context = gpui::KeyContext::parse(context).unwrap();
            let matches = |key| {
                cx.key_bindings()
                    .borrow()
                    .bindings_for_input(
                        &[Keystroke::parse(key).unwrap()],
                        std::slice::from_ref(&context),
                    )
                    .0
                    .iter()
                    .any(|b| b.action().name() == action)
            };
            assert!(matches("ctrl-g"));
            assert!(!matches("escape"));
        }
    });
}

impl SettingsView {
    pub(super) fn listen_for_shortcut(window: &Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let id = window.window_handle().window_id();
        let listener = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != id {
                return;
            }
            let _ = view.update(cx, |this, cx| {
                let Some(index) = this.recording else { return };
                window.prevent_default();
                cx.stop_propagation();
                let key = &event.keystroke;
                if key.is_modifier_key() {
                    return;
                }
                this.recording = None;
                this.error = None;
                if key.key != "escape" || key.modifiers != Default::default() {
                    this.set_shortcut(index, Some(key.unparse(cx.platform_info().os)), cx);
                }
                cx.notify();
            });
        });
        cx.on_release(move |_, _| drop(listener)).detach();
    }

    fn set_shortcut(&mut self, index: usize, keys: Option<String>, cx: &mut Context<Self>) {
        self.recording = None;
        self.error = None;
        cx.notify();
        let map = cx.global::<Shortcuts>();
        let row = &map.bindings[index];
        let reset = keys.is_none();
        let global = cx
            .try_global::<super::Layers>()
            .map(|l| overrides(&l.global));
        let current = if self.local {
            &map.overrides
        } else {
            global.as_ref().unwrap_or(&map.overrides)
        };
        let keys = keys.as_deref().unwrap_or_else(|| {
            if self.local {
                row.keys(global.as_ref().unwrap())
            } else {
                &row.default
            }
        });
        if !reset && keys == row.keys(current) {
            return;
        }
        if Keystroke::parse_with_os(keys, cx.platform_info().os).is_err() {
            self.error = Some("Unsupported shortcut".into());
            return;
        }
        if let Some(other) = map.bindings.iter().find(|b| {
            b.id != row.id
                && b.keys(current) == keys
                && map.bindings.iter().any(|target| {
                    target.id == row.id
                        && (b.context == target.context
                            || b.context.is_empty()
                            || target.context.is_empty())
                })
        }) {
            self.error = Some(format!("Already assigned to {}.", other.label));
            return;
        }
        let value = (!reset && (self.local || keys != row.default))
            .then(|| toml::Value::String(keys.into()));
        let result = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("No configuration directory"))
            .and_then(|path| {
                super::patch(
                    path,
                    vec![(vec!["shortcuts".into(), row.id.clone()], value)],
                )
            });
        if let Err(err) = result {
            self.error = Some(format!("Could not save shortcut: {err}"));
            return;
        }
        if cx.has_global::<super::Layers>() {
            Settings::refresh(cx.global::<Settings>().clone(), cx);
        } else {
            reload(&super::load(self.path.as_deref()), cx);
        }
    }

    pub(super) fn shortcuts(&self, cx: &Context<Self>) -> impl IntoElement {
        let map = cx.global::<Shortcuts>();
        let theme = cx.theme();
        let hover = theme.accent;
        let layers = cx.try_global::<super::Layers>();
        let stored = layers.map(|l| overrides(l.layer(self.local)));
        let current = if self.local {
            &map.overrides
        } else {
            stored.as_ref().unwrap_or(&map.overrides)
        };
        let mut rows: Vec<_> = map
            .bindings
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((b.group()?, i, b)))
            .collect();
        rows.sort_by_key(|(group, _, b)| (*group, &b.label));
        let mut list = div()
            .id("shortcuts-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut group = None;
        for (section, i, row) in rows {
            let first_in_section = group != Some(section);
            if first_in_section {
                list = list.child(
                    div()
                        .when(group.is_some(), |heading| heading.pt_4())
                        .pb_0p5()
                        .text_size(typography::secondary(cx))
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(section.title()),
                );
                group = Some(section);
            }
            let recording = self.recording == Some(i);
            let key = row.keys(current);
            let display = if recording {
                "Press keys…".to_string()
            } else {
                Keystroke::parse_with_os(key, cx.platform_info().os)
                    .map(|k| k.display(cx.platform_info().os).to_string())
                    .unwrap_or_else(|_| key.to_string())
            };
            let label = row.label.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .when(!first_in_section, |line| {
                        line.border_t_1().border_color(theme.border)
                    })
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(
                        stored
                            .as_ref()
                            .map_or(key != row.default, |m| m.contains_key(&row.id)),
                        |line| {
                            line.child(
                                div()
                                    .id(("reset", i))
                                    .debug_selector(|| format!("reset-{}", row.id))
                                    .text_size(typography::secondary(cx))
                                    .text_color(theme.blue)
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_shortcut(i, None, cx)
                                    }))
                                    .child("Reset"),
                            )
                        },
                    )
                    .child(
                        div()
                            .id(("shortcut", i))
                            .debug_selector(|| format!("shortcut-{}", row.id))
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .min_w(px(102.))
                            .text_center()
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(if recording {
                                theme.primary
                            } else {
                                theme.border
                            })
                            .hover(move |b| b.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.recording = (!recording).then_some(i);
                                this.error = None;
                                cx.notify();
                            }))
                            .child(display),
                    ),
            );
        }
        list
    }
}

use super::{Settings, number_box::NumberBox, window::SettingsView};
use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, SharedString, Styled, Window,
    div, px,
};
use gpui_component::{
    ActiveTheme, IndexPath, Sizable,
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectEvent, SelectState},
};

#[derive(Clone, Copy)]
pub(super) struct Sizes(u8, u8);
pub(super) const EDITOR_SIZES: Sizes = Sizes(8, 36);
pub(super) const INTERFACE_SIZES: Sizes = Sizes(11, 18);

impl Sizes {
    pub(super) fn clamp_size(self, size: u8) -> u8 {
        size.clamp(self.0, self.1)
    }
}

struct FontCatalog {
    editor: SharedString,
    interface: SharedString,
    families: Vec<String>,
}
impl gpui::Global for FontCatalog {}

impl FontCatalog {
    fn get(cx: &mut App) -> &Self {
        if !cx.has_global::<Self>() {
            let mut families = cx.text_system().all_font_names();
            families.retain(|name| !name.starts_with('.') && name != crate::icons::FAMILY);
            families.sort_by_cached_key(|s| s.to_lowercase());
            cx.set_global(Self {
                editor: cx.theme().mono_font_family.clone(),
                interface: cx.theme().font_family.clone(),
                families,
            });
        }
        cx.global::<Self>()
    }
}

impl Settings {
    pub(crate) fn resolved_fonts(&self, cx: &mut App) -> (SharedString, SharedString) {
        let catalog = FontCatalog::get(cx);
        let resolve = |name: &Option<String>, fallback: &SharedString| {
            name.as_ref()
                .filter(|n| catalog.families.contains(n))
                .map_or_else(|| fallback.clone(), |n| n.clone().into())
        };
        (
            resolve(&self.editor_font, &catalog.editor),
            resolve(&self.interface_font, &catalog.interface),
        )
    }
}

#[derive(Clone)]
struct FontOption {
    label: String,
    family: Option<SharedString>,
}

impl SearchableListItem for FontOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone().into()
    }

    fn value(&self) -> &String {
        &self.label
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match &self.family {
            Some(family) => div()
                .font_family(family.clone())
                .truncate()
                .child(self.title())
                .into_any_element(),
            None => self.title().into_any_element(),
        }
    }
}

type Picker = Entity<SelectState<SearchableVec<FontOption>>>;
pub(super) struct FontControls {
    editor: Picker,
    interface: Picker,
}

const DEFAULT: &str = "Default";

impl FontControls {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<SettingsView>,
        settings: &Settings,
    ) -> Self {
        let catalog = FontCatalog::get(cx);
        let editor_default = catalog.editor.clone();
        let interface_default = catalog.interface.clone();
        let mut families = catalog.families.clone();
        families.insert(0, DEFAULT.into());
        let mut picker = |items: Vec<String>,
                          selected: &str,
                          default_family: Option<SharedString>,
                          edit: fn(&mut Settings, &str)| {
            let index = items.iter().position(|s| s == selected).unwrap_or(0);
            let searchable = default_family.is_some();
            let items: Vec<_> = items
                .into_iter()
                .map(|label| {
                    let family = default_family.as_ref().map(|default| {
                        if label == DEFAULT {
                            default.clone()
                        } else {
                            label.clone().into()
                        }
                    });
                    FontOption { label, family }
                })
                .collect();
            let state = cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(items),
                    Some(IndexPath::new(index)),
                    window,
                    cx,
                )
                .searchable(searchable)
            });
            let mut saved = state
                .read(cx)
                .selected_value()
                .cloned()
                .expect("font picker has a default");
            cx.subscribe_in(
                &state,
                window,
                move |view, state, event: &SelectEvent<SearchableVec<FontOption>>, window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        view.change(cx, |s| edit(s, value));
                        if view.error.is_some() {
                            state.update(cx, |state, cx| {
                                state.set_selected_value(&saved, window, cx)
                            });
                        } else {
                            saved.clone_from(value);
                        }
                    }
                },
            )
            .detach();
            state
        };
        Self {
            editor: picker(
                families.clone(),
                settings.editor_font.as_deref().unwrap_or(DEFAULT),
                Some(editor_default),
                |s, v| s.editor_font = (v != DEFAULT).then(|| v.to_owned()),
            ),
            interface: picker(
                families,
                settings.interface_font.as_deref().unwrap_or(DEFAULT),
                Some(interface_default),
                |s, v| s.interface_font = (v != DEFAULT).then(|| v.to_owned()),
            ),
        }
    }
}

impl SettingsView {
    pub(super) fn font_controls(
        &self,
        settings: &Settings,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let row = |label: &'static str, family: &Picker, size: NumberBox| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .child(div().w(px(124.)).flex_shrink_0().child(label))
                .child(
                    div().flex_1().min_w_0().child(
                        Select::new(family)
                            .small()
                            .w_full()
                            .menu_max_h(px(156.))
                            .accessibility_label(label),
                    ),
                )
                .child(self.number_box(size, cx))
                .child("px")
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .mt_3()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(row(
                "Editor font",
                &self.fonts.editor,
                NumberBox {
                    label: "Editor font size",
                    min: EDITOR_SIZES.0,
                    max: EDITOR_SIZES.1,
                    value: settings.editor_font_size,
                    set: |s, n| s.editor_font_size = n,
                },
            ))
            .child(row(
                "Interface font",
                &self.fonts.interface,
                NumberBox {
                    label: "Interface font size",
                    min: INTERFACE_SIZES.0,
                    max: INTERFACE_SIZES.1,
                    value: settings.interface_font_size,
                    set: |s, n| s.interface_font_size = n,
                },
            ))
    }
}

#[gpui::test]
fn font_changes_survive_palette_changes_and_reload(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let file = path.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_global(Settings::default());
        cx.set_global(FontCatalog {
            editor: cx.theme().mono_font_family.clone(),
            interface: cx.theme().font_family.clone(),
            families: vec!["Test Mono".into(), "Test Sans".into()],
        });
    });
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(file);
        view
    });
    let (editor, interface) = view.read_with(cx, |v, _| {
        (v.fonts.editor.clone(), v.fonts.interface.clone())
    });
    let mut choose = |picker: &Picker, value: &str| {
        cx.update(|_, cx| {
            picker.update(cx, |_, cx| {
                cx.emit(SelectEvent::<SearchableVec<FontOption>>::Confirm(Some(
                    value.into(),
                )))
            })
        });
    };
    choose(&editor, "Test Mono");
    choose(&interface, "Test Sans");
    cx.run_until_parked();
    for (label, value) in [("Editor font size", "19"), ("Interface font size", "16")] {
        let viewport = cx.debug_bounds("appearance-scroll").unwrap();
        let center = cx.debug_bounds(label).unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position: viewport.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), viewport.center().y - center.y)),
            ..Default::default()
        });
        cx.run_until_parked();
        let position = cx.debug_bounds(label).unwrap().center();
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.run_until_parked();
        assert!(
            view.read_with(cx, |v, _| v.editing_number.is_some()),
            "{label} {position:?} {viewport:?}"
        );
        cx.simulate_input(value);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.change(cx, |s| {
                s.theme = crate::theme::ColorTheme::parse("nord").unwrap()
            })
        });
        let loaded = Settings::from_preferences(super::load(Some(&path)));
        assert!(loaded == *cx.global::<Settings>());
        assert_eq!(cx.theme().mono_font_family.as_ref(), "Test Mono");
        assert_eq!(cx.theme().font_family.as_ref(), "Test Sans");
        assert_eq!(cx.theme().mono_font_size, px(19.));
        assert_eq!(crate::workspace::typography::interface(cx), px(16.));
    });
}

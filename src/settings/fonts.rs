use super::{Settings, window::SettingsView};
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
    editor_size: Picker,
    interface: Picker,
    interface_size: Picker,
}

const DEFAULT: &str = "Default";

impl FontControls {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let catalog = FontCatalog::get(cx);
        let editor_default = catalog.editor.clone();
        let interface_default = catalog.interface.clone();
        let mut families = catalog.families.clone();
        families.insert(0, DEFAULT.into());
        let settings = cx.global::<Settings>().clone();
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
        let sizes = |range: Sizes| (range.0..=range.1).map(|n| n.to_string()).collect();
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
            editor_size: picker(
                sizes(EDITOR_SIZES),
                &settings.editor_font_size.to_string(),
                None,
                |s, v| s.editor_font_size = v.parse().unwrap(),
            ),
            interface_size: picker(
                sizes(INTERFACE_SIZES),
                &settings.interface_font_size.to_string(),
                None,
                |s, v| s.interface_font_size = v.parse().unwrap(),
            ),
        }
    }

    pub(super) fn render(&self, cx: &App) -> impl IntoElement {
        let row = |label: &'static str, family: &Picker, size: &Picker| {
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
                .child(
                    div().w(cx.theme().font_size * 4.).flex_shrink_0().child(
                        Select::new(size)
                            .small()
                            .w_full()
                            .menu_max_h(px(156.))
                            .accessibility_label(format!("{label} size")),
                    ),
                )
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
            .child(row("Editor font", &self.editor, &self.editor_size))
            .child(row("Interface font", &self.interface, &self.interface_size))
    }
}

#[gpui::test]
fn font_changes_survive_palette_changes_and_reload(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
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
    let (editor, interface, size, ui_size) = view.read_with(cx, |v, _| {
        (
            v.fonts.editor.clone(),
            v.fonts.interface.clone(),
            v.fonts.editor_size.clone(),
            v.fonts.interface_size.clone(),
        )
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
    choose(&size, "19");
    choose(&ui_size, "16");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.change(cx, |s| {
                s.theme = crate::theme::ColorTheme::parse("nord").unwrap()
            })
        });
        let loaded = Settings::from_preferences(
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap(),
        );
        assert!(loaded == *cx.global::<Settings>());
        assert_eq!(cx.theme().mono_font_family.as_ref(), "Test Mono");
        assert_eq!(cx.theme().font_family.as_ref(), "Test Sans");
        assert_eq!(cx.theme().mono_font_size, px(19.));
        assert_eq!(crate::workspace::typography::interface(cx), px(16.));
    });
}

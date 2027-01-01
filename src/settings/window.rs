use super::Settings;
use super::number_box::NumberInput;
use crate::workspace::typography;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, StatefulInteractiveElement, Styled, Window,
    WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use gpui_component::{ActiveTheme, Root, StyledExt};

gpui::actions!(pyde, [OpenSettings, CloseSettings, ToggleTransparency]);

#[derive(Default)]
struct SettingsWindow {
    handle: Option<AnyWindowHandle>,
    opening: bool,
}

impl gpui::Global for SettingsWindow {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(SettingsWindow::default());
    cx.bind_keys([
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-u", ToggleTransparency, None),
        KeyBinding::new("cmd-w", CloseSettings, Some("PydeSettings")),
    ]);
    cx.on_action(|_: &OpenSettings, cx| cx.defer(open));
    cx.on_action(|_: &ToggleTransparency, cx| {
        let result = Settings::quick_change(
            &["appearance", "transparency"],
            |s| s.transparency = !s.transparency,
            cx,
        );
        if let Err(err) = result {
            eprintln!("Could not save transparency setting: {err}");
            return;
        }
    });
    super::shortcuts::init(cx, Settings::path().as_deref());
}

fn open(cx: &mut App) {
    let state = cx.global::<SettingsWindow>();
    if state.opening {
        return;
    }
    if let Some(handle) = state.handle
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    cx.global_mut::<SettingsWindow>().opening = true;
    let bounds = Bounds::centered(None, size(px(620.), px(400.)), cx);
    #[cfg(target_os = "macos")]
    let options = gpui_component::TitleBar::window_options();
    #[cfg(not(target_os = "macos"))]
    let options = WindowOptions::default();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: crate::theme::backdrop(cx.global::<Settings>()),
            is_resizable: false,
            ..options
        },
        |window, cx| {
            crate::theme::follow_system(window, cx);
            window.set_window_title("Settings");
            let view = cx.new(|cx| SettingsView::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let state = cx.global_mut::<SettingsWindow>();
            state.opening = false;
            match result {
                Ok(handle) => state.handle = Some(handle.into()),
                Err(err) => eprintln!("Could not open Settings: {err}"),
            }
        });
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Appearance,
    Editor,
    Terminal,
    Shortcuts,
}

pub(super) struct SettingsView {
    pub(super) collapsed_new_tab_groups: std::collections::BTreeSet<&'static str>,
    pub(super) new_tab_drag: Option<gpui::WeakEntity<super::new_tab::RowDrag>>,
    pub(super) local: bool,
    scope_motion: Option<(std::time::Instant, f32)>,
    page: Page,
    pub(super) focus: FocusHandle,
    pub(super) recording: Option<usize>,
    pub(super) width: NumberInput,
    pub(super) fonts: super::fonts::FontControls,
    pub(super) transparency: Entity<gpui_component::slider::SliderState>,
    pub(super) radius: Entity<gpui_component::slider::SliderState>,
    pub(super) opacity_input: NumberInput,
    pub(super) radius_input: NumberInput,
    pub(super) editor_size: super::number_box::NumberInput,
    pub(super) interface_size: super::number_box::NumberInput,
    pub(super) recent_limit: super::number_box::NumberInput,
    pub(super) path: Option<std::path::PathBuf>,
    pub(super) error: Option<String>,
}

impl SettingsView {
    pub(super) fn values(local: bool, cx: &App) -> Settings {
        if !local && let Some(layers) = cx.try_global::<super::Layers>() {
            return Settings::from_preferences(layers.global.clone());
        }
        cx.global::<Settings>().clone()
    }

    fn scope(&mut self, local: bool, window: &mut Window, cx: &mut Context<Self>) {
        if local && self.page == Page::Terminal {
            self.page = Page::Editor;
        }
        let path = cx
            .try_global::<super::Layers>()
            .and_then(|l| l.path.clone());
        let local = local && path.is_some();
        if self.local != local {
            self.scope_motion = Some((std::time::Instant::now(), self.scope_position()));
            self.local = local;
        }
        self.path = if self.local { path } else { Settings::path() };
        self.recording = None;
        let settings = Self::values(self.local, cx);
        for field in [
            &self.editor_size,
            &self.interface_size,
            &self.recent_limit,
            &self.width,
            &self.opacity_input,
            &self.radius_input,
        ] {
            field.sync(&settings, window, cx);
        }
        self.sync_sliders(&settings, window, cx);
        self.fonts = super::fonts::FontControls::new(window, cx, &settings);
        cx.notify();
    }

    pub(super) fn reset(&self, key: &'static str, cx: &Context<Self>) -> Option<impl IntoElement> {
        let keys: Vec<_> = key.split('.').collect();
        if !self.local || super::get(&cx.global::<super::Layers>().local, &keys).is_none() {
            return None;
        }
        Some(
            div()
                .id(key)
                .text_size(typography::secondary(cx))
                .text_color(cx.theme().blue)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child("Reset")
                .on_click(cx.listener(move |this, _, _, cx| this.reset_key(key, cx))),
        )
    }

    pub(super) fn reset_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(path) = &self.path {
            match super::patch(
                path,
                vec![(key.split('.').map(str::to_owned).collect(), None)],
            ) {
                Ok(()) => {
                    self.error = None;
                    Settings::refresh(cx.global::<Settings>().clone(), cx);
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        }
        cx.notify();
    }
    fn sync_sliders(&self, settings: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        self.transparency.update(cx, |s, cx| {
            s.set_value(
                ((1. - settings.background_opacity) * 100.).round(),
                window,
                cx,
            )
        });
        self.radius.update(cx, |s, cx| {
            s.set_value(settings.blur_radius as f32, window, cx)
        });
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self::listen_for_shortcut(window, cx);
        cx.observe_global_in::<Settings>(window, |this, window, cx| {
            if cx.try_global::<super::Layers>().is_none() {
                this.sync_sliders(&Self::values(this.local, cx), window, cx);
            }
        })
        .detach();
        cx.observe_global_in::<super::Layers>(window, |this, window, cx| {
            this.scope(this.local, window, cx);
        })
        .detach();
        let initial = Self::values(false, cx);
        Self {
            collapsed_new_tab_groups: Default::default(),
            new_tab_drag: Default::default(),
            local: false,
            scope_motion: None,
            recording: None,
            page: Page::Appearance,
            focus,
            width: NumberInput::new(&initial, |s| s.tab_size() as u8, window, cx),
            fonts: super::fonts::FontControls::new(window, cx, &initial),
            opacity_input: NumberInput::new(
                &initial,
                |s| ((1. - s.background_opacity) * 100.).round() as u8,
                window,
                cx,
            ),
            radius_input: NumberInput::new(&initial, |s| s.blur_radius, window, cx),
            editor_size: super::number_box::NumberInput::new(
                &initial,
                |s| s.editor_font_size,
                window,
                cx,
            ),
            interface_size: super::number_box::NumberInput::new(
                &initial,
                |s| s.interface_font_size,
                window,
                cx,
            ),
            recent_limit: super::number_box::NumberInput::new(
                &initial,
                |s| s.new_tab.recent_limit as u8,
                window,
                cx,
            ),
            transparency: Self::background_slider(
                window,
                cx,
                &initial,
                |s| (1. - s.background_opacity) * 100.,
                |s, value| s.background_opacity = (100. - value) / 100.,
                |v| &v.opacity_input,
            ),
            radius: Self::background_slider(
                window,
                cx,
                &initial,
                |s| s.blur_radius as f32,
                |s, value| s.blur_radius = value as u8,
                |v| &v.radius_input,
            ),
            path: Settings::path(),
            error: None,
        }
    }

    pub(super) fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Settings)) {
        let previous = Self::values(self.local, cx);
        let mut next = previous.clone();
        edit(&mut next);
        if next == previous {
            return;
        }
        let result = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("No configuration directory"))
            .and_then(|path| next.persist(&previous, path));
        match result {
            Ok(()) => {
                self.error = None;
                Settings::refresh(next, cx);
            }
            Err(error) => self.error = Some(format!("Could not save settings: {error}")),
        }
        cx.notify();
    }
}

#[gpui::test]
fn inline_slider_commit_and_cancel(cx: &mut gpui::TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent, point};
    cx.update(gpui_component::init);
    cx.update(|cx| {
        cx.set_global(Settings {
            transparency: true,
            ..Settings::default()
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(path);
        view
    });
    cx.run_until_parked();
    let position = cx.debug_bounds("appearance-scroll").unwrap().center();
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let edit = |cx: &mut gpui::VisualTestContext, label: &'static str, value: &str| {
        let position = cx.debug_bounds(label).unwrap().center();
        cx.simulate_click(position, Default::default());
        cx.run_until_parked();
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input(value);
    };
    for (input, key, expected) in [
        ("124", "enter", 0.),
        ("-2", "enter", 1.),
        ("15.7", "enter", 0.84),
        ("43", "escape", 0.84),
        ("oops", "enter", 0.84),
    ] {
        edit(cx, "Transparency", input);
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            assert_eq!(
                v.transparency.read(cx).value().start(),
                ((1. - expected) * 100_f32).round()
            )
        });
        cx.update(|_, cx| assert_eq!(cx.global::<Settings>().background_opacity, expected));
    }
    if crate::theme::adjustable_blur() {
        edit(cx, "Blur radius", "27.5");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(cx.global::<Settings>().blur_radius, 28));
    }
    edit(cx, "Transparency", "9");
    let editor = cx.debug_bounds("Editor").unwrap().center();
    cx.simulate_click(editor, Default::default());
    cx.run_until_parked();
    view.read_with(cx, |v, cx| {
        assert!(v.page == Page::Editor);
        assert_eq!(v.opacity_input.state.read(cx).value().as_ref(), "16");
        assert_eq!(cx.global::<Settings>().background_opacity, 0.84);
    });
}

#[gpui::test]
fn background_preferences_survive_theme_switches(cx: &mut gpui::TestAppContext) {
    use gpui::WindowBackgroundAppearance;
    use gpui_component::slider::SliderEvent;
    cx.update(gpui_component::init);
    cx.update(|cx| {
        cx.set_global(Settings {
            transparency: true,
            background_opacity: 0.9,
            ..Settings::default()
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let file = path.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(file);
        view
    });
    cx.run_until_parked();
    let slider = view.read_with(cx, |v, _| v.transparency.clone());
    cx.update(|_, cx| slider.update(cx, |_, cx| cx.emit(SliderEvent::Change(15.0.into()))));
    cx.run_until_parked();
    assert!(!path.exists());
    cx.update(|_, cx| slider.update(cx, |_, cx| cx.emit(SliderEvent::Release(15.0.into()))));
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            crate::theme::backdrop(cx.global::<Settings>()),
            WindowBackgroundAppearance::Blurred
        );
        view.update(cx, |v, cx| {
            v.change(cx, |s| s.blur_radius = 36);
            v.change(cx, |s| s.transparency = false);
            assert_eq!(
                crate::theme::backdrop(cx.global::<Settings>()),
                WindowBackgroundAppearance::Opaque
            );
            v.change(cx, |s| s.transparency = true);
            v.change(cx, |s| s.background_blur = false);
            v.change(cx, |s| {
                s.theme = crate::theme::ColorTheme::parse("rose-pine").unwrap()
            });
        });
        assert_eq!(
            crate::theme::backdrop(cx.global::<Settings>()),
            WindowBackgroundAppearance::Transparent
        );
        let theme = cx.theme();
        assert_eq!(
            theme.tokens.background.background,
            theme.background.opacity(0.85).into()
        );
        assert_eq!(theme.background.a, 1.0);
        assert_eq!(theme.popover.a, 1.0);
        let saved = Settings::from_preferences(super::load(Some(&path)));
        assert_eq!(saved.background_opacity, 0.85);
        assert_eq!(saved.blur_radius, 36);
        assert!(saved.transparency);
        assert!(!saved.background_blur);
    });
}

#[gpui::test]
fn variant_gear_updates_preview_without_selecting_theme(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Appearance, ColorTheme};
    use gpui_component::ThemeMode;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    let path = file.clone();
    cx.update(gpui_component::init);
    cx.update(|cx| cx.set_global(Settings::default()));
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(path);
        view
    });
    cx.run_until_parked();
    let theme = ColorTheme::parse("gruvbox").unwrap();
    let click = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        let pos = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
    };
    assert!(cx.debug_bounds("variants-default").is_none());
    click(cx, "variants-gruvbox");
    click(cx, "dark-Hard");
    cx.update(|_, cx| {
        assert!(cx.global::<Settings>().theme == ColorTheme::DEFAULT);
        assert_eq!(
            theme.palette(ThemeMode::Dark, cx).name.as_ref(),
            "Gruvbox Dark Hard"
        );
        assert_eq!(
            theme.palette(ThemeMode::Light, cx).name.as_ref(),
            "Gruvbox Light Medium"
        );
        view.update(cx, |v, cx| {
            v.change(cx, |s| {
                s.theme = theme;
                s.appearance = Appearance::Light;
            })
        });
    });
    cx.run_until_parked();
    click(cx, "variants-gruvbox");
    click(cx, "light-Soft");
    cx.update(|_, cx| {
        assert_eq!(
            cx.theme().background,
            theme
                .palette(ThemeMode::Light, cx)
                .highlight
                .as_ref()
                .unwrap()
                .editor_background
                .unwrap()
        );
        let saved = Settings::from_preferences(super::load(Some(&file)));
        assert_eq!(saved.theme_variants["gruvbox"]["dark"], "Hard");
        assert_eq!(saved.theme_variants["gruvbox"]["light"], "Soft");
    });
}

#[gpui::test]
fn single_palette_disables_unavailable_modes_without_losing_preference(
    cx: &mut gpui::TestAppContext,
) {
    use crate::theme::{Appearance, ColorTheme};
    cx.update(gpui_component::init);
    cx.update(|cx| {
        cx.set_global(Settings {
            theme: ColorTheme::DEFAULT,
            ..Settings::default()
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(path);
        view
    });
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, label: &'static str| {
        let point = cx.debug_bounds(label).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    click(cx, "Light");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.change(cx, |s| s.theme = ColorTheme::parse("nord").unwrap())
        })
    });
    cx.run_until_parked();
    click(cx, "System");
    click(cx, "Light");
    cx.update(|_, cx| {
        assert!(cx.theme().is_dark());
        assert_eq!(cx.global::<Settings>().appearance, Appearance::Light);
    });
    click(cx, "default");
    cx.update(|_, cx| assert!(!cx.theme().is_dark()));
    click(cx, "System");
    cx.update(|_, cx| {
        assert_eq!(
            cx.theme().mode,
            gpui_component::ThemeMode::from(cx.window_appearance())
        )
    });
}

#[gpui::test]
fn shortcuts_record_cancel_conflict_and_reset(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(|cx| {
        cx.set_global(Settings::default());
        crate::workspace::bind_keys(cx);
        super::shortcuts::init(cx, None);
    });
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    let path = file.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(path);
        view
    });
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let point = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    click(cx, "Shortcuts");
    let id = "shortcut-pyde::MoveLinesUp:Input:alt-up";
    click(cx, id);
    cx.simulate_keystrokes("escape");
    assert!(!file.exists());
    click(cx, id);
    cx.simulate_keystrokes("alt-down");
    assert!(view.read_with(cx, |v, _| v.error.is_some()));
    click(cx, id);
    cx.simulate_keystrokes("ctrl-shift-u");
    cx.run_until_parked();
    let saved = super::load(Some(&file));
    assert_eq!(
        saved["shortcuts"]["pyde::MoveLinesUp:Input:alt-up"].as_str(),
        Some("ctrl-shift-u")
    );
    let mapped = |cx: &mut gpui::VisualTestContext, key| {
        cx.update(|_, cx| {
            cx.all_bindings_for_input(&[gpui::Keystroke::parse(key).unwrap()])
                .iter()
                .any(|b| b.action().name() == "pyde::MoveLinesUp")
        })
    };
    assert!(!mapped(cx, "alt-up"));
    assert!(mapped(cx, "ctrl-shift-u"));
    click(cx, "reset-pyde::MoveLinesUp:Input:alt-up");
    assert!(mapped(cx, "alt-up"));
}

#[gpui::test]
fn editor_controls_save_changes(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(|cx| cx.set_global(Settings::default()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let file = path.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = SettingsView::new(window, cx);
        view.path = Some(file);
        view
    });
    cx.run_until_parked();
    let editor = cx.debug_bounds("Editor").unwrap().center();
    cx.simulate_click(editor, Default::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.read(cx).width.state.clone().update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    });
    cx.simulate_input("2");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let toggle = cx.debug_bounds("format-on-save").unwrap().center();
    cx.simulate_click(toggle, Default::default());
    cx.run_until_parked();
    let saved = super::load(Some(&path));
    assert_eq!(saved["editor"]["tab_size"].as_integer(), Some(2));
    assert_eq!(saved["editor"]["format_on_save"].as_bool(), Some(false));
}

impl SettingsView {
    fn scope_position(&mut self) -> f32 {
        let target = if self.local { 1. } else { 0. };
        let Some((started, from)) = self.scope_motion else {
            return target;
        };
        let t = started.elapsed().as_secs_f32() / 0.16;
        if t >= 1. {
            self.scope_motion = None;
            return target;
        }
        from + (target - from) * t * t * (3. - 2. * t)
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let position = self.scope_position();
        if self.scope_motion.is_some() {
            window.request_animation_frame();
        }
        let theme = cx.theme();
        let width = typography::secondary(cx) * 6.5;
        let knob = typography::secondary(cx) * 1.5;
        // Reveal the active label only once the knob clears its text.
        let progress = if self.local { position } else { 1. - position };
        let label_opacity = ((progress - 0.8) * 5.).clamp(0., 1.);
        let ink = theme
            .foreground
            .blend(theme.primary_foreground.opacity(position));
        let inset = crate::workspace::Workspace::window_inset(window);
        let has_folder = cx
            .try_global::<super::Layers>()
            .is_some_and(|layers| layers.path.is_some());
        let sidebar = div()
            .w(px(148.))
            .flex_shrink_0()
            .h_full()
            .bg(crate::theme::panel_background(cx, theme.muted))
            .border_r_1()
            .border_color(theme.border)
            .p_2()
            .pl(theme.font_size * 0.5 + inset)
            .child(
                div()
                    .id("settings-scope")
                    .flex()
                    .items_center()
                    .w(width)
                    .mx_auto()
                    .rounded_full()
                    .border_1()
                    .border_color(
                        theme
                            .muted_foreground
                            .blend(theme.primary.opacity(position)),
                    )
                    .bg(theme.primary.opacity(position))
                    .text_color(ink)
                    .p(px(3.))
                    .mb_3()
                    .text_size(typography::secondary(cx))
                    .when(has_folder, |d| {
                        d.cursor_pointer().on_click(
                            cx.listener(|this, _, window, cx| this.scope(!this.local, window, cx)),
                        )
                    })
                    .when(!has_folder, |d| d.opacity(0.6))
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .left(px(3.) + (width - knob - px(8.)) * position)
                            .size(knob)
                            .rounded_full()
                            .bg(ink),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(knob)
                            .line_height(knob)
                            .when(self.local, |d| d.mr(knob))
                            .when(!self.local, |d| d.ml(knob))
                            .opacity(label_opacity)
                            .text_center()
                            .font_semibold()
                            .child(if self.local { "Local" } else { "Global" }),
                    ),
            )
            .children(
                [
                    (Page::Appearance, "Appearance"),
                    (Page::Editor, "Editor"),
                    (Page::Terminal, "Terminal"),
                    (Page::Shortcuts, "Shortcuts"),
                ]
                .into_iter()
                .filter(|(page, _)| !self.local || *page != Page::Terminal)
                .map(|(page, title)| {
                    let hover = theme.secondary;
                    div()
                        .id(title)
                        .debug_selector(move || title.into())
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1p5()
                        .mb_1()
                        .hover(move |s| s.bg(hover))
                        .when(page == self.page, |row| {
                            row.bg(theme.accent).font_semibold()
                        })
                        .child(title)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.recording = None;
                            this.error = None;
                            this.page = page;
                            cx.notify();
                        }))
                }),
            );
        let (heading, content) = match self.page {
            Page::Appearance => ("Appearance", self.appearance(cx).into_any_element()),
            Page::Editor => ("Editor", self.editor(cx).into_any_element()),
            Page::Terminal => (
                "Terminal",
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Warn if the shell exits before the first command")
                    .child(
                        gpui_component::switch::Switch::new("warn-on-early-exit")
                            .checked(cx.global::<Settings>().warn_on_early_exit)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.change(cx, |s| s.warn_on_early_exit = *checked);
                            })),
                    )
                    .into_any_element(),
            ),
            Page::Shortcuts => ("Shortcuts", self.shortcuts(cx).into_any_element()),
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .track_focus(&self.focus)
            .key_context("PydeSettings")
            .on_action(|_: &CloseSettings, window, _| window.remove_window())
            .text_size(typography::interface(cx))
            .child(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .p_5()
                    .pr(theme.font_size * 1.25 + inset)
                    .pb(theme.font_size * 1.25 + inset)
                    .child(div().font_semibold().mb_4().child(heading))
                    .child(content)
                    .children(self.error.clone().map(|msg| {
                        div()
                            .mt_3()
                            .text_size(typography::secondary(cx))
                            .text_color(theme.red)
                            .child(msg)
                    })),
            );
        let settings = div().size_full().flex().flex_col();
        #[cfg(target_os = "macos")]
        let settings = settings.child(crate::workspace::title_bar("Settings", cx));
        settings.child(body)
    }
}

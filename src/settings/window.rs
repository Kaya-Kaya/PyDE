use super::Settings;
use crate::workspace::typography;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, StatefulInteractiveElement, Styled, Window,
    WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use gpui_component::{ActiveTheme, Root, StyledExt, input::InputState};

gpui::actions!(pyde, [OpenSettings, CloseSettings]);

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
        KeyBinding::new("cmd-w", CloseSettings, Some("PydeSettings")),
    ]);
    cx.on_action(|_: &OpenSettings, cx| cx.defer(open));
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
    Shortcuts,
}

pub(super) struct SettingsView {
    page: Page,
    pub(super) focus: FocusHandle,
    pub(super) recording: Option<usize>,
    pub(super) width: Entity<InputState>,
    pub(super) path: Option<std::path::PathBuf>,
    pub(super) error: Option<String>,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self::listen_for_shortcut(window, cx);
        Self {
            recording: None,
            page: Page::Appearance,
            focus,
            width: Self::width_input(window, cx),
            path: Settings::path(),
            error: None,
        }
    }

    pub(super) fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Settings)) {
        let previous = *cx.global::<Settings>();
        let mut next = previous;
        edit(&mut next);
        if next == previous {
            return;
        }
        let result = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("No configuration directory"))
            .and_then(|path| next.persist(previous, path));
        match result {
            Ok(()) => {
                self.error = None;
                cx.set_global(next);
                if next.theme != previous.theme || next.appearance != previous.appearance {
                    next.theme.apply(next.appearance, cx);
                }
            }
            Err(error) => self.error = Some(format!("Could not save settings: {error}")),
        }
        cx.notify();
    }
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
    let path = dir.path().join("settings.json");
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
    let file = dir.path().join("settings.json");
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
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        saved["shortcuts"]["pyde::MoveLinesUp:Input:alt-up"],
        "ctrl-shift-u"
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
    let path = dir.path().join("settings.json");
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
        view.read(cx).width.clone().update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    });
    cx.simulate_input("2");
    cx.run_until_parked();
    let toggle = cx.debug_bounds("format-on-save").unwrap().center();
    cx.simulate_click(toggle, Default::default());
    cx.run_until_parked();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({"tab_size":2,"format_on_save":false})
    );
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let inset = crate::workspace::Workspace::window_inset(window);
        let sidebar = div()
            .w(px(148.))
            .flex_shrink_0()
            .h_full()
            .bg(theme.muted)
            .border_r_1()
            .border_color(theme.border)
            .p_2()
            .pl(theme.font_size * 0.5 + inset)
            .children(
                [
                    (Page::Appearance, "Appearance"),
                    (Page::Editor, "Editor"),
                    (Page::Shortcuts, "Shortcuts"),
                ]
                .into_iter()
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
            Page::Shortcuts => ("Shortcuts", self.shortcuts(cx).into_any_element()),
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .track_focus(&self.focus)
            .key_context("PydeSettings")
            .on_action(|_: &CloseSettings, window, _| window.remove_window())
            .text_size(typography::INTERFACE)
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
                            .text_size(typography::SECONDARY)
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

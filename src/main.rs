mod document;
mod providers;
mod python;
mod zuban;

use std::{path::PathBuf, rc::Rc, time::Duration};

use document::Document;

use gpui::{
    App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, QuitMode, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Task, TaskExt, Window, WindowBounds, WindowOptions, div, px, relative, rgb, size,
};
use gpui_component::{
    ActiveTheme, Root,
    input::{
        Editor, EditorState, Enter, GoToDefinition, IndentInline, InputEvent, ShowCompletions,
    },
    tooltip::Tooltip,
};
use gpui_platform::application;
use lsp_types::{Diagnostic, DiagnosticSeverity, SignatureHelp};
use serde::Deserialize;
use zuban::Zuban;

gpui::actions!(pyde, [Save]);

#[derive(Deserialize)]
struct Report {
    items: Vec<Diagnostic>,
}

struct Workspace {
    editor: Entity<EditorState>,
    document: Document,
    client: Option<Rc<Zuban>>,
    save_error: Option<String>,
    choosing_path: bool,
    output: SharedString,
    run_status: String,
    run_task: Option<Task<()>>,
    debug_commands: Option<smol::channel::Sender<&'static str>>,
    paused: bool,
    output_scroll: ScrollHandle,
    status: String,
    signature: String,
    diagnostics_task: Task<()>,
    signature_task: Task<()>,
}

impl Workspace {
    fn with_document(document: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("python")
                .default_value(document.saved.to_string())
        });
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        Self {
            editor,
            document,
            client: None,
            save_error: None,
            choosing_path: false,
            output: "Run your code to see output here.".into(),
            run_status: String::new(),
            run_task: None,
            debug_commands: None,
            paused: false,
            output_scroll: ScrollHandle::new(),
            status: "Starting Zuban…".into(),
            signature: String::new(),
            diagnostics_task: Task::ready(()),
            signature_task: Task::ready(()),
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let Ok(client) = Zuban::start(self.document.path.as_deref(), cx) else {
            self.status = "Zuban: invalid project path".into();
            return;
        };
        let client = Rc::new(client);
        self.editor.update(cx, |editor, _| {
            let lsp = editor.lsp_mut();
            lsp.completion_provider = Some(client.clone());
            lsp.hover_provider = Some(client.clone());
            lsp.definition_provider = Some(client.clone());
        });
        self.check(&client, cx);
        self.client = Some(client);
    }

    fn new(document: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self::with_document(document, window, cx);
        workspace.connect(cx);
        let editor = &workspace.editor;
        cx.subscribe(editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
                if let Some(client) = this.client.clone() {
                    this.check(&client, cx);
                    this.signature_help(&client, cx);
                }
            }
        })
        .detach();
        let mut cursor = editor.read(cx).cursor();
        cx.observe(editor, move |this, editor, cx| {
            let next = editor.read(cx).cursor();
            if next != cursor {
                cursor = next;
                if let Some(client) = this.client.clone() {
                    this.signature_help(&client, cx);
                }
            }
        })
        .detach();
        workspace
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_path {
            return;
        }
        if let Some(path) = self.document.path.clone() {
            self.save_to(path, cx);
            return;
        }
        self.choosing_path = true;
        let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let prompt = cx.prompt_for_new_path(&directory, Some("untitled.py"));
        cx.spawn(async move |this, cx| {
            let result = prompt.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |this, cx| {
                this.choosing_path = false;
                match result {
                    Ok(Some(path)) => this.save_to(path, cx),
                    Ok(None) => (),
                    Err(err) => this.save_error = Some(format!("Save failed: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let first_save = self.document.path.is_none();
        match self.document.save(path, self.editor.read(cx).text()) {
            Ok(()) => {
                self.save_error = None;
                if first_save {
                    self.connect(cx);
                }
            }
            Err(err) => self.save_error = Some(format!("Save failed: {err}")),
        }
        cx.notify();
    }

    fn file_status(&self, cx: &App) -> impl IntoElement {
        let name = self
            .document
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        div()
            .flex()
            .gap_2()
            .child(name)
            .children(
                self.document
                    .is_dirty(self.editor.read(cx).text())
                    .then(|| div().text_color(cx.theme().yellow).child("● Unsaved")),
            )
            .children(
                self.save_error
                    .clone()
                    .map(|err| div().text_color(cx.theme().red).child(err)),
            )
    }

    fn toggle_run(&mut self, debug: bool, cx: &mut Context<Self>) {
        self.paused = false;
        self.debug_commands = None;
        if self.run_task.take().is_some() {
            // Dropping the task also drops the kill-on-drop Python child.
            self.run_status = "Stopped".into();
            cx.notify();
            return;
        }
        let source = self.editor.read(cx).value();
        self.output = SharedString::default();
        let commands = debug.then(|| {
            let (sender, receiver) = smol::channel::bounded(1);
            self.debug_commands = Some(sender);
            receiver
        });
        self.run_status = if debug { "Debugging…" } else { "Running…" }.into();
        self.run_task = Some(cx.spawn(async move |this, cx| {
            let result = python::run(&source, commands, |output, paused| {
                let _ = this.update(cx, |this, cx| {
                    this.output = output.into();
                    this.paused = paused;
                    if paused {
                        this.run_status = "Paused".into();
                        this.output_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                });
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.run_task = None;
                this.debug_commands = None;
                this.paused = false;
                match result {
                    Ok(status) => this.run_status = status,
                    Err(error) => {
                        this.run_status = "Failed".into();
                        this.output = format!("{error:#}").into();
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn output_pane(&self, cx: &Context<Self>) -> impl IntoElement {
        let running = self.run_task.is_some();
        let action = |id: &'static str, icon: &'static str, label: &'static str, color, debug| {
            div()
                .id(id)
                .aria_label(label)
                .cursor_pointer()
                .rounded_md()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xffffff))
                .bg(rgb(color))
                .hover(|style| style.opacity(0.85))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_run(debug, cx)))
                .child(icon)
        };
        div()
            .w(relative(0.36))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child("Output")
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.run_status.clone()),
                    )
                    .children(
                        (!running)
                            .then(|| action("debug-python", "🐞", "Debug Python", 0x1d4ed8, true)),
                    )
                    .child(if running {
                        action("stop-python", "■", "Stop", 0xb91c1c, false)
                    } else {
                        action("run-python", "▶", "Run Python", 0x15803d, false)
                    }),
            )
            .children(self.paused.then(|| {
                div().flex().flex_wrap().gap_1().p_2().children(
                    [
                        ("Step", "step\n"),
                        ("Next", "next\n"),
                        ("Locals", python::LOCALS),
                        ("Continue", "continue\n"),
                    ]
                    .into_iter()
                    .map(|(name, command)| {
                        div()
                            .id(name)
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .bg(cx.theme().secondary)
                            .hover(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(sender) = &this.debug_commands
                                    && sender.try_send(command).is_ok()
                                {
                                    this.paused = false;
                                    this.run_status = "Debugging…".into();
                                    cx.notify();
                                }
                            }))
                            .child(name)
                    }),
                )
            }))
            .child(
                div()
                    .id("python-output")
                    .track_scroll(&self.output_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .font_family(cx.theme().mono_font_family.clone())
                    .whitespace_nowrap()
                    .child(self.output.clone()),
            )
    }

    fn check(&mut self, client: &Zuban, cx: &mut Context<Self>) {
        let client = client.clone();
        let text = self.editor.read(cx).text().clone();
        self.diagnostics_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(180)).await;
            let report = client
                .request::<Report>("textDocument/diagnostic", text.clone(), None)
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.editor.read(cx).text() != &text {
                    return;
                }
                let items = match report {
                    Ok(mut report) => {
                        report.items.sort_by_key(|d| d.range.start);
                        let count = |severity| {
                            report
                                .items
                                .iter()
                                .filter(|d| d.severity == Some(severity))
                                .count()
                        };
                        this.status = format!(
                            "Zuban   Errors: {}   Warnings: {}",
                            count(DiagnosticSeverity::ERROR),
                            count(DiagnosticSeverity::WARNING)
                        );
                        report.items
                    }
                    Err(err) => {
                        eprintln!("Diagnostics: {err:#}");
                        this.status = "Zuban unavailable · check zuban or uvx on PATH".into();
                        Vec::new()
                    }
                };
                this.editor.update(cx, |editor, cx| {
                    if let Some(set) = editor.diagnostics_mut() {
                        set.reset(&text);
                        set.extend(items);
                        cx.notify();
                    }
                });
                cx.notify();
            });
        });
    }

    fn signature_help(&mut self, client: &Zuban, cx: &mut Context<Self>) {
        let client = client.clone();
        let editor = self.editor.read(cx);
        let text = editor.text().clone();
        let position = editor.cursor_position();
        self.signature_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(90)).await;
            let help = client
                .request::<Option<SignatureHelp>>("textDocument/signatureHelp", text, position)
                .await;
            let label = help
                .ok()
                .flatten()
                .and_then(|help| {
                    let sig = help
                        .signatures
                        .get(help.active_signature.unwrap_or(0) as usize)?;
                    Some(match sig.active_parameter.or(help.active_parameter) {
                        Some(n) if n < u32::MAX => format!("Argument {} · {}", n + 1, sig.label),
                        _ => sig.label.clone(),
                    })
                })
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.signature != label {
                    this.signature = label;
                    cx.notify();
                }
            });
        });
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(Self::save))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.editor.read(cx).completion_menu_state().open {
                    cx.stop_propagation();
                    window.dispatch_action(
                        Box::new(Enter {
                            secondary: false,
                            shift: false,
                        }),
                        cx,
                    );
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(Editor::new(&self.editor).h(relative(1.)).appearance(false)),
                    )
                    .child(self.output_pane(cx)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .children((!self.signature.is_empty()).then(|| {
                        div()
                            .max_h(px(84.))
                            .overflow_hidden()
                            .child(self.signature.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(self.file_status(cx))
                            .child(self.status.clone()),
                    ),
            )
    }
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("ctrl-space", ShowCompletions, Some("Input")),
        KeyBinding::new("f12", GoToDefinition, Some("Input")),
    ]);
}

fn main() -> anyhow::Result<()> {
    let document = Document::from_args()?;
    application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            bind_keys(cx);
            let bounds = Bounds::centered(None, size(px(960.0), px(620.0)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    let workspace = cx.new(|cx| Workspace::new(document, window, cx));
                    cx.new(|cx| Root::new(workspace, window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}

#[cfg(test)]
#[gpui::test]
fn save_focused_editor(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.py");
    std::fs::write(&path, "x = 1\n").unwrap();
    let document = Document::open(&path).unwrap();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Workspace::with_document(document, window, cx));
    let dirty = |workspace: &Workspace, cx: &App| {
        workspace
            .document
            .is_dirty(workspace.editor.read(cx).text())
    };
    assert!(!view.read_with(cx, dirty));
    cx.simulate_keystrokes("a");
    assert!(view.read_with(cx, dirty));
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert!(!view.read_with(cx, dirty));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "ax = 1\n");
}

#[cfg(test)]
#[gpui::test]
fn tab_accepts_selection_then_indents(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |view, _| view.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let items = ["pow", "print"]
                .into_iter()
                .map(|label| lsp_types::CompletionItem {
                    label: label.into(),
                    ..Default::default()
                })
                .collect();
            editor.present_completion_items(0, "", items, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("down tab");
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), "print");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let value = editor.read_with(cx, |e, _| e.value().to_string());
    assert!(value.len() > 5 && value.trim() == "print");
}

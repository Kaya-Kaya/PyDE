mod document;
mod providers;
mod python;
mod ruff;
mod zuban;

use std::{path::PathBuf, rc::Rc, time::Duration};

use document::Document;
use gpui::prelude::FluentBuilder;

use gpui::{
    App, AppContext, AvailableSpace, Bounds, Context, Entity, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, QuitMode, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Task, TaskExt, Window, WindowBounds, WindowOptions, div,
    px, relative, rgb, size,
};
use gpui_component::{
    ActiveTheme, Root, ThemeStyled,
    input::{
        Backspace, Editor, EditorState, Enter, Escape, GoToDefinition, IndentInline, InputEvent,
        InputHitArea, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, RopeExt,
        ShowCompletions,
    },
    tooltip::Tooltip,
};
use gpui_platform::application;
use lsp_types::{Diagnostic, DiagnosticSeverity, ParameterLabel, SignatureHelp};
use serde::Deserialize;
use zuban::Zuban;

gpui::actions!(pyde, [Save]);

#[derive(Deserialize)]
struct Report {
    items: Vec<Diagnostic>,
}

#[derive(Default, PartialEq)]
struct Signature {
    label: String,
    active: Option<std::ops::Range<usize>>,
    documentation: Option<String>,
}

struct CallSite {
    callee: usize,
    last_argument_end: Option<usize>,
}

impl Signature {
    async fn for_call(
        client: &Zuban,
        text: gpui_component::input::Rope,
        cursor: usize,
    ) -> Option<Self> {
        let position = text.offset_to_position(cursor);
        let mut help = client
            .request::<Option<SignatureHelp>>("textDocument/signatureHelp", text.clone(), position)
            .await
            .ok()??;
        // Zuban chooses an overload using only arguments up to the requested
        // position. Ask again at the final argument, keeping the original
        // response's per-overload active parameter for the actual caret.
        let snapshot = text.clone();
        let call = smol::unblock(move || Self::call_site(&snapshot.to_string(), cursor)).await;
        if help.signatures.len() > 1 {
            if let Some(end) = call.as_ref().and_then(|call| call.last_argument_end)
                && end > cursor
                && let Ok(Some(full)) = client
                    .request::<Option<SignatureHelp>>(
                        "textDocument/signatureHelp",
                        text.clone(),
                        text.offset_to_position(end),
                    )
                    .await
                && let Some(selected) = full
                    .signatures
                    .get(full.active_signature.unwrap_or(0) as usize)
                && let Some(index) = help
                    .signatures
                    .iter()
                    .position(|sig| sig.label == selected.label)
            {
                help.active_signature = Some(index as u32);
            }
        }
        let mut signature = Self::from_help(help)?;
        if signature.documentation.is_none()
            && let Some(call) = call
            && let Ok(Some(hover)) = client.documented_hover(text, call.callee).await
        {
            signature.documentation = providers::hover_docs(&hover).map(str::to_owned);
        }
        Some(signature)
    }

    fn call_site(source: &str, cursor: usize) -> Option<CallSite> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .ok()?;
        let tree = parser.parse(source, None)?;
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(cursor.checked_sub(1)?, cursor)?;
        while node.kind() != "argument_list" || node.end_byte() <= cursor {
            node = node.parent()?;
        }
        let function = node.parent()?.child_by_field_name("function")?;
        let callee = function
            .child_by_field_name("attribute")
            .unwrap_or(function)
            .start_byte();
        let mut walk = node.walk();
        let last_argument_end = node
            .named_children(&mut walk)
            .filter(|arg| !arg.is_extra() && !arg.is_missing())
            .map(|arg| arg.end_byte())
            .last();
        Some(CallSite {
            callee,
            last_argument_end,
        })
    }

    fn from_help(help: SignatureHelp) -> Option<Self> {
        let sig = help
            .signatures
            .get(help.active_signature.unwrap_or(0) as usize)?;
        let active = sig
            .active_parameter
            .or(help.active_parameter)
            .and_then(|index| {
                let parameter = sig.parameters.as_ref()?.get(index as usize)?;
                let start = match &parameter.label {
                    ParameterLabel::LabelOffsets([start, _]) => {
                        // LSP signature offsets count UTF-16 units; GPUI styles byte ranges.
                        let mut chars = sig.label.chars();
                        let mut units = *start;
                        while units > 0 {
                            units = units.checked_sub(chars.next()?.len_utf16() as u32)?;
                        }
                        sig.label.len() - chars.as_str().len()
                    }
                    ParameterLabel::Simple(name) => sig.label.find(name)?,
                };
                Some(Self::parameter_range(&sig.label, start))
            });
        Some(Self {
            label: sig.label.clone(),
            active,
            documentation: sig
                .documentation
                .as_ref()
                .map(|docs| match docs {
                    lsp_types::Documentation::String(text) => text.clone(),
                    lsp_types::Documentation::MarkupContent(markup) => markup.value.clone(),
                })
                .filter(|docs| !docs.trim().is_empty()),
        })
    }

    fn format_hover_label(label: &str) -> String {
        if label.chars().count() <= 56 || label.contains('\n') {
            return label.to_owned();
        }
        let prefix = label.find("def ").map_or(0, |i| i + 4);
        let Some(open) = label[prefix..].find('(').map(|i| prefix + i) else {
            return label.to_owned();
        };
        let mut formatted = label[..=open].to_owned();
        let mut pos = open + 1;
        loop {
            pos = label.len() - label[pos..].trim_start().len();
            if label[pos..].starts_with(')') {
                formatted.push('\n');
                formatted.push_str(&label[pos..]);
                return formatted;
            }
            let range = Self::parameter_range(label, pos);
            if range.is_empty() {
                return label.to_owned();
            }
            formatted.push_str("\n    ");
            formatted.push_str(&label[range.clone()]);
            pos = label.len() - label[range.end..].trim_start().len();
            match label.as_bytes().get(pos) {
                Some(b',') => {
                    formatted.push(',');
                    pos += 1;
                }
                Some(b')') => (),
                _ => return label.to_owned(),
            }
        }
    }

    fn parameter_range(label: &str, start: usize) -> std::ops::Range<usize> {
        // Zuban identifies just the name. Include *args / **kwargs and scan
        // past commas inside annotations, quoted defaults and nested calls.
        let start = label[..start].trim_end_matches('*').len();
        let mut depth = 0;
        let mut quote = None;
        let mut chars = label[start..].char_indices();
        while let Some((i, ch)) = chars.next() {
            if let Some(delimiter) = quote {
                if ch == '\\' {
                    chars.next();
                } else if ch == delimiter {
                    quote = None;
                }
                continue;
            }
            match ch {
                '\'' | '"' => quote = Some(ch),
                '(' | '[' | '{' => depth += 1,
                ',' | ')' if depth == 0 => return start..label[..start + i].trim_end().len(),
                ')' | ']' | '}' if depth > 0 => depth -= 1,
                _ => {}
            }
        }
        start..label.len()
    }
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
    problems_scroll: ScrollHandle,
    hovered_problem: Option<usize>,
    preview_row: Option<usize>,
    problem_highlight: RangeDecorationCollection,
    status: String,
    signature: Signature,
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
        let problem_highlight = editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.create_range_decorations_collection(Vec::new(), cx)
        });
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
            problems_scroll: ScrollHandle::new(),
            hovered_problem: None,
            preview_row: None,
            problem_highlight,
            status: "Starting Zuban and Ruff…".into(),
            signature: Signature::default(),
            diagnostics_task: Task::ready(()),
            signature_task: Task::ready(()),
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let Ok(client) = Zuban::start(self.document.path.as_deref(), cx) else {
            self.client = None;
            self.check(cx);
            return;
        };
        let client = Rc::new(client);
        self.editor.update(cx, |editor, cx| {
            let lsp = editor.lsp_mut();
            lsp.completion_provider = Some(client.clone());
            lsp.hover_provider = Some(Rc::new(providers::IdentifierHover {
                client: client.as_ref().clone(),
                editor: cx.weak_entity(),
            }));
            lsp.definition_provider = Some(client.clone());
        });
        self.client = Some(client);
        self.check(cx);
    }

    fn new(document: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self::with_document(document, window, cx);
        workspace.connect(cx);
        let editor = &workspace.editor;
        cx.subscribe(editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
                this.check(cx);
                if let Some(client) = this.client.clone() {
                    this.signature_help(&client, cx);
                }
            }
        })
        .detach();
        let mut cursor = editor.read(cx).cursor();
        cx.observe(editor, move |this, editor, cx| {
            // Keep native squiggles, but show diagnostics only in the Problems pane.
            if editor.read(cx).diagnostic_popover().is_some() {
                editor.update(cx, |editor, cx| editor.clear_diagnostic_popover(cx));
            }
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
            .children(self.problems_pane(cx))
    }

    fn character_at(editor: &EditorState, position: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let hit = editor.hit_test(position)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer || offset > editor.text().len() {
            return None;
        }
        // A hit is the nearest insertion point. The pointer can be over the
        // character on either side of it, including the last one in a range.
        let caret = editor.range_to_bounds(&(offset..offset))?;
        let offset = if position.y < caret.top() || position.x < caret.left() {
            editor.text().floor_char_boundary(offset.checked_sub(1)?)
        } else {
            offset
        };
        let ch = editor.text().char_at(offset)?;
        let bounds = editor.range_to_bounds(&(offset..offset + ch.len_utf8()))?;
        (ch != '\n' && bounds.contains(&position)).then_some(offset)
    }

    fn problem_at(editor: &EditorState, position: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let diagnostics = editor.diagnostics()?;
        if diagnostics.is_empty() {
            return None;
        }
        let offset = Self::character_at(editor, position)?;
        diagnostics
            .iter()
            .position(|entry| entry.range.contains(&offset))
    }

    fn hover_problem(&mut self, next: Option<usize>, cx: &mut Context<Self>) {
        if next != self.hovered_problem {
            self.hovered_problem = next;
            if let Some(index) = next {
                self.problems_scroll.scroll_to_item(index);
            }
            cx.notify();
        }
    }

    fn problem_tracker(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let editor = self.editor.clone();
        let hovered = self.hovered_problem;
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, hitbox, window, cx| {
                // Global mouse listeners bypass popup occlusion unless we check
                // the editor's hitbox before resolving the underlying text.
                // Recheck after layout, even if diagnostics or scrolling changed
                // underneath a stationary pointer.
                let next = if hitbox.is_hovered(window) {
                    Self::problem_at(editor.read(cx), window.mouse_position())
                } else {
                    None
                };
                if next != hovered {
                    let workspace = workspace.clone();
                    cx.defer(move |cx| {
                        let _ = workspace.update(cx, |this, cx| this.hover_problem(next, cx));
                    });
                }
                // Capture before the editor or its overlays handle the event.
                let exit = workspace.clone();
                window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = exit.update(cx, |this, cx| this.hover_problem(None, cx));
                    }
                });
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        // GPUI keeps the popup open when the nearest caret is still
                        // in the symbol, even on the preceding space or punctuation.
                        let state = editor.read(cx);
                        if let Some(hover) = state.hover_popover()
                            && hitbox.is_hovered(window)
                            && !Self::character_at(state, event.position)
                                .is_some_and(|offset| hover.symbol_range.contains(&offset))
                        {
                            editor.update(cx, |state, cx| state.dismiss_hover_popover(cx));
                        }
                        let next = if hitbox.is_hovered(window) {
                            Self::problem_at(editor.read(cx), event.position)
                        } else {
                            None
                        };
                        let _ = workspace.update(cx, |this, cx| this.hover_problem(next, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn preview_problem(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        use gpui_component::highlighter::DiagnosticSeverity as Severity;

        let entry = index.and_then(|i| self.editor.read(cx).diagnostics()?.iter().nth(i));
        let Some(entry) = entry else {
            self.preview_row = None;
            self.problem_highlight.clear(cx);
            return;
        };
        let color = match entry.diagnostic.severity {
            Severity::Error => cx.theme().red,
            Severity::Warning => cx.theme().yellow,
            _ => cx.theme().muted_foreground,
        };
        let highlight = RangeDecoration::new(entry.range.clone())
            .with_style(RangeDecorationStyle::Fill)
            .with_color(color.opacity(0.25));
        self.preview_row = index;
        self.problem_highlight.set(vec![highlight], cx);
    }

    fn problems_pane(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        use gpui_component::highlighter::DiagnosticSeverity as Severity;

        let diagnostics = self.editor.read(cx).diagnostics()?;
        if diagnostics.is_empty() {
            return None;
        }
        let rows = diagnostics.iter().enumerate().map(|(index, entry)| {
            let diagnostic = &entry.diagnostic;
            let start = diagnostic.range.start;
            let (label, color) = match diagnostic.severity {
                Severity::Error => ("Error", cx.theme().red),
                Severity::Warning => ("Warning", cx.theme().yellow),
                Severity::Info => ("Info", cx.theme().muted_foreground),
                Severity::Hint => ("Hint", cx.theme().muted_foreground),
            };
            let hover = cx.theme().secondary;
            div()
                .id(("problem", index))
                .cursor_pointer()
                .px_3()
                .py_2()
                .when(self.hovered_problem == Some(index), |row| {
                    row.bg(color.opacity(0.14)).border_l_2().border_color(color)
                })
                .hover(move |style| style.bg(hover))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.preview_problem(Some(index), cx);
                    } else if this.preview_row == Some(index) {
                        this.preview_problem(None, cx);
                    }
                }))
                .child(div().text_xs().text_color(color).child(format!(
                    "{label} · Ln {}, Col {}",
                    start.line + 1,
                    start.character + 1
                )))
                .child(diagnostic.message.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(start, window, cx);
                        editor.focus(window, cx);
                    });
                }))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .max_h(relative(0.4))
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().flex_shrink_0().p_2().child("Problems"))
                .child(
                    div()
                        .id("problems")
                        .track_scroll(&self.problems_scroll)
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows),
                ),
        )
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let path = self.document.path.clone();
        let text = self.editor.read(cx).text().clone();
        self.diagnostics_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(180)).await;
            // Spawn from the UI thread: macOS dispatch workers mask SIGCHLD,
            // which can leave uvx waiting forever after Ruff exits.
            let source = text.to_string();
            let lint = smol::future::race(ruff::check(path.as_deref(), &source), async {
                smol::Timer::after(Duration::from_secs(10)).await;
                anyhow::bail!("Ruff timed out")
            });
            let report = async {
                let client = client
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Invalid project path"))?;
                client
                    .request::<Report>("textDocument/diagnostic", text.clone(), None)
                    .await
            };
            let (report, lint) = smol::future::zip(report, lint).await;
            let _ = this.update(cx, |this, cx| {
                if this.editor.read(cx).text() != &text {
                    return;
                }
                let mut status = Vec::new();
                let mut fallback = |name, err: anyhow::Error| {
                    eprintln!("{name}: {err:#}");
                    status.push(format!("{name} unavailable"));
                    Vec::new()
                };
                let items = ruff::merge(
                    report
                        .map(|r| r.items)
                        .unwrap_or_else(|err| fallback("Zuban", err)),
                    lint.unwrap_or_else(|err| fallback("Ruff", err)),
                );
                let count = |severity| {
                    items
                        .iter()
                        .filter(|d| d.severity == Some(severity))
                        .count()
                };
                status.push(format!(
                    "Errors: {}   Warnings: {}",
                    count(DiagnosticSeverity::ERROR),
                    count(DiagnosticSeverity::WARNING)
                ));
                this.status = status.join(" · ");
                this.editor.update(cx, |editor, cx| {
                    if let Some(set) = editor.diagnostics_mut() {
                        set.reset(&text);
                        set.extend(items);
                        cx.notify();
                    }
                });
                if this.preview_row.is_some() {
                    this.preview_problem(this.preview_row, cx);
                }
                cx.notify();
            });
        });
    }

    fn signature_popup(&self) -> impl IntoElement {
        let editor = self.editor.clone();
        let docs = self.signature.documentation.clone();
        let signature = gpui::StyledText::new(self.signature.label.clone()).with_highlights(
            self.signature.active.clone().map(|range| {
                (
                    range,
                    gpui::HighlightStyle {
                        font_weight: Some(gpui::FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            }),
        );
        // Resolve the caret after the editor lays out this frame, including scroll changes.
        gpui::deferred(
            gpui::canvas(
                move |_, window, cx| {
                    let editor = editor.read(cx);
                    if !editor.focus_handle(cx).is_focused(window)
                        || editor.completion_menu_state().open
                    {
                        return None;
                    }
                    let geometry = editor.prepaint_caret_geometry()?;
                    let room = geometry.input_bounds();
                    let caret = geometry.cursor_bounds().origin;
                    let top = caret.y + geometry.scroll_offset().y;
                    let below = top + geometry.line_height() + px(4.);
                    if !room.contains(&gpui::point(caret.x, top + geometry.line_height() / 2.)) {
                        return None;
                    }
                    let mut popup = div()
                        .id("signature-help")
                        .occlude()
                        .popover_style(cx)
                        .text_sm()
                        .px_2()
                        .py_1()
                        .max_w(room.size.width.min(px(480.)))
                        .max_h((room.size.height / 2.).min(px(240.)))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(signature),
                        )
                        .children(docs.map(|docs| {
                            div()
                                .mt_1()
                                .pt_1()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(docs)
                        }))
                        .into_any_element();
                    let size = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let x = (caret.x - px(4.))
                        .min(room.right() - size.width)
                        .max(room.left());
                    let y = if below + size.height > room.bottom()
                        && top - room.top() > room.bottom() - below
                    {
                        top - size.height - px(4.)
                    } else {
                        below
                    };
                    popup.prepaint_at(gpui::point(x, y), window, cx);
                    Some(popup)
                },
                |_, popup, window, cx| {
                    if let Some(mut popup) = popup {
                        popup.paint(window, cx);
                    }
                },
            )
            .absolute(),
        )
    }

    fn signature_help(&mut self, client: &Zuban, cx: &mut Context<Self>) {
        let client = client.clone();
        let editor = self.editor.read(cx);
        let text = editor.text().clone();
        let cursor = editor.cursor();
        self.signature_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(90)).await;
            let signature = Signature::for_call(&client, text, cursor)
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.signature != signature {
                    this.signature = signature;
                    cx.notify();
                }
            });
        });
    }
}

// Expand the deletion before GPUI handles Backspace so it remains one undoable edit.
fn select_soft_indent(editor: &mut EditorState, cx: &mut Context<EditorState>) {
    let tab = editor.indent_tab_size();
    if tab.hard_tabs
        || tab.tab_size < 2
        || !editor.selected_range().is_empty()
        || editor.selections().len() != 1
    {
        return;
    }
    let cursor = editor.cursor();
    let text = editor.text();
    let start = cursor - text.offset_to_point(cursor).column;
    let mut spaces = 0;
    for ch in text.slice(start..cursor).chars() {
        match ch {
            ' ' => spaces += 1,
            '\t' => spaces = 0,
            _ => return,
        }
    }
    if spaces > 1 {
        let count = (spaces - 1) % tab.tab_size + 1;
        editor.set_selected_range(cursor - count..cursor, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(Self::save))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                this.signature_task = Task::ready(());
                this.signature = Signature::default();
                cx.notify();
            }))
            .capture_action(cx.listener(|this, _: &Backspace, _, cx| {
                this.editor.update(cx, select_soft_indent);
            }))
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
                            .child(Editor::new(&self.editor).h(relative(1.)).appearance(false))
                            .child(self.problem_tracker(cx))
                            .children(
                                (!self.signature.label.is_empty()).then(|| self.signature_popup()),
                            ),
                    )
                    .child(self.output_pane(cx)),
            )
            .child(
                div().flex_shrink_0().px_2().py_1().text_sm().child(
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
fn hover_tracks_both_halves_of_a_single_character(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("abc x");
    let editor = view.read_with(cx, |workspace, _| workspace.editor.clone());
    let draw = |cx: &mut gpui::VisualTestContext, starts: &[u32]| {
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let text = editor.text().clone();
                let set = editor.diagnostics_mut().unwrap();
                set.reset(&text);
                for &col in starts {
                    set.push(Diagnostic {
                        range: lsp_types::Range::new(
                            lsp_types::Position::new(0, col),
                            lsp_types::Position::new(0, col + 1),
                        ),
                        severity: Some(DiagnosticSeverity::ERROR),
                        message: "Unknown name".into(),
                        ..Default::default()
                    });
                }
                cx.notify();
            });
            view.update(cx, |_, cx| cx.notify());
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    };
    draw(cx, &[4]);
    let bounds = editor.read_with(cx, |editor, _| editor.range_to_bounds(&(4..5)).unwrap());
    let hovered = |view: &Workspace, _: &App| view.hovered_problem;
    for x in [bounds.left() + px(1.), bounds.right() - px(1.)] {
        cx.simulate_mouse_move(gpui::point(x, bounds.center().y), None, Default::default());
        assert_eq!(view.read_with(cx, hovered), Some(0));
    }
    draw(cx, &[0, 4]);
    assert_eq!(view.read_with(cx, hovered), Some(1));
    let highlights = |view: &Workspace, cx: &App| view.problem_highlight.get_ranges(cx);
    for (index, range) in [(0, 0..1), (1, 4..5)] {
        let row = view.read_with(cx, |view, _| {
            view.problems_scroll.bounds_for_item(index).unwrap()
        });
        cx.simulate_mouse_move(row.center(), None, Default::default());
        assert_eq!(view.read_with(cx, highlights), vec![range]);
    }
    cx.simulate_mouse_move(
        gpui::point(bounds.right() + px(4.), bounds.center().y),
        None,
        Default::default(),
    );
    assert_eq!(view.read_with(cx, hovered), None);
    assert!(view.read_with(cx, highlights).is_empty());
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
    cx.simulate_keystrokes("backspace");
    assert_eq!(editor.read_with(cx, |e, _| e.text().len()), value.len() - 1);
    cx.simulate_keystrokes("enter tab tab backspace");
    let indent = editor.read_with(cx, |e, _| e.indent_tab_size().tab_size);
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().split('\n').next_back().unwrap().len()),
        indent
    );
    cx.simulate_keystrokes("backspace");
    assert!(editor.read_with(cx, |e, _| e.value().ends_with('\n')));
}

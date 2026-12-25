//! Window state, editor subscriptions and top-level layout.
mod files;
mod output;
mod problems;
mod signature_popup;
#[cfg(test)]
mod tests;

use crate::{
    document::Document,
    editor::select_soft_indent,
    language::{IdentifierHover, Signature, Zuban},
};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Render, ScrollHandle, SharedString, Styled, Task, Window, div, relative,
};
use gpui_component::input::{
    Backspace, Editor, EditorState, Enter, Escape, GoToDefinition, IndentInline, InputEvent,
    RangeDecorationCollection, ShowCompletions,
};
use std::rc::Rc;

gpui::actions!(pyde, [Save]);

pub(crate) struct Workspace {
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
            lsp.hover_provider = Some(Rc::new(IdentifierHover {
                client: client.as_ref().clone(),
                editor: cx.weak_entity(),
            }));
            lsp.definition_provider = Some(client.clone());
        });
        self.client = Some(client);
        self.check(cx);
    }

    pub(crate) fn new(document: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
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

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("ctrl-space", ShowCompletions, Some("Input")),
        KeyBinding::new("f12", GoToDefinition, Some("Input")),
    ]);
}

use super::{Cell, Notebook};
use gpui::{App, Context, Focusable, InteractiveElement, KeyBinding, Window};
use serde_json::Value;

impl Cell {
    pub(super) fn edited(
        &mut self,
        event: &gpui_component::input::InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Notebook>,
    ) {
        if let [(edit, text)] = event.edits() {
            let editor = self.editor.read(cx);
            if edit.start_byte == edit.old_end_byte
                && edit.new_end_byte == edit.start_byte + 2
                && editor.cursor() == edit.start_byte + 1
                && editor.text() == text
                && text.slice(edit.start_byte..edit.new_end_byte) == "()"
                && let Some(receiver) = crate::language::method_receiver(text, edit.start_byte)
            {
                self.snippet = None;
                self.method_name.set(None);
                self.editor
                    .update(cx, |e, cx| e.insert(receiver, window, cx));
                return;
            }
            if let Some((session, method)) =
                super::super::snippets::accepted_snippet(editor, edit, text)
            {
                self.method_name
                    .set(method.then(|| session.selections()[0].start));
                self.snippet = Some(session);
                self.select_stop(cx);
                if method {
                    self.editor
                        .update(cx, |e, cx| e.show_completions(window, cx));
                }
                return;
            }
        }
        if let Some(session) = &mut self.snippet
            && (event.edits().len() != session.selections().len()
                || !event.edits().iter().all(|(edit, _)| {
                    session.edit(edit.start_byte..edit.old_end_byte, edit.new_end_byte)
                }))
        {
            self.snippet = None;
            self.method_name.set(None);
        }
    }

    fn select_stop(&mut self, cx: &mut Context<Notebook>) {
        let Some(session) = &self.snippet else { return };
        self.editor.update(cx, |e, cx| {
            e.dismiss_completion_overlay(cx);
            e.set_selections(
                session
                    .selections()
                    .iter()
                    .cloned()
                    .map(|range| (range, self.method_name.get().is_some()))
                    .collect(),
                cx,
            );
        });
        if session.finished() {
            self.snippet = None;
        }
    }

    pub(super) fn navigate(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Notebook>,
    ) {
        let editor = self.editor.read(cx);
        if let Some(session) = &self.snippet {
            let selections = editor.selections();
            if selections.len() != session.selections().len()
                || !selections.iter().all(|(range, _)| session.contains(range))
            {
                self.snippet = None;
                self.method_name.set(None);
            }
        }
        if !backwards
            && editor.completion_menu_state().open
            && (self.method_name.get().is_some() || self.snippet.is_none())
        {
            // The cell's native menu owns the selected item, including any
            // arrow-key navigation. Accept it through the same path as Enter.
            cx.stop_propagation();
            let focus = self.editor.focus_handle(cx);
            window.defer(cx, move |window, cx| {
                if focus.is_focused(window) {
                    focus.dispatch_action(
                        &gpui_component::input::Enter {
                            secondary: false,
                            shift: false,
                        },
                        window,
                        cx,
                    );
                }
            });
            return;
        }
        let Some(session) = &mut self.snippet else {
            return;
        };
        self.method_name.set(None);
        cx.stop_propagation();
        session.navigate(backwards);
        self.select_stop(cx);
    }
}

gpui::actions!(
    pyde,
    [
        RunCell,
        RunCellAndAdvance,
        RunCellAndInsert,
        InsertCellAbove,
        InsertCellBelow,
        DeleteCell,
        MarkdownCell,
        CodeCell,
        EditCell,
        PreviousCell,
        NextCell,
        CellCommandMode
    ]
);

pub(in crate::workspace) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            "ctrl-enter",
            RunCell,
            Some("NotebookCommand || Notebook > Input"),
        ),
        KeyBinding::new(
            "shift-enter",
            RunCellAndAdvance,
            Some("NotebookCommand || Notebook > Input"),
        ),
        KeyBinding::new(
            "alt-enter",
            RunCellAndInsert,
            Some("NotebookCommand || Notebook > Input"),
        ),
        KeyBinding::new("escape", CellCommandMode, Some("Notebook > Input")),
        KeyBinding::new("enter", EditCell, Some("NotebookCommand")),
        KeyBinding::new("a", InsertCellAbove, Some("NotebookCommand")),
        KeyBinding::new("b", InsertCellBelow, Some("NotebookCommand")),
        KeyBinding::new("d d", DeleteCell, Some("NotebookCommand")),
        KeyBinding::new("m", MarkdownCell, Some("NotebookCommand")),
        KeyBinding::new("y", CodeCell, Some("NotebookCommand")),
        KeyBinding::new("up", PreviousCell, Some("NotebookCommand")),
        KeyBinding::new("down", NextCell, Some("NotebookCommand")),
    ]);
}

#[derive(Clone, Copy)]
pub(super) enum After {
    Stay,
    Next,
    Insert,
}

impl Notebook {
    pub(super) fn select(
        &mut self,
        index: usize,
        editing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active = index.min(self.cells.len().saturating_sub(1));
        self.editing = editing && !self.cells.is_empty();
        if self.editing {
            self.cells[self.active].rendered = false;
        }
        self.focus_active(window, cx);
        self.scroll.scroll_to_item(self.active);
        cx.notify();
    }

    pub(super) fn insert(
        &mut self,
        index: usize,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = index.min(self.cells.len());
        let cell = Cell::new(self.format.cell(kind), self.completions.clone(), window, cx);
        self.cells.insert(index, cell);
        self.structure_changed(cx);
        self.select(index, true, window, cx);
    }

    pub(super) fn delete(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.cells.get(index) else {
            return;
        };
        if Some(cell.id()) == self.running {
            return;
        }
        self.queue.retain(|id| *id != cell.id());
        self.cells.remove(index);
        self.structure_changed(cx);
        self.select(index, false, window, cx);
    }

    pub(super) fn convert(
        &mut self,
        index: usize,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cell) = self.cells.get_mut(index) else {
            return;
        };
        if cell.data["cell_type"] == kind || self.running == Some(cell.id()) {
            return;
        }
        cell.data["cell_type"] = Value::from(kind);
        cell.snippet = None;
        cell.method_name.set(None);
        cell.rendered = false;
        if kind == "code" {
            cell.clear();
        } else {
            let data = cell.data.as_object_mut().unwrap();
            data.remove("outputs");
            data.remove("execution_count");
            cell.outputs.clear();
            cell.display_ids.clear();
        }
        cell.configure(self.completions.clone(), cx);
        self.structure_changed(cx);
        self.modified = true;
        self.select(index, false, window, cx);
    }

    pub(super) fn run_cell(
        &mut self,
        index: usize,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cell) = self.cells.get_mut(index) else {
            return;
        };
        let editing = self.editing && cell.code();
        cell.rendered = cell.data["cell_type"] == "markdown";
        self.enqueue(index, window, cx);
        match after {
            After::Stay => self.select(index, editing, window, cx),
            After::Next if index + 1 < self.cells.len() => {
                self.select(index + 1, false, window, cx)
            }
            _ => self.insert(index + 1, "code", window, cx),
        }
    }

    pub(super) fn actions(&self, root: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        root.key_context("Notebook")
            .capture_action(cx.listener(|s, _: &RunCell, w, cx| {
                cx.stop_propagation();
                s.run_cell(s.active, After::Stay, w, cx)
            }))
            .capture_action(cx.listener(|s, _: &RunCellAndAdvance, w, cx| {
                cx.stop_propagation();
                s.run_cell(s.active, After::Next, w, cx)
            }))
            .capture_action(cx.listener(|s, _: &RunCellAndInsert, w, cx| {
                cx.stop_propagation();
                s.run_cell(s.active, After::Insert, w, cx)
            }))
            .capture_action(cx.listener(|s, _: &CellCommandMode, w, cx| {
                cx.stop_propagation();
                if let Some(cell) = s.cells.get_mut(s.active) {
                    let state = cell.editor.read(cx);
                    if state.completion_menu_state().open || state.code_action_menu_state().open {
                        cell.editor.update(cx, |e, cx| {
                            e.dismiss_completion_overlay(cx);
                            e.dismiss_code_action_overlay(cx);
                        });
                        return;
                    }
                    cell.snippet = None;
                    cell.method_name.set(None);
                }
                s.select(s.active, false, w, cx)
            }))
    }

    pub(super) fn command_actions(&self, root: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        root.key_context("NotebookCommand")
            .on_action(cx.listener(|s, _: &EditCell, w, cx| s.select(s.active, true, w, cx)))
            .on_action(
                cx.listener(|s, _: &InsertCellAbove, w, cx| s.insert(s.active, "code", w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &InsertCellBelow, w, cx| s.insert(s.active + 1, "code", w, cx)),
            )
            .on_action(cx.listener(|s, _: &DeleteCell, w, cx| s.delete(s.active, w, cx)))
            .on_action(
                cx.listener(|s, _: &MarkdownCell, w, cx| s.convert(s.active, "markdown", w, cx)),
            )
            .on_action(cx.listener(|s, _: &CodeCell, w, cx| s.convert(s.active, "code", w, cx)))
            .on_action(cx.listener(|s, _: &PreviousCell, w, cx| {
                s.select(s.active.saturating_sub(1), false, w, cx)
            }))
            .on_action(cx.listener(|s, _: &NextCell, w, cx| s.select(s.active + 1, false, w, cx)))
    }
}

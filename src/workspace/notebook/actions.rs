use super::{Cell, Notebook};
use gpui::{App, Context, Focusable, InteractiveElement, KeyBinding, Window};
use serde_json::Value;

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
            if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            gpui_component::input::Search,
            Some("Notebook"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-f"
            } else {
                "ctrl-h"
            },
            gpui_component::input::Replace,
            Some("Notebook"),
        ),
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
        self.select_in_place(index, editing, window, cx);
        self.reveal(self.active);
    }

    pub(super) fn select_in_place(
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
        cx.notify();
    }

    fn insert_code(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.insert(index, "code", window, cx);
        self.select(index, true, window, cx);
    }

    fn structure_changed_in_place(&mut self, top: gpui::ListOffset, cx: &mut Context<Self>) {
        self.structure_changed(cx);
        // Splicing the first visible row can shift the list anchor, and
        // refreshing an open search can reveal a match elsewhere.
        self.scroll.scroll_to(top);
    }

    pub(super) fn insert_in_place(
        &mut self,
        index: usize,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.insert(index, kind, window, cx);
        self.inserted_in_place = Some(index);
        self.select_in_place(index, true, window, cx);
    }

    fn insert(
        &mut self,
        index: usize,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let index = index.min(self.cells.len());
        let cell = Cell::new(self.format.cell(kind), &self.scroll, window, cx);
        let top = self.scroll.logical_scroll_top();
        self.scroll
            .splice_focusable(index..index, [Some(cell.editor.focus_handle(cx))]);
        self.cells.insert(index, cell);
        self.structure_changed_in_place(top, cx);
        index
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
        let mut top = self.scroll.logical_scroll_top();
        self.scroll.splice(index..index + 1, 0);
        if index < top.item_ix {
            // The deleted cell was above the viewport. Keep the same cell at the top.
            top.item_ix -= 1;
        }
        self.structure_changed_in_place(top, cx);
        self.select_in_place(index, false, window, cx);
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
        cell.rendered = false;
        if kind == "code" {
            cell.clear();
        } else {
            let data = cell.data.as_object_mut().unwrap();
            data.remove("outputs");
            data.remove("execution_count");
            cell.outputs = None;
            cell.display_ids.clear();
        }
        cell.configure(&self.scroll, window, cx);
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
            _ => self.insert_code(index + 1, window, cx),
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
                if let Some(controls) = s.cells.get(s.active).and_then(|c| c.controls.as_ref())
                    && controls.update(cx, super::super::PythonEditor::escape)
                {
                    return;
                }
                s.select_in_place(s.active, false, w, cx)
            }))
    }

    pub(super) fn command_actions(&self, root: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        root.key_context("NotebookCommand")
            .on_action(cx.listener(|s, _: &EditCell, w, cx| s.select(s.active, true, w, cx)))
            .on_action(cx.listener(|s, _: &InsertCellAbove, w, cx| s.insert_code(s.active, w, cx)))
            .on_action(
                cx.listener(|s, _: &InsertCellBelow, w, cx| s.insert_code(s.active + 1, w, cx)),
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

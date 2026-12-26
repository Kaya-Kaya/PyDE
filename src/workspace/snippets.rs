use super::Workspace;
use crate::snippets::Session;
use gpui::{Context, Entity};
use gpui_component::input::{EditorState, InputEdit, InputEditsEvent, Rope, RopeExt};
use lsp_types::CompletionTextEdit;

// GPUI applies the plain text edit for both keyboard and mouse acceptance. Match
// that edit to the menu item so selecting a placeholder adds no undo entry.
fn accepted_snippet(editor: &EditorState, edit: &InputEdit, text: &Rope) -> Option<Session> {
    let inserted = text.slice(edit.start_byte..edit.new_end_byte);
    let menu = editor.completion_menu_state();
    if menu.open || editor.cursor() != edit.new_end_byte {
        return None;
    }
    menu.items.iter().find_map(|item| {
        let stops = item.data.as_ref()?.get("pydeStops")?;
        let CompletionTextEdit::Edit(change) = item.text_edit.as_ref()? else {
            return None;
        };
        if inserted.len() != change.new_text.len()
            || inserted != change.new_text.as_str()
            || text.offset_to_position(edit.start_byte) != change.range.start
        {
            return None;
        }
        Session::new(serde_json::from_value(stops.clone()).ok()?, edit.start_byte)
    })
}

impl Workspace {
    pub(super) fn track_snippets(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        cx.subscribe(editor, |this, editor, event: &InputEditsEvent, cx| {
            let [(edit, text)] = event.edits() else {
                this.snippet = None;
                return;
            };
            if let Some(session) = accepted_snippet(editor.read(cx), edit, text) {
                this.snippet = Some(session);
                this.select_stop(cx);
            } else if let Some(session) = &mut this.snippet
                && !session.edit(edit.start_byte..edit.old_end_byte, edit.new_end_byte)
            {
                this.snippet = None;
            }
        })
        .detach();
    }

    fn select_stop(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.snippet else { return };
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(session.selection(), cx)
        });
        if session.finished() {
            self.snippet = None;
        }
    }

    pub(super) fn navigate_snippet(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let Some(session) = &mut self.snippet else {
            return;
        };
        let editor = self.editor.read(cx);
        if !session.contains(&editor.selected_range()) || editor.selections().len() != 1 {
            self.snippet = None;
            return;
        }
        cx.stop_propagation();
        session.navigate(backwards);
        self.select_stop(cx);
    }
}

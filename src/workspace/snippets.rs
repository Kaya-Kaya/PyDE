use super::Workspace;
use crate::snippets::Session;
use gpui::{Context, Entity, Window};
use gpui_component::input::{EditorState, InputEdit, InputEditsEvent, Rope, RopeExt};
use lsp_types::CompletionTextEdit;

// GPUI applies the plain text edit for both keyboard and mouse acceptance. Match
// that edit to the menu item so selecting a placeholder adds no undo entry.
pub(super) fn accepted_snippet(
    editor: &EditorState,
    edit: &InputEdit,
    text: &Rope,
) -> Option<(Session, bool)> {
    let inserted = text.slice(edit.start_byte..edit.new_end_byte);
    let menu = editor.completion_menu_state();
    if menu.open || editor.cursor() != edit.new_end_byte {
        return None;
    }
    menu.items.iter().find_map(|item| {
        let data = item.data.as_ref()?;
        let stops = data.get("pydeStops")?;
        let CompletionTextEdit::Edit(change) = item.text_edit.as_ref()? else {
            return None;
        };
        if inserted.len() != change.new_text.len()
            || inserted != change.new_text.as_str()
            || text.offset_to_position(edit.start_byte) != change.range.start
        {
            return None;
        }
        let session = Session::new(serde_json::from_value(stops.clone()).ok()?, edit.start_byte)?;
        Some((session, data["methodName"] == true))
    })
}

impl Workspace {
    pub(super) fn track_snippets(
        editor: &Entity<EditorState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            editor,
            window,
            |this, editor, event: &InputEditsEvent, window, cx| {
                if !this.document.is_python() {
                    return;
                }
                if let [(edit, text)] = event.edits() {
                    // GPUI inserts the matching pair and leaves the caret between it.
                    // Only fill that fresh pair, never pasted definitions or existing arguments.
                    if edit.start_byte == edit.old_end_byte
                        && edit.new_end_byte == edit.start_byte + 2
                        && text.slice(edit.start_byte..edit.new_end_byte) == "()"
                        && editor.read(cx).cursor() == edit.start_byte + 1
                        && editor.read(cx).text() == text
                        && let Some(receiver) =
                            crate::language::method_receiver(text, edit.start_byte)
                    {
                        this.snippet = None;
                        this.method_name.set(None);
                        editor.update(cx, |editor, cx| editor.insert(receiver, window, cx));
                        return;
                    }
                    if let Some((session, method)) = accepted_snippet(editor.read(cx), edit, text) {
                        this.method_name
                            .set(method.then(|| session.selections()[0].start));
                        this.snippet = Some(session);
                        this.select_stop(cx);
                        if method {
                            editor.update(cx, |e, cx| e.show_completions(window, cx));
                        }
                        return;
                    }
                }
                // GPUI applies linked selections in descending byte order, in
                // one undo transaction. Track each edit against its snapshot.
                if let Some(session) = &mut this.snippet
                    && (event.edits().len() != session.selections().len()
                        || !event.edits().iter().all(|(edit, _)| {
                            session.edit(edit.start_byte..edit.old_end_byte, edit.new_end_byte)
                        }))
                {
                    this.snippet = None;
                    this.method_name.set(None);
                }
            },
        )
        .detach();
    }

    fn select_stop(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.snippet else { return };
        self.completion = None;
        self.editor.update(cx, |editor, cx| {
            editor.dismiss_completion_overlay(cx);
            editor.set_selections(
                session
                    .selections()
                    .iter()
                    .cloned()
                    // Query from the start, so the placeholder `name` isn't a filter.
                    .map(|range| (range, self.method_name.get().is_some()))
                    .collect(),
                cx,
            )
        });
        if session.finished() {
            self.snippet = None;
        }
    }

    pub(super) fn navigate_snippet(&mut self, backwards: bool, cx: &mut Context<Self>) -> bool {
        let Some(session) = &mut self.snippet else {
            return false;
        };
        self.method_name.set(None);
        let editor = self.editor.read(cx);
        let selections = editor.selections();
        if selections.len() != session.selections().len()
            || !selections.iter().all(|(range, _)| session.contains(range))
        {
            self.snippet = None;
            return false;
        }
        cx.stop_propagation();
        session.navigate(backwards);
        self.select_stop(cx);
        true
    }
}

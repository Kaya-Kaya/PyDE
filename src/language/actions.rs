//! Resolve quick fixes once per diagnostic snapshot. The menu and gutter use
//! the same results; moving the cursor never starts another language request.
use super::Ty;
use anyhow::Result;
use gpui::{App, Entity, SharedString, Task, Window};
use gpui_component::input::{CodeActionProvider, EditorState, Rope, RopeExt};
use lsp_types::{CodeAction, Diagnostic, Position, Range, TextEdit};
use serde_json::json;

#[derive(Debug, PartialEq)]
pub(crate) struct Fix {
    pub(super) range: Range,
    pub(super) title: String,
    pub(super) edits: Vec<TextEdit>,
    pub(super) preferred: bool,
}

pub(super) async fn ty_fixes(
    client: &Ty,
    text: &Rope,
    diagnostics: &[Diagnostic],
) -> Result<Vec<Fix>> {
    if diagnostics.is_empty() {
        return Ok(vec![]);
    }
    let params = json!({
        "range": Range::new(Position::default(), text.offset_to_position(text.len())),
        "context": {"diagnostics": diagnostics, "only": ["quickfix"]}
    });
    let response: Option<Vec<CodeAction>> = client
        .send_request("textDocument/codeAction", text.clone(), None, params)
        .await?;
    Ok(response
        .unwrap_or_default()
        .into_iter()
        .filter_map(|action| {
            if action.disabled.is_some() || action.command.is_some() {
                return None;
            }
            let edit = action.edit?;
            let changes = edit.changes?;
            if edit.document_changes.is_some() || changes.len() != 1 {
                return None;
            }
            let (uri, edits) = changes.into_iter().next()?;
            if uri.as_str() != client.uri {
                return None;
            }
            let range = action
                .diagnostics
                .as_ref()
                .and_then(|d| d.first())
                .map(|d| d.range)
                .or_else(|| edits.first().map(|e| e.range))?;
            Some(Fix {
                range,
                title: action.title,
                edits,
                preferred: action.is_preferred.unwrap_or(false),
            })
        })
        .collect())
}

// GPUI applies each LSP edit independently. Coalesce a compound fix into one
// replacement so offsets refer to the original buffer and Undo is atomic.
fn replacement(text: &Rope, edits: &[TextEdit]) -> Option<(std::ops::Range<usize>, String)> {
    let offset = |p: Position| {
        if p.line as usize >= text.lines_len() {
            return None;
        }
        let i = text.position_to_offset(&p);
        (text.offset_to_position(i) == p).then_some(i)
    };
    let start = offset(edits.first()?.range.start)?;
    let mut end = start;
    let mut result = String::new();
    for edit in edits {
        let from = offset(edit.range.start)?;
        let to = offset(edit.range.end)?;
        if from < end || to < from {
            return None;
        }
        result.push_str(&text.slice(end..from).to_string());
        result.push_str(&edit.new_text);
        end = to;
    }
    Some((start..end, result))
}

#[derive(Default)]
pub(crate) struct Actions {
    text: Rope,
    fixes: Vec<Fix>,
    revision: u64,
}

impl Actions {
    pub(crate) fn same_actions(&self, other: &Self) -> bool {
        self.fixes == other.fixes && (self.fixes.is_empty() || self.text == other.text)
    }

    #[cfg(test)]
    pub(crate) fn with_test_fix(text: Rope) -> Self {
        let range = Range::new(Position::new(0, 0), Position::new(0, 9));
        Self::default().refreshed(
            text,
            vec![Fix {
                range,
                title: "Remove unused import: `os`".into(),
                edits: vec![TextEdit::new(
                    Range::new(range.start, Position::new(1, 0)),
                    String::new(),
                )],
                preferred: true,
            }],
        )
    }
    pub(crate) fn refreshed(&self, text: Rope, mut fixes: Vec<Fix>) -> Self {
        // Keep preferred fixes first, with more descriptive titles first on ties.
        fixes.sort_by_key(|fix| (!fix.preferred, std::cmp::Reverse(fix.title.chars().count())));
        for fix in &mut fixes {
            fix.edits.sort_by_key(|edit| edit.range.start);
        }
        Self {
            text,
            fixes,
            revision: self.revision + 1,
        }
    }

    fn matching(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = (usize, &Fix)> {
        let first = self.text.offset_to_position(range.start).line;
        let end = self.text.offset_to_position(range.end);
        let last = end.line - u32::from(end.character == 0 && end.line > first);
        self.fixes
            .iter()
            .enumerate()
            .filter(move |(_, fix)| fix.range.start.line <= last && fix.range.end.line >= first)
    }

    pub(crate) fn available(&self, editor: &EditorState) -> bool {
        editor.is_editable()
            && editor.text() == &self.text
            && self.matching(editor.selected_range()).next().is_some()
    }
}

impl CodeActionProvider for Actions {
    fn id(&self) -> SharedString {
        "python".into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let editor = state.read(cx);
        if !editor.is_editable() || editor.text() != &self.text {
            return Task::ready(Ok(vec![]));
        }
        Task::ready(Ok(self
            .matching(range)
            .map(|(i, fix)| CodeAction {
                title: fix.title.clone(),
                data: Some(json!([self.revision, i])),
                ..Default::default()
            })
            .collect()))
    }

    fn perform_code_action(
        &self,
        state: Entity<EditorState>,
        action: CodeAction,
        _: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let Some((revision, index)) = action
            .data
            .and_then(|data| serde_json::from_value::<(u64, usize)>(data).ok())
        else {
            return Task::ready(Ok(()));
        };
        let Some(fix) = self.fixes.get(index).filter(|_| revision == self.revision) else {
            return Task::ready(Ok(()));
        };
        // GPUI calls the provider while the editor is already mutably borrowed.
        let snapshot = self.text.clone();
        let edits = fix.edits.clone();
        window.defer(cx, move |window, cx| {
            state.update(cx, |editor, cx| {
                if !editor.is_editable() || editor.text() != &snapshot {
                    return;
                }
                let Some((range, value)) = replacement(&snapshot, &edits) else {
                    return;
                };
                let old = editor.cursor();
                let cursor = if old <= range.start {
                    old
                } else if old < range.end {
                    range.start
                } else {
                    old - range.len() + value.len()
                };
                editor.set_selected_range(range, cx);
                editor.replace(value, window, cx);
                editor.set_selected_range(cursor..cursor, cx);
            })
        });
        Task::ready(Ok(()))
    }
}

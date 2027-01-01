//! Text editing commands and pointer hit testing.
use gpui::{Context, Window};
use gpui_component::input::{EditorState, InputHitArea, Rope, RopeExt};
use std::{collections::BTreeSet, ops::Range};

mod emphasis;
pub(crate) use emphasis::toggle_emphasis;

fn selected_rows(text: &Rope, selections: &[(Range<usize>, bool)]) -> BTreeSet<usize> {
    let mut rows = BTreeSet::new();
    for (range, _) in selections {
        let first = text.offset_to_point(range.start).row;
        let end = text.offset_to_point(range.end);
        // A selection ending at column zero excludes that line.
        let last = end.row - usize::from(end.column == 0 && end.row > first);
        rows.extend(first..=last);
    }
    rows
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Direction {
    Up,
    Down,
}

pub(crate) fn move_lines(
    editor: &mut EditorState,
    direction: Direction,
    breakpoints: &mut [usize],
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if !editor.is_editable() {
        return;
    }
    let text = editor.text();
    let mut selections = editor.selections();
    let rows = selected_rows(text, &selections);
    let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
        return;
    };
    // A final newline terminates the last line; don't swap it into the buffer.
    let line_count =
        text.lines_len() - usize::from(text.slice_line(text.lines_len() - 1).len() == 0);
    if last >= line_count {
        return;
    }
    let (top, bottom) = match direction {
        Direction::Up if first > 0 => (first - 1, last),
        Direction::Down if last + 1 < line_count => (first, last + 1),
        _ => return,
    };

    // Swap in movement order so adjacent selected lines stay together.
    let mut order: Vec<_> = (top..=bottom).collect();
    match direction {
        Direction::Up => {
            for &row in &rows {
                order.swap(row - top, row - top - 1);
            }
        }
        Direction::Down => {
            for &row in rows.iter().rev() {
                order.swap(row - top, row - top + 1);
            }
        }
    }
    let start = text.line_start_offset(top);
    let end = text.line_end_offset(bottom);
    let mut replacement = String::with_capacity(end - start);
    let mut destinations = vec![(0, 0); order.len()];
    for (index, row) in order.into_iter().enumerate() {
        if index > 0 {
            replacement.push('\n');
        }
        destinations[row - top] = (top + index, start + replacement.len());
        replacement.push_str(&text.slice_line(row).to_string());
    }
    for (range, _) in &mut selections {
        let row = text.offset_to_point(range.start).row;
        let old = text.line_start_offset(row);
        let new = destinations[row - top].1;
        *range = new + (range.start - old)..(new + (range.end - old)).min(text.len());
    }
    for line in breakpoints {
        let row = *line - 1;
        if (top..=bottom).contains(&row) {
            *line = destinations[row - top].0 + 1;
        }
    }
    let range = lsp_types::Range::new(text.offset_to_position(start), text.offset_to_position(end));
    editor.apply_lsp_edits(
        &vec![lsp_types::TextEdit::new(range, replacement)],
        window,
        cx,
    );
    editor.set_selections(selections, cx);
}

pub(crate) fn toggle_comment(
    editor: &mut EditorState,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if !editor.is_editable() {
        return;
    }
    let text = editor.text();
    let mut selections = editor.selections();
    let rows = selected_rows(text, &selections);

    let mut markers = Vec::new();
    let skip_blank = !editor.selected_range().is_empty();
    for row in rows {
        if skip_blank && text.slice_line(row).chars().all(char::is_whitespace) {
            continue;
        }
        let at = text.line_start_offset(row);
        let len = match text.char_at(at) {
            Some('#') => 1 + usize::from(text.char_at(at + 1) == Some(' ')),
            _ => 0,
        };
        markers.push((at, len));
    }
    let Some(&(start, _)) = markers.first() else {
        return;
    };
    let uncomment = markers.iter().all(|&(_, len)| len > 0);
    let mut replacement = String::new();
    let mut end = start;
    for &(at, len) in &markers {
        replacement.push_str(&text.slice(end..at).to_string());
        end = at;
        if uncomment {
            end += len;
        } else {
            replacement.push_str("# ");
        }
    }
    // Map the original byte offsets through the edits from right to left.
    for &(at, len) in markers.iter().rev() {
        for (range, _) in &mut selections {
            for offset in [&mut range.start, &mut range.end] {
                if *offset >= at {
                    if uncomment {
                        *offset -= len.min(*offset - at);
                    } else {
                        *offset += 2;
                    }
                }
            }
        }
    }
    let range = lsp_types::Range::new(text.offset_to_position(start), text.offset_to_position(end));
    editor.apply_lsp_edits(
        &vec![lsp_types::TextEdit::new(range, replacement)],
        window,
        cx,
    );
    editor.set_selections(selections, cx);
}

pub(crate) fn character_at(
    editor: &EditorState,
    position: gpui::Point<gpui::Pixels>,
) -> Option<usize> {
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

// GPUI starts a selection drag before handling a definition click. Capture
// the press first so pointer jitter can't extend the selection after a jump.
pub(crate) fn definition_click(
    editor: &gpui::Entity<EditorState>,
    event: &gpui::MouseDownEvent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if event.button != gpui::MouseButton::Left
        || !event.modifiers.secondary(cx)
        || event.modifiers.alt
        || event.modifiers.shift
        || editor.read(cx).lsp().definition_provider.is_none()
    {
        return;
    }
    let Some(offset) = character_at(editor.read(cx), event.position) else {
        return;
    };
    window.prevent_default();
    cx.stop_propagation();
    editor.update(cx, |state, cx| {
        state.focus(window, cx);
        state.set_selected_range(offset..offset, cx);
    });
    window.dispatch_action(Box::new(gpui_component::input::GoToDefinition), cx);
}

// GPUI normally copies the deeper of this line and the next. Splitting a
// header before its colon must not pull the body indentation up with it.
pub(crate) fn split_before_block(
    editor: &mut EditorState,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> bool {
    if !editor.is_editable()
        || editor.completion_menu_state().open
        || !editor.selected_range().is_empty()
        || editor.selections().len() != 1
    {
        return false;
    }
    let text = editor.text();
    let cursor = editor.cursor();
    let row = text.offset_to_point(cursor).row;
    let prefix = text.slice(text.line_start_offset(row)..cursor).to_string();
    let indent = &prefix[..prefix.len() - prefix.trim_start_matches([' ', '\t']).len()];
    if prefix.len() != indent.len() {
        if row + 1 >= text.lines_len() || prefix.trim_end().ends_with([':', '(', '[', '{', '\\']) {
            return false;
        }
        let next_indent = text
            .slice_line(row + 1)
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .count();
        if next_indent <= indent.len() {
            return false;
        }
    }
    editor.insert(format!("\n{indent}"), window, cx);
    true
}

// Expand the deletion before GPUI handles Backspace so it remains one undoable edit.
pub(crate) fn select_soft_indent(editor: &mut EditorState, cx: &mut Context<EditorState>) {
    let tab = editor.indent_tab_size();
    if !editor.selected_range().is_empty() || editor.selections().len() != 1 {
        return;
    }
    let cursor = editor.cursor();
    let text = editor.text();
    let row = text.offset_to_point(cursor).row;
    let start = text.line_start_offset(row);
    if cursor == start && row > 0 {
        // Joining onto a whitespace-only line must not prepend its spaces.
        let previous = text.line_start_offset(row - 1);
        if previous + 1 < cursor
            && text
                .slice_line(row - 1)
                .chars()
                .all(|c| matches!(c, ' ' | '\t'))
        {
            editor.set_selected_range(previous..cursor, cx);
        }
        return;
    }
    if tab.hard_tabs || tab.tab_size < 2 {
        return;
    }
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

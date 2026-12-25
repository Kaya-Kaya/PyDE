//! Text hit testing and indentation shared by the workspace and hover provider.
use gpui::Context;
use gpui_component::input::{EditorState, InputHitArea, RopeExt};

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

// Expand the deletion before GPUI handles Backspace so it remains one undoable edit.
pub(crate) fn select_soft_indent(editor: &mut EditorState, cx: &mut Context<EditorState>) {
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

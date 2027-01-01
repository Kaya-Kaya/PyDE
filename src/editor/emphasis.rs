use super::{Context, EditorState, Range, Rope, RopeExt, Window};

fn target(text: &Rope, selection: &Range<usize>) -> Option<Range<usize>> {
    let span = if selection.is_empty() {
        // RopeExt::word_range requires an offset inside the buffer.
        let at = selection.start.min(text.len().saturating_sub(1));
        text.word_range(at).filter(|r| r.end >= selection.start)?
    } else {
        selection.clone()
    };
    let selected = text.slice(span.clone()).to_string();
    let trimmed = selected.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = span.start + selected.len() - selected.trim_start().len();
    let mut range = start..start + trimmed.len();
    // A selection can include the delimiters or just their contents.
    for marker in ['*', '_'] {
        let n = trimmed
            .chars()
            .take_while(|&c| c == marker)
            .count()
            .min(trimmed.chars().rev().take_while(|&c| c == marker).count());
        if (1..=3).contains(&n) && 2 * n < trimmed.len() {
            range = range.start + n..range.end - n;
            break;
        }
    }
    Some(range)
}

pub(crate) fn toggle_emphasis(
    editor: &mut EditorState,
    width: usize,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if !editor.is_editable() {
        return;
    }
    let text = editor.text();
    let mut selections = editor.selections();
    let mut ordered = selections
        .iter_mut()
        .map(|(sel, _)| sel)
        .collect::<Vec<_>>();
    ordered.sort_by_key(|sel| sel.start);
    let (mut start, mut end) = (0, 0);
    let mut replacement = String::new();
    let mut last_inner = 0;
    for sel in ordered {
        let Some(range) = target(text, sel) else {
            let shift = (start + replacement.len()) as isize - end as isize;
            *sel = sel.start.saturating_add_signed(shift)..sel.end.saturating_add_signed(shift);
            continue;
        };
        let (marker, old) = ['*', '_']
            .into_iter()
            .find_map(|marker| {
                let left = text
                    .chars_at(range.start)
                    .reversed()
                    .take_while(|&c| c == marker)
                    .count();
                let right = text
                    .chars_at(range.end)
                    .take_while(|&c| c == marker)
                    .count();
                let n = left.min(right).min(3);
                (n > 0).then_some((marker, n))
            })
            .unwrap_or(('*', 0));
        // One star is italic, two are bold, and three carry both styles.
        let delimiters = marker.to_string().repeat(old ^ width);
        let from = range.start - old;
        // Multiple carets in one word share a single edit.
        if from >= end {
            if replacement.is_empty() {
                start = from;
            } else {
                replacement.push_str(&text.slice(end..from).to_string());
            }
            replacement.push_str(&delimiters);
            last_inner = start + replacement.len();
            replacement.push_str(&text.slice(range.clone()).to_string());
            replacement.push_str(&delimiters);
            end = range.end + old;
        }
        *sel = if sel.start == sel.end {
            let caret = last_inner + sel.start.clamp(range.start, range.end) - range.start;
            caret..caret
        } else {
            last_inner..last_inner + range.len()
        };
    }
    if replacement.is_empty() {
        return;
    }
    let span = lsp_types::Range::new(text.offset_to_position(start), text.offset_to_position(end));
    editor.apply_lsp_edits(
        &vec![lsp_types::TextEdit::new(span, replacement)],
        window,
        cx,
    );
    editor.set_selections(selections, cx);
}

//! Markdown heading structure and independent preview blocks.
use gpui_component::input::{Rope, RopeExt};
use std::ops::{Range, RangeInclusive};
use tree_sitter::{Node, Point, Tree};

/// A cancelled initial parse leaves an empty document tree until the background
/// retry completes. Parse just the viewport with a little surrounding context.
/// Included ranges keep byte offsets and row numbers in document coordinates.
pub(crate) fn viewport_tree(text: &Rope, visible: Range<usize>) -> Option<Tree> {
    if visible.is_empty() || visible.end > text.lines_len() || text.len() == 0 {
        return None;
    }
    let start = text.line_start_offset(visible.start);
    let end = text.line_end_offset(visible.end - 1);
    if end.saturating_sub(start) > 128 * 1024 {
        return None;
    }
    let before = text.line_start_offset(visible.start.saturating_sub(32));
    let after = text.line_end_offset((visible.end + 31).min(text.lines_len() - 1));
    let start = if start - before <= 16384 {
        before
    } else {
        start
    };
    let end = if after - end <= 16384 { after } else { end };
    let point = |offset| {
        let p = text.offset_to_point(offset);
        Point::new(p.row, p.column)
    };
    let grammar =
        gpui_component::highlighter::LanguageRegistry::singleton().language("markdown")?;
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar.language?).ok()?;
    parser
        .set_included_ranges(&[tree_sitter::Range {
            start_byte: start,
            end_byte: end,
            start_point: point(start),
            end_point: point(end),
        }])
        .ok()?;
    parser.parse_with_options(
        &mut |offset, _| {
            if offset >= end {
                return &[][..];
            }
            let (chunk, base) = text.chunk(offset);
            &chunk.as_bytes()[offset - base..]
        },
        None,
        None,
    )
}

/// Use the block grammar so a `#` inside a code fence stays ordinary source.
pub(crate) fn heading_level(tree: &Tree, row: usize, bytes: Range<usize>) -> Option<u8> {
    let mut node = tree
        .root_node()
        .named_descendant_for_byte_range(bytes.start, bytes.end)?;
    while !matches!(node.kind(), "atx_heading" | "setext_heading") {
        node = node.parent()?;
    }
    node_level(node, row)
}

fn node_level(node: Node<'_>, row: usize) -> Option<u8> {
    match node.kind() {
        "atx_heading" => node
            .named_child(0)?
            .kind()
            .strip_prefix("atx_h")?
            .strip_suffix("_marker")?
            .parse()
            .ok(),
        "setext_heading" => {
            let underline = node.named_child(1)?;
            (row < underline.start_position().row).then_some(
                if underline.kind() == "setext_h1_underline" {
                    1
                } else {
                    2
                },
            )
        }
        _ => None,
    }
}

pub(crate) struct Heading {
    pub row: usize,
    pub depth: usize,
    pub title: String,
}

pub(crate) fn outline(tree: &Tree, text: &Rope) -> Vec<Heading> {
    let mut headings = Vec::new();
    let mut levels = Vec::with_capacity(6);
    collect_headings(tree.root_node(), text, &mut levels, &mut headings);
    headings
}

fn collect_headings(
    parent: Node<'_>,
    text: &Rope,
    levels: &mut Vec<u8>,
    headings: &mut Vec<Heading>,
) {
    let mut cursor = parent.walk();
    for node in parent.named_children(&mut cursor) {
        if node.kind() == "section" {
            collect_headings(node, text, levels, headings);
            continue;
        }
        let row = node.start_position().row;
        let Some(level) = node_level(node, row) else {
            continue;
        };
        let Some(content) = node.child_by_field_name("heading_content") else {
            continue;
        };
        let source = text.slice(content.byte_range()).to_string();
        let mut title = source.trim();
        if node.kind() == "atx_heading" {
            let prefix = title.trim_end_matches('#');
            if prefix.is_empty() || prefix.ends_with([' ', '\t']) {
                title = prefix.trim_end();
            }
        }
        if title.is_empty() {
            continue;
        }
        // Only ATX headings create grammar sections. Track both styles together.
        while levels.last().is_some_and(|&parent| parent >= level) {
            levels.pop();
        }
        headings.push(Heading {
            row,
            depth: levels.len(),
            title: if title.contains('\n') {
                title.lines().map(str::trim).collect::<Vec<_>>().join(" ")
            } else {
                title.to_owned()
            },
        });
        levels.push(level);
    }
}

/// Give list prose explicit Markdown line breaks in the preview only. Keeping
/// the item together lets the renderer align continuations under one marker.
pub(crate) fn preview_source(tree: &Tree, text: &Rope, bytes: Range<usize>) -> String {
    let source = text.slice(bytes.clone()).to_string();
    if !source.contains('\n') {
        return source;
    }
    let mut result = String::new();
    let mut start = 0;
    for (i, _) in source.match_indices('\n') {
        let before = source[..i].strip_suffix('\r').unwrap_or(&source[..i]);
        if before.ends_with("  ") || before.ends_with('\\') {
            continue;
        }
        let offset = bytes.start + i;
        let mut node = tree
            .root_node()
            .named_descendant_for_byte_range(offset, offset + 1);
        let mut prose = false;
        while let Some(n) = node {
            match n.kind() {
                "inline" => prose = true,
                "list_item" if prose => {
                    result.push_str(&source[start..before.len()]);
                    result.push_str("  ");
                    start = before.len();
                    break;
                }
                _ => {}
            }
            node = n.parent();
        }
    }
    if start == 0 {
        return source;
    }
    result.push_str(&source[start..]);
    result
}

#[derive(Default)]
pub(crate) struct PreviewBlocks {
    pub replace: Vec<Range<usize>>,
    pub equations_below: Vec<Range<usize>>,
}

pub(crate) fn preview_blocks(
    tree: &Tree,
    text: &Rope,
    mut visible: Range<usize>,
    active: &[RangeInclusive<usize>],
) -> PreviewBlocks {
    visible.end = visible.end.min(text.lines_len());
    let mut blocks = PreviewBlocks::default();
    if !visible.is_empty() {
        visit(tree.root_node(), text, &visible, &mut |rows, paragraph| {
            if rows.start >= visible.end || rows.end <= visible.start {
                return;
            }
            if !active
                .iter()
                .any(|selection| *selection.start() < rows.end && *selection.end() >= rows.start)
            {
                blocks.replace.push(rows);
            } else if paragraph
                && visible.contains(&(rows.end - 1))
                && text
                    .slice_line(rows.start)
                    .to_string()
                    .trim_start()
                    .starts_with("$$")
                && text
                    .slice_line(rows.end - 1)
                    .to_string()
                    .trim_end()
                    .ends_with("$$")
            {
                blocks.equations_below.push(rows);
            }
        });
    }
    blocks
}

fn visit(
    parent: Node<'_>,
    text: &Rope,
    visible: &Range<usize>,
    emit: &mut impl FnMut(Range<usize>, bool),
) {
    // A point in a blank gap can land in a hidden grammar node with no
    // remaining visible children. Tree-sitter then reports no match even
    // though later siblings exist. Walk from the start in that case.
    let mut cursor = parent.walk();
    let top = Point::new(visible.start, 0);
    if cursor.goto_first_child_for_point(top).is_none() && !cursor.goto_first_child() {
        return;
    }
    loop {
        let node = cursor.node();
        let start = node.start_position().row;
        if start >= visible.end {
            break;
        }
        let end = node.end_position();
        if end > top && node.is_named() && !node.is_error() && !node.byte_range().is_empty() {
            // Block nodes normally include their terminating newline.
            let mut stop = (end.row + usize::from(end.column != 0)).min(text.lines_len());
            match node.kind() {
                "section" | "list" => visit(node, text, visible, emit),
                "paragraph" => paragraph(node, text, start..stop, visible, &mut |rows| {
                    emit(rows, true)
                }),
                // Keep each list item and quote intact, including nested code.
                _ => {
                    while stop > start && text.slice_line(stop - 1).to_string().trim().is_empty() {
                        stop -= 1;
                    }
                    if start < stop {
                        emit(start..stop, false);
                    }
                }
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn paragraph(
    node: Node<'_>,
    text: &Rope,
    rows: Range<usize>,
    visible: &Range<usize>,
    emit: &mut impl FnMut(Range<usize>),
) {
    let mut next = rows.start.max(visible.start);
    let stop = rows.end.min(visible.end);
    // The block grammar exposes punctuation under `inline`, but has no math
    // block. Look only at dollar-bearing lines, including offscreen delimiters.
    if rows.len() > 1
        && let Some(inline) = node.named_child(0)
    {
        let mut cursor = inline.walk();
        let mut previous = None;
        let mut opening: Option<usize> = None;
        for token in inline.children(&mut cursor) {
            if token.kind() != "$" {
                continue;
            }
            let row = token.start_position().row;
            if row >= rows.end || (row >= stop && opening.is_none()) {
                break;
            }
            if previous.replace(row) == Some(row) {
                continue;
            }
            let line = text.slice_line(row).to_string();
            let line = line.trim();
            if let Some(start) = opening {
                if line.ends_with("$$") {
                    for i in next..start.min(stop) {
                        emit(i..i + 1);
                    }
                    emit(start..row + 1);
                    next = next.max(row + 1);
                    opening = None;
                }
            } else if let Some(rest) = line.strip_prefix("$$")
                && !rest.contains("$$")
            {
                opening = Some(row);
            }
        }
    }
    for i in next..stop {
        emit(i..i + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::highlighter::SyntaxHighlighter;

    fn blocks(
        source: &str,
        visible: Range<usize>,
        active: &[RangeInclusive<usize>],
    ) -> Vec<Range<usize>> {
        let text = Rope::from(source);
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        preview_blocks(syntax.tree().unwrap(), &text, visible, active).replace
    }

    #[test]
    fn viewport_parse_preserves_document_offsets_before_full_parse() {
        let source = "## Résumé\n\n- item\n  continued\n\n```python\n# code\n```\n\n".repeat(1000);
        let text = Rope::from(source.as_str());
        for row in [0, 4500, 8991] {
            let visible = row..row + 8;
            let tree = viewport_tree(&text, visible.clone()).unwrap();
            assert_eq!(
                preview_blocks(&tree, &text, visible, &[]).replace,
                [row..row + 1, row + 2..row + 4, row + 5..row + 8]
            );
            assert_eq!(
                heading_level(
                    &tree,
                    row,
                    text.line_start_offset(row)..text.line_end_offset(row)
                ),
                Some(2)
            );
        }
    }

    #[test]
    fn heading_source_sizes_follow_block_structure() {
        let text = Rope::from("  ## Heading\n\nTitle\n===\n\n```\n# comment\n```\n");
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        let level = |row| {
            heading_level(
                syntax.tree().unwrap(),
                row,
                text.line_start_offset(row)..text.line_end_offset(row),
            )
        };
        assert_eq!(level(0), Some(2));
        assert_eq!(level(2), Some(1));
        assert_eq!(level(3), None);
        assert_eq!(level(6), None);
    }

    #[test]
    fn outline_counts_actual_ancestors_across_heading_styles() {
        let text = Rope::from(
            "### First\n###### Deep\n#### Peer\nRoot\n====\nPart\nTwo\n---\n##### Child\n# End",
        );
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        let headings = outline(syntax.tree().unwrap(), &text);
        assert_eq!(
            headings
                .iter()
                .map(|h| (h.row, h.depth, h.title.as_str()))
                .collect::<Vec<_>>(),
            [
                (0, 0, "First"),
                (1, 1, "Deep"),
                (2, 1, "Peer"),
                (3, 0, "Root"),
                (5, 1, "Part Two"),
                (8, 2, "Child"),
                (9, 0, "End"),
            ]
        );
    }

    #[test]
    fn outline_ignores_fences_and_trims_only_closing_markers() {
        let text = Rope::from("  ## Résumé ###\n```\n# code\nText\n===\n```\n#### C#");
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        let headings = outline(syntax.tree().unwrap(), &text);
        assert_eq!(headings.len(), 2);
        assert_eq!(headings[0].title, "Résumé");
        assert_eq!(headings[1].title, "C#");
        assert_eq!(headings[1].depth, 1);
    }

    #[test]
    fn blank_viewport_start_keeps_following_paragraphs_visible() {
        let source = format!(
            "# Title\n\n{}### Subheading\n\nMore\n",
            "first\nsecond\n\n".repeat(16)
        );
        let text = Rope::from(source.as_str());
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        for row in (1..48).step_by(3) {
            assert_eq!(
                preview_blocks(syntax.tree().unwrap(), &text, row..row + 4, &[]).replace,
                [row + 1..row + 2, row + 2..row + 3],
                "viewport starts at {row}"
            );
        }
    }

    #[test]
    fn previews_visible_paragraph_lines_except_selections_and_blanks() {
        let source = "# Title\n\none\ntwo\nthree\nfour\n  \n## More\nlast";
        assert_eq!(blocks(source, 2..9, &[3..=4, 7..=7]), [2..3, 5..6, 8..9]);
    }

    #[test]
    fn keeps_whole_blocks_across_viewport_edges_and_selection_boundaries() {
        let source = "Title\n=====\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\n# raw\n\n$$\n```";
        assert_eq!(blocks(source, 1..9, &[]), [0..2, 3..6, 7..12]);
        assert_eq!(blocks(source, 1..9, &[0..=0, 10..=10]), [3..6]);
        assert!(blocks(source, 4..5, &[5..=5]).is_empty());
    }

    #[test]
    fn only_raw_display_equations_get_a_second_preview() {
        let source = "$$a$$\n\n$$\nb\n$$\n\n```\n$$c$$\n```\n\n$x$\n\n$$d$$";
        let text = Rope::from(source);
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        let previews = preview_blocks(
            syntax.tree().unwrap(),
            &text,
            0..13,
            &[0..=0, 3..=3, 7..=10],
        );
        assert_eq!(previews.equations_below, [0..1, 2..5]);
        assert_eq!(previews.replace, [12..13]);
    }

    #[test]
    fn groups_only_paired_display_math_within_prose() {
        let source = "before\n$$\nx + y\n$$\nafter\n$$z$$\n$$\nlast";
        assert_eq!(blocks(source, 2..3, &[]), [1..4]);
        assert_eq!(
            blocks(source, 0..8, &[2..=2]),
            [0..1, 4..5, 5..6, 6..7, 7..8]
        );
    }

    #[test]
    fn list_preview_preserves_prose_lines_and_nested_code() {
        let source =
            "- first\n  second\n  third\n  1. nested\n     more\n\n  ```py\n  x = 1\n  ```";
        let text = Rope::from(source);
        let mut syntax = SyntaxHighlighter::new("markdown");
        assert!(syntax.update(None, &text, None));
        assert_eq!(
            preview_source(syntax.tree().unwrap(), &text, 0..source.len()),
            "- first  \n  second  \n  third\n  1. nested  \n     more\n\n  ```py\n  x = 1\n  ```"
        );
    }

    #[test]
    fn edits_one_list_item_without_splitting_quotes_or_indented_code() {
        let source = "- one\n- two\n  continued\n\n> quote\n> more\n\n    # raw\n    **raw**";
        assert_eq!(blocks(source, 0..9, &[0..=0]), [1..3, 4..6, 7..9]);
    }
}

//! Python folds share the editor's Tree-sitter tree with syntax highlighting.
use gpui_component::input::{FoldRange, Rope, RopeExt};
use std::ops::RangeInclusive;
use tree_sitter::{Node, Tree};

fn candidate(node: Node<'_>, text: &Rope) -> Option<FoldRange> {
    let start = node.start_position().row;
    let end = match node.kind() {
        // Only the first direct suite belongs to this header. Sibling clauses
        // have their own headers, even when nested under the same statement.
        "class_definition"
        | "function_definition"
        | "if_statement"
        | "elif_clause"
        | "else_clause"
        | "for_statement"
        | "while_statement"
        | "try_statement"
        | "except_clause"
        | "except_group_clause"
        | "finally_clause"
        | "with_statement"
        | "match_statement"
        | "case_clause" => {
            let mut cursor = node.walk();
            let body = node
                .named_children(&mut cursor)
                .find(|child| child.kind() == "block")?;
            if body.byte_range().is_empty() {
                return None;
            }
            body.end_position().row + 1
        }
        "list"
        | "dictionary"
        | "set"
        | "tuple"
        | "list_comprehension"
        | "dictionary_comprehension"
        | "set_comprehension"
        | "generator_expression"
        | "argument_list"
        | "parameters"
        | "string" => {
            let last = node.end_position().row;
            let line = text.slice_line(last).to_string();
            let tail = line
                .get(node.end_position().column..)?
                .trim_start_matches([' ', '\t', ',', ';']);
            // Keep a closing delimiter on its own line, or any following code,
            // visible. A two-line expression still folds if its last line has data.
            let closer = node.kind() != "string" && line.trim_start().starts_with([')', ']', '}']);
            if closer || (!tail.is_empty() && !tail.starts_with('#')) {
                last
            } else {
                last + 1
            }
        }
        _ => return None,
    };
    (end > start + 1).then(|| FoldRange::new(start, end))
}

pub(super) fn ranges(tree: &Tree, text: &Rope, rows: RangeInclusive<usize>) -> Vec<FoldRange> {
    let mut folds = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let start = node.start_position().row;
        let end = node.end_position().row;
        if node.is_named() && end > start && start <= *rows.end() && end + 1 >= *rows.start() {
            // Walk outermost first: a function and its parameters may start
            // on the same row, where the editor has room for just one arrow.
            if let Some(fold) = candidate(node, text)
                && fold.end_line >= *rows.start()
                && folds
                    .last()
                    .is_none_or(|last: &FoldRange| last.start_line != start)
            {
                folds.push(fold);
            }
            if cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return folds;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(source: &str) -> Vec<(usize, usize)> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(source, None).unwrap();
        ranges(&tree, &Rope::from(source), 0..=usize::MAX)
            .into_iter()
            .map(|r| (r.start_line, r.end_line))
            .collect()
    }

    #[test]
    fn branches_end_before_the_next_clause() {
        let source = "if a:\n    x()\nelif b:\n    y()\nelse:\n    z()\n\ntry:\n    x()\nexcept ValueError:\n    y()\nelse:\n    z()\nfinally:\n    done()\n\n";
        assert_eq!(
            spans(source),
            [(0, 2), (2, 4), (4, 6), (7, 9), (9, 11), (11, 13), (13, 15)]
        );
        assert!(spans("if a: x()\nelse: y()\n").is_empty());
    }

    #[test]
    fn nested_suites_and_multiline_expressions() {
        let source = "class C:\n    def run(\n        self, x\n    ):\n        \"\"\"Summary.\n        Details.\n        \"\"\"\n        match x:\n            case 1:\n                return [\n                    42,\n                ]\n            case _:\n                return f(\n                    x,\n                )\n";
        assert_eq!(
            spans(source),
            [
                (0, 16),
                (1, 16),
                (4, 7),
                (7, 16),
                (8, 12),
                (9, 11),
                (12, 16),
                (13, 15)
            ]
        );
    }
}

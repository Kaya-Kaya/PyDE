use std::{collections::BTreeMap, sync::LazyLock};

use gpui_component::input::{Rope, RopeExt};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, Range, TextEdit,
};
use serde::Deserialize;

use crate::snippets::Snippet;

#[derive(Deserialize)]
struct Template {
    prefix: String,
    body: Body,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Body {
    Single(String),
    Lines(Vec<String>),
}

static TEMPLATES: LazyLock<BTreeMap<String, Template>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../assets/snippets/python.json"))
        .expect("invalid bundled Python snippets")
});

struct Context {
    statement: bool,
    class_body: bool,
    unit: String,
}

fn context(text: &Rope, start: usize, end: usize, indent: &str, unit: &str) -> Option<Context> {
    // A neutral name also parses in place of incomplete keywords like `for`.
    let mut source = text.to_string();
    source.replace_range(start..end, "__pyde_expr");
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(&source, None)?;
    let mut node = tree
        .root_node()
        .named_descendant_for_byte_range(start, start + 1)?;
    if node.kind() != "identifier" || node.byte_range() != (start..start + "__pyde_expr".len()) {
        return None;
    }
    let parent = node.parent()?;
    let statement = parent.kind() == "expression_statement" && parent.end_byte() == node.end_byte();
    let mut class_body = false;
    let mut unit = unit.to_owned();
    while let Some(outer) = node.parent() {
        match outer.kind() {
            "string"
            | "comment"
            | "attribute"
            | "import_statement"
            | "import_from_statement"
            | "parameters"
            | "decorator"
            | "ERROR"
            | "type" => return None,
            "assignment" | "augmented_assignment" | "keyword_argument"
                if outer
                    .child_by_field_name("right")
                    .or_else(|| outer.child_by_field_name("value"))
                    != Some(node) =>
            {
                return None;
            }
            "block" => {
                let owner = outer.parent()?;
                class_body = owner.kind() == "class_definition";
                if let Some(step) = indent
                    .get(owner.start_position().column..)
                    .filter(|s| !s.is_empty())
                {
                    unit = step.to_owned();
                }
                break;
            }
            _ => (),
        }
        node = outer;
    }
    Some(Context {
        statement,
        class_body,
        unit,
    })
}

pub(super) fn suggestions(
    text: &Rope,
    offset: usize,
    line: &str,
    prefix: &str,
    unit: &str,
) -> Vec<CompletionItem> {
    let start = offset - prefix.len();
    let before = &line[..line.len() - prefix.len()];
    if prefix.is_empty()
        || before.trim_end().ends_with('.')
        || !TEMPLATES.values().any(|t| t.prefix.starts_with(prefix))
    {
        return vec![];
    }
    let indent = &line[..line.len() - line.trim_start().len()];
    let Some(ctx) = context(text, start, offset, indent, unit) else {
        return vec![];
    };
    let range = Range::new(
        text.offset_to_position(start),
        text.offset_to_position(offset),
    );
    let mut items = Vec::new();
    for (description, template) in TEMPLATES.iter() {
        let key = template.prefix.as_str();
        if !key.starts_with(prefix) || (key == "property" && !ctx.class_body) {
            continue;
        }
        let body = match &template.body {
            Body::Single(body) => body.clone(),
            Body::Lines(lines) if ctx.statement && before == indent => {
                let mut body = String::new();
                for (i, line) in lines.iter().enumerate() {
                    if i > 0 {
                        body.push('\n');
                        if !line.is_empty() {
                            body.push_str(indent);
                        }
                    }
                    body.push_str(&line.replace('\t', &ctx.unit));
                }
                if ctx.class_body && matches!(key, "def" | "adef") {
                    body = body.replacen("($2)", "(self$2)", 1);
                }
                body
            }
            _ => continue,
        };
        let snippet = Snippet::expand(&body);
        items.push(CompletionItem {
            label: key.into(),
            kind: Some(CompletionItemKind::SNIPPET),
            detail: Some("Snippet".into()),
            documentation: Some(Documentation::String(format!(
                "{description}\n\n```python\n{}\n```",
                snippet.text
            ))),
            data: Some(serde_json::json!({"pydeStops":snippet.stops, "methodName": ctx.class_body && matches!(key, "def" | "adef")})),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(range, snippet.text))),
            ..Default::default()
        });
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(source: &str, prefix: &str) -> Vec<CompletionItem> {
        let offset = source.find('|').unwrap();
        let source = source.replacen('|', "", 1);
        let line = source[..offset].rsplit('\n').next().unwrap();
        suggestions(&Rope::from(source.as_str()), offset, line, prefix, "    ")
    }

    #[test]
    fn templates_expand_to_valid_python() {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        for template in TEMPLATES.values() {
            let prefix = &template.prefix;
            let scope = if prefix == "property" {
                "class Model:\n    "
            } else {
                ""
            };
            let item = complete(&format!("{scope}{prefix}|"), prefix)
                .into_iter()
                .find(|item| item.label == *prefix)
                .unwrap_or_else(|| panic!("missing {prefix}"));
            let Some(CompletionTextEdit::Edit(edit)) = item.text_edit else {
                panic!()
            };
            let code = format!("{scope}{}", edit.new_text);
            let tree = parser.parse(&code, None).unwrap();
            assert!(!tree.root_node().has_error(), "{prefix}: {code}");
        }
    }

    #[test]
    fn snippets_require_an_appropriate_python_context() {
        for source in [
            "# listcomp|",
            "value = 'listcomp|'",
            "obj.listcomp|",
            "import listcomp|",
            "listcomp| = 3",
            "listcomp|any",
        ] {
            assert!(complete(source, "listcomp").is_empty(), "{source}");
        }
        assert!(complete("property|", "property").is_empty());
        assert!(complete("values = forr|", "forr").is_empty());
        assert_eq!(complete("values = listcomp|", "listcomp").len(), 1);
    }
}

use std::sync::LazyLock;

use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, TextEdit};
use serde::Deserialize;

use super::context::MethodContext;
use crate::snippets::Snippet;

#[derive(Deserialize)]
struct Method<'a>(&'a str, &'a str, &'a str, &'a str);

static METHODS: LazyLock<Vec<Method<'static>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../assets/snippets/dunder.json"))
        .expect("invalid bundled Python method definitions")
});

pub(super) fn suggestions(context: MethodContext) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for &Method(name, params, result, description) in METHODS.iter() {
        let asynchronous = matches!(name, "__anext__" | "__aenter__" | "__aexit__");
        if !super::matches_name(name, &context.prefix)
            || context.existing.contains(name)
            || (context.asynchronous && !asynchronous)
        {
            continue;
        }
        let keyword = if asynchronous { "async def" } else { "def" };
        let annotation = if result.is_empty() {
            String::new()
        } else {
            format!(" -> {result}")
        };
        let header = format!("{keyword} {name}({params}){annotation}:");
        let template = format!("{header}\n{}${{1:pass}}$0", context.body_indent);
        let snippet = Snippet::expand(&template);
        items.push(CompletionItem {
            label: name.into(),
            kind: Some(CompletionItemKind::METHOD),
            documentation: Some(Documentation::String(format!(
                "```python\n{header}\n```\n{description}"
            ))),
            data: Some(serde_json::json!({"pydeStops": snippet.stops})),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                context.range,
                snippet.text,
            ))),
            ..Default::default()
        });
    }
    items
}

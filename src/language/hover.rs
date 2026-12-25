use super::{Signature, Zuban};
use crate::editor::character_at;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{HoverProvider, Rope, RopeExt};
use lsp_types::{GotoDefinitionResponse, Hover, HoverContents, MarkupKind};
use std::{collections::HashMap, process::Command, sync::OnceLock};

pub struct IdentifierHover {
    pub client: Zuban,
    pub editor: gpui::WeakEntity<gpui_component::input::EditorState>,
}

fn identifier_at(source: &str, offset: usize) -> Option<std::ops::Range<usize>> {
    let ch = source.get(offset..)?.chars().next()?;
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(source, None)?;
    let node = tree
        .root_node()
        .descendant_for_byte_range(offset, offset + ch.len_utf8())?;
    (node.kind() == "identifier").then(|| node.byte_range())
}

#[test]
fn hover_only_targets_python_names() {
    let source = "print(obj.π, 'hello', 42)  # comment";
    for (offset, _) in source.char_indices() {
        let expected = match offset {
            0..=4 => Some(0..5),
            6..=8 => Some(6..9),
            10 => Some(10..12),
            _ => None,
        };
        assert_eq!(identifier_at(source, offset), expected, "byte {offset}");
    }
}

impl HoverProvider for IdentifierHover {
    fn hover(
        &self,
        text: &Rope,
        _: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let client = self.client.clone();
        let editor = self.editor.clone();
        let position = window.mouse_position();
        let text = text.clone();
        cx.spawn(async move |cx| {
            let Some(offset) = editor.read_with(cx, |editor, _| character_at(editor, position))?
            else {
                return Ok(None);
            };
            if !text
                .char_at(offset)
                .is_some_and(|ch| !ch.is_ascii() || ch.is_ascii_alphanumeric() || ch == '_')
            {
                return Ok(None);
            }
            let snapshot = text.clone();
            let Some(range) = cx
                .background_spawn(async move { identifier_at(&snapshot.to_string(), offset) })
                .await
            else {
                return Ok(None);
            };
            let mut hover = client.documented_hover(text.clone(), range.start).await?;
            if let Some(hover) = &mut hover {
                hover.range = Some(lsp_types::Range::new(
                    text.offset_to_position(range.start),
                    text.offset_to_position(range.end),
                ));
            }
            if let Some(Hover {
                contents: HoverContents::Markup(markup),
                ..
            }) = &mut hover
                && markup.kind == MarkupKind::Markdown
                && let Some((signature, body)) = markup
                    .value
                    .strip_prefix("```python\n")
                    .and_then(|s| s.split_once("\n```"))
            {
                let signature = if signature.contains("def ") {
                    Signature::format_hover_label(signature)
                } else {
                    signature.to_owned()
                };
                // Classes such as range list constructor signatures in the docstring.
                let body = format_doc_lines(body);
                // A rule alone in a nested block uses GPUI's compact paragraph
                // gaps instead of the large section margins of a top-level rule.
                let body = match body.strip_prefix("\n---\n") {
                    Some(docs) => format!("\n> ---\n\n{}", docs.trim_start_matches('\n')),
                    None => body,
                };
                markup.value = format!("```python\n{signature}\n```{body}");
            }
            Ok(hover)
        })
    }
}

// Markdown collapses soft line breaks and strips leading spaces. Preserve
// docstring indentation without turning descriptions into fenced code.
fn format_doc_lines(body: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    let mut previous_text = false;
    for (i, line) in body.lines().enumerate() {
        let boundary = line.trim_start().starts_with("```");
        let text = !fenced && !boundary && !line.trim().is_empty() && line != "---";
        if i > 0 {
            if previous_text && text {
                out.push_str("  ");
            }
            out.push('\n');
        }
        if text {
            let content = line.trim_start_matches(' ');
            out.push_str(&"\u{a0}".repeat(line.len() - content.len()));
            out.push_str(content);
        } else {
            out.push_str(line);
        }
        fenced ^= boundary;
        previous_text = text;
    }
    out
}

pub fn hover_docs(hover: &Hover) -> Option<&str> {
    let HoverContents::Markup(markup) = &hover.contents else {
        return None;
    };
    let (_, body) = markup.value.split_once("\n```")?;
    let docs = body.trim().trim_start_matches("---\n").trim();
    (!docs.is_empty()).then_some(docs)
}

impl Zuban {
    pub async fn documented_hover(&self, text: Rope, offset: usize) -> Result<Option<Hover>> {
        let position = text.offset_to_position(offset);
        let Some(mut hover) = self
            .request::<Option<Hover>>("textDocument/hover", text.clone(), position)
            .await?
        else {
            return Ok(None);
        };
        if let HoverContents::Markup(markup) = &mut hover.contents
            && markup.kind == MarkupKind::Markdown
            && let Some(summary) = summarize_overloads(&markup.value)
        {
            markup.value = summary;
        }
        if hover_docs(&hover).is_none()
            && let HoverContents::Markup(markup) = &mut hover.contents
            && markup.kind == MarkupKind::Markdown
            && let Some(name) = callable_name(&markup.value)
            && let Some(docs) = self.python_docs(text, position, name).await
        {
            markup.value.push_str("\n---\n");
            markup.value.push_str(docs);
        }
        Ok(Some(hover))
    }

    async fn python_docs(
        &self,
        text: Rope,
        position: lsp_types::Position,
        name: &str,
    ) -> Option<&'static str> {
        // Confirm the definition belongs to typeshed before using interpreter
        // docs, so a local function named `print` never inherits built-in docs.
        let definition: GotoDefinitionResponse = self
            .request("textDocument/definition", text, position)
            .await
            .ok()?;
        let uri = match &definition {
            GotoDefinitionResponse::Scalar(location) => &location.uri,
            GotoDefinitionResponse::Array(items) => &items.first()?.uri,
            GotoDefinitionResponse::Link(items) => &items.first()?.target_uri,
        };
        let (_, stub) = uri.as_str().split_once("/typeshed/stdlib/")?;
        let module = stub.strip_suffix(".pyi")?.trim_end_matches("/__init__");
        let docs = smol::unblock(python_docstrings).await;
        docs.get(&format!("{module}.{name}")).map(String::as_str)
    }
}

fn callable_name(markdown: &str) -> Option<&str> {
    let header = markdown.strip_prefix("```python\n")?.lines().next()?;
    let name = header
        .strip_prefix("(class) ")
        .or_else(|| header.strip_prefix("(function) def "))?;
    name.split(['(', '[', ' '])
        .next()
        .filter(|name| !name.is_empty())
}

fn python_docstrings() -> &'static HashMap<String, String> {
    static DOCS: OnceLock<HashMap<String, String>> = OnceLock::new();
    DOCS.get_or_init(|| {
        // Only inspect fixed standard modules in an isolated interpreter.
        let script = r#"
import builtins, json, math, sys, itertools, functools, operator
print(json.dumps({
    module.__name__ + '.' + name: obj.__doc__
    for module in (builtins, math, sys, itertools, functools, operator)
    for name, obj in vars(module).items()
    if callable(obj) and isinstance(obj.__doc__, str)
}))
"#;
        Command::new("python3")
            .args(["-I", "-S", "-c", script])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| serde_json::from_slice(&output.stdout).ok())
            .unwrap_or_default()
    })
}

// Zuban lists one definition per line in the first Python fence. Leave any
// later code examples in the documentation alone.
fn summarize_overloads(markdown: &str) -> Option<String> {
    let (header, rest) = markdown.strip_prefix("```python\n")?.split_once("\n```")?;
    let (kind, definitions) = header.strip_suffix(')')?.split_once("Overload(\n")?;
    let signature = definitions.lines().next()?.trim_start();
    if kind.contains('\n') || !signature.starts_with("def ") {
        return None;
    }
    let docs = if let Some(note) = rest.strip_prefix("\n---\nThe overload return type is ") {
        note.split_once('\n')
            .map_or("", |(_, docs)| docs.trim_start())
    } else {
        rest.trim_start()
    };
    let mut summary = format!("```python\n{kind}{signature}\n```");
    if !docs.is_empty() {
        summary.push_str("\n\n");
        summary.push_str(docs);
    }
    Some(summary)
}

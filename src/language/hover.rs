use super::Ty;
use crate::editor::character_at;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{HoverProvider, Rope, RopeExt};
use lsp_types::{Hover, HoverContents, MarkupKind};

pub struct IdentifierHover {
    pub client: Ty,
    pub editor: gpui::WeakEntity<gpui_component::input::EditorState>,
}

pub(super) fn identifier_at(source: &str, offset: usize) -> Option<std::ops::Range<usize>> {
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
            Ok(hover)
        })
    }
}

pub(super) fn hover_docs(hover: &Hover) -> Option<&str> {
    let HoverContents::Markup(markup) = &hover.contents else {
        return None;
    };
    let (_, body) = markup.value.split_once("\n```\n---\n")?;
    (!body.trim().is_empty()).then_some(body.trim())
}

impl Ty {
    pub(super) async fn documented_hover(
        &self,
        text: Rope,
        offset: usize,
    ) -> Result<Option<Hover>> {
        let position = text.offset_to_position(offset);
        let mut result = self
            .request::<Option<Hover>>("textDocument/hover", text, position)
            .await?;
        if let Some(Hover {
            contents: HoverContents::Markup(markup),
            ..
        }) = &mut result
            && markup.kind == MarkupKind::Markdown
            && let Some((header, body)) = markup.value.split_once("\n```\n---\n")
        {
            let docs = super::docstring::hover_markdown(body);
            markup.value = format!("{header}\n```\n---\n{docs}");
        }
        Ok(result)
    }
}

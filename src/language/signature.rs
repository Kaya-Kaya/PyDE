//! Use ty's whole-call overload selection and highlight its active parameter.
use super::{Ty, hover::hover_docs};
use gpui_component::input::{Rope, RopeExt};
use lsp_types::{Documentation, MarkupKind, ParameterLabel, SignatureHelp};

#[derive(Default, PartialEq)]
pub(crate) struct Signature {
    pub(crate) label: String,
    pub(crate) active: Option<std::ops::Range<usize>>,
    pub(crate) documentation: Option<String>,
}

impl Signature {
    pub(crate) async fn for_call(client: &Ty, text: Rope, cursor: usize) -> Option<Self> {
        let help = client
            .request::<Option<SignatureHelp>>(
                "textDocument/signatureHelp",
                text.clone(),
                text.offset_to_position(cursor),
            )
            .await
            .ok()??;
        let mut signature = Self::from_help(help)?;
        // Constructors such as range carry docs on the class, not the overload.
        if signature.documentation.is_none() {
            let snapshot = text.clone();
            if let Some(offset) = smol::unblock(move || callee(&snapshot.to_string(), cursor)).await
                && let Ok(Some(hover)) = client.documented_hover(text, offset).await
            {
                signature.documentation = hover_docs(&hover).map(str::to_owned);
            }
        }
        Some(signature)
    }

    fn from_help(help: SignatureHelp) -> Option<Self> {
        let sig = help
            .signatures
            .get(help.active_signature.unwrap_or(0) as usize)?;
        let active = sig
            .active_parameter
            .or(help.active_parameter)
            .and_then(|index| {
                let parameter = sig.parameters.as_ref()?.get(index as usize)?;
                match &parameter.label {
                    ParameterLabel::LabelOffsets([start, end]) => {
                        // ty uses the negotiated UTF-32 encoding for label ranges too.
                        let byte = |n: u32| {
                            sig.label
                                .char_indices()
                                .map(|(i, _)| i)
                                .chain([sig.label.len()])
                                .nth(n as usize)
                        };
                        (start < end).then_some(byte(*start)?..byte(*end)?)
                    }
                    ParameterLabel::Simple(name) => sig.label.find(name).map(|i| i..i + name.len()),
                }
            });
        let documentation = sig
            .documentation
            .as_ref()
            .map(|docs| match docs {
                Documentation::String(text) => super::docstring::markdown(text),
                Documentation::MarkupContent(markup) if markup.kind == MarkupKind::Markdown => {
                    markup.value.clone()
                }
                Documentation::MarkupContent(markup) => super::docstring::markdown(&markup.value),
            })
            .filter(|docs| !docs.trim().is_empty());
        Some(Self {
            label: sig.label.clone(),
            active,
            documentation,
        })
    }
}

fn callee(source: &str, cursor: usize) -> Option<usize> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(source, None)?;
    let mut node = tree
        .root_node()
        .descendant_for_byte_range(cursor.checked_sub(1)?, cursor)?;
    while node.kind() != "argument_list" || node.end_byte() <= cursor {
        node = node.parent()?;
    }
    let function = node.parent()?.child_by_field_name("function")?;
    Some(
        function
            .child_by_field_name("attribute")
            .unwrap_or(function)
            .start_byte(),
    )
}

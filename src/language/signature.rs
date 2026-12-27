//! Overload resolution, active parameter ranges and hover signature formatting.
use super::{Zuban, hover::hover_docs};
use gpui_component::input::RopeExt;
use lsp_types::{ParameterLabel, SignatureHelp};

#[derive(Default, PartialEq)]
pub(crate) struct Signature {
    pub(crate) label: String,
    pub(crate) active: Option<std::ops::Range<usize>>,
    pub(crate) documentation: Option<String>,
}

struct CallSite {
    callee: usize,
    last_argument_end: Option<usize>,
}

impl Signature {
    pub(crate) async fn for_call(
        client: &Zuban,
        text: gpui_component::input::Rope,
        cursor: usize,
    ) -> Option<Self> {
        let position = text.offset_to_position(cursor);
        let mut help = client
            .request::<Option<SignatureHelp>>("textDocument/signatureHelp", text.clone(), position)
            .await
            .ok()??;
        // Zuban chooses an overload using only arguments up to the requested
        // position. Ask again at the final argument, keeping the original
        // response's per-overload active parameter for the actual caret.
        let snapshot = text.clone();
        let call = smol::unblock(move || Self::call_site(&snapshot.to_string(), cursor)).await;
        if help.signatures.len() > 1 {
            if let Some(end) = call.as_ref().and_then(|call| call.last_argument_end)
                && end > cursor
                && let Ok(Some(full)) = client
                    .request::<Option<SignatureHelp>>(
                        "textDocument/signatureHelp",
                        text.clone(),
                        text.offset_to_position(end),
                    )
                    .await
                && let Some(selected) = full
                    .signatures
                    .get(full.active_signature.unwrap_or(0) as usize)
                && let Some(index) = help
                    .signatures
                    .iter()
                    .position(|sig| sig.label == selected.label)
            {
                help.active_signature = Some(index as u32);
            }
        }
        let mut signature = Self::from_help(help)?;
        if signature.documentation.is_none()
            && let Some(call) = call
            && let Ok(Some(hover)) = client.documented_hover(text, call.callee).await
        {
            signature.documentation = hover_docs(&hover).map(str::to_owned);
        }
        signature.documentation = signature
            .documentation
            .as_deref()
            .map(super::docstring::markdown);
        Some(signature)
    }

    fn call_site(source: &str, cursor: usize) -> Option<CallSite> {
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
        let callee = function
            .child_by_field_name("attribute")
            .unwrap_or(function)
            .start_byte();
        let mut walk = node.walk();
        let last_argument_end = node
            .named_children(&mut walk)
            .filter(|arg| !arg.is_extra() && !arg.is_missing())
            .map(|arg| arg.end_byte())
            .last();
        Some(CallSite {
            callee,
            last_argument_end,
        })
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
                let start = match &parameter.label {
                    ParameterLabel::LabelOffsets([start, _]) => {
                        // LSP signature offsets count UTF-16 units; GPUI styles byte ranges.
                        let mut chars = sig.label.chars();
                        let mut units = *start;
                        while units > 0 {
                            units = units.checked_sub(chars.next()?.len_utf16() as u32)?;
                        }
                        sig.label.len() - chars.as_str().len()
                    }
                    ParameterLabel::Simple(name) => sig.label.find(name)?,
                };
                Some(Self::parameter_range(&sig.label, start))
            });
        Some(Self {
            label: sig.label.clone(),
            active,
            documentation: sig
                .documentation
                .as_ref()
                .map(|docs| match docs {
                    lsp_types::Documentation::String(text) => text.clone(),
                    lsp_types::Documentation::MarkupContent(markup) => markup.value.clone(),
                })
                .filter(|docs| !docs.trim().is_empty()),
        })
    }

    pub(super) fn format_hover_label(label: &str) -> String {
        if label.chars().count() <= 56 || label.contains('\n') {
            return label.to_owned();
        }
        let prefix = label.find("def ").map_or(0, |i| i + 4);
        let Some(open) = label[prefix..].find('(').map(|i| prefix + i) else {
            return label.to_owned();
        };
        let mut formatted = label[..=open].to_owned();
        let mut pos = open + 1;
        loop {
            pos = label.len() - label[pos..].trim_start().len();
            if label[pos..].starts_with(')') {
                formatted.push('\n');
                formatted.push_str(&label[pos..]);
                return formatted;
            }
            let range = Self::parameter_range(label, pos);
            if range.is_empty() {
                return label.to_owned();
            }
            formatted.push_str("\n    ");
            formatted.push_str(&label[range.clone()]);
            pos = label.len() - label[range.end..].trim_start().len();
            match label.as_bytes().get(pos) {
                Some(b',') => {
                    formatted.push(',');
                    pos += 1;
                }
                Some(b')') => (),
                _ => return label.to_owned(),
            }
        }
    }

    fn parameter_range(label: &str, start: usize) -> std::ops::Range<usize> {
        // Zuban identifies just the name. Include *args / **kwargs and scan
        // past commas inside annotations, quoted defaults and nested calls.
        let start = label[..start].trim_end_matches('*').len();
        let mut depth = 0;
        let mut quote = None;
        let mut chars = label[start..].char_indices();
        while let Some((i, ch)) = chars.next() {
            if let Some(delimiter) = quote {
                if ch == '\\' {
                    chars.next();
                } else if ch == delimiter {
                    quote = None;
                }
                continue;
            }
            match ch {
                '\'' | '"' => quote = Some(ch),
                '(' | '[' | '{' => depth += 1,
                ',' | ')' if depth == 0 => return start..label[..start + i].trim_end().len(),
                ')' | ']' | '}' if depth > 0 => depth -= 1,
                _ => {}
            }
        }
        start..label.len()
    }
}

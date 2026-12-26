mod context;
mod methods;

pub(crate) use context::method_receiver;

use super::Zuban;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{CompletionProvider, Rope, RopeExt};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind};

pub(crate) struct Completions(pub Option<Zuban>);

impl CompletionProvider for Completions {
    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted.chars().count() == 1
            && inserted.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | ' '))
    }

    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let client = self.0.clone();
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            let line = text
                .slice(text.line_start_offset(position.line as usize)..offset)
                .to_string();
            if let Some(context) = context::MethodContext::detect(&text, offset, &line) {
                return Ok(CompletionResponse::Array(methods::suggestions(context)));
            }
            if trigger.trigger_kind != CompletionTriggerKind::INVOKED && line.ends_with(' ') {
                return Ok(CompletionResponse::Array(vec![]));
            }
            let Some(client) = client else {
                return Ok(CompletionResponse::Array(vec![]));
            };
            let prefix = line
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            let response: Option<CompletionResponse> = client
                .request("textDocument/completion", text, position)
                .await?;
            let mut items = match response {
                Some(CompletionResponse::Array(items)) => items,
                Some(CompletionResponse::List(list)) => list.items,
                None => vec![],
            };
            items.retain(|item| {
                item.filter_text
                    .as_ref()
                    .unwrap_or(&item.label)
                    .starts_with(prefix)
            });
            items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
            Ok(CompletionResponse::Array(items))
        })
    }
}

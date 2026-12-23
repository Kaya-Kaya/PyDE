use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{CompletionProvider, DefinitionProvider, HoverProvider, Rope, RopeExt};
use lsp_types::{
    CompletionContext, CompletionResponse, GotoDefinitionResponse, Hover, LocationLink,
};

use crate::zuban::Zuban;

impl CompletionProvider for Zuban {
    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted.chars().count() == 1
            && inserted.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_'))
    }

    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let client = self.clone();
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            let line = text
                .slice(text.line_start_offset(position.line as usize)..offset)
                .to_string();
            let prefix = line
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            let response: Option<CompletionResponse> = client
                .request("textDocument/completion", text, position)
                .await?;
            // Zuban returns all names in scope, including unrelated builtins.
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

impl HoverProvider for Zuban {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let client = self.clone();
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            client.request("textDocument/hover", text, position).await
        })
    }
}

impl DefinitionProvider for Zuban {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        let client = self.clone();
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            let response: Option<GotoDefinitionResponse> = client
                .request("textDocument/definition", text, position)
                .await?;
            let link = |location: lsp_types::Location| LocationLink {
                origin_selection_range: None,
                target_uri: location.uri,
                target_range: location.range,
                target_selection_range: location.range,
            };
            let mut links = match response {
                Some(GotoDefinitionResponse::Link(links)) => links,
                Some(GotoDefinitionResponse::Array(items)) => items.into_iter().map(link).collect(),
                Some(GotoDefinitionResponse::Scalar(item)) => vec![link(item)],
                None => vec![],
            };
            links.retain(|link| link.target_uri.as_str() == client.uri);
            Ok(links)
        })
    }
}

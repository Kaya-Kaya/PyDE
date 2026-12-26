use super::Zuban;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{DefinitionProvider, Rope, RopeExt};
use lsp_types::{GotoDefinitionResponse, LocationLink};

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

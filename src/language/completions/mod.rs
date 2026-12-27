mod context;
mod methods;
mod overrides;
mod templates;

pub(crate) use context::method_receiver;

use super::Ty;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{CompletionProvider, Rope, RopeExt, TabSize};
use lsp_types::{CompletionContext, CompletionItem, CompletionResponse, CompletionTriggerKind};

pub(crate) struct Completions(pub Option<Ty>, pub TabSize);

pub(super) async fn method_items(
    text: &Rope,
    offset: usize,
    line: &str,
    client: Option<&Ty>,
) -> Option<Vec<CompletionItem>> {
    let mut context = context::MethodContext::detect(text, offset, line)?;
    let mut items = overrides::suggestions(&context, text, client).await;
    context
        .existing
        .extend(items.iter().map(|item| item.label.clone()));
    items.extend(methods::suggestions(context));
    Some(items)
}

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
        let tab = self.1;
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            let line = text
                .slice(text.line_start_offset(position.line as usize)..offset)
                .to_string();
            if let Some(items) = method_items(&text, offset, &line, client.as_ref()).await {
                return Ok(CompletionResponse::Array(items));
            }
            if trigger.trigger_kind != CompletionTriggerKind::INVOKED && line.ends_with(' ') {
                return Ok(CompletionResponse::Array(vec![]));
            }
            let prefix = line
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            let unit = if tab.hard_tabs {
                "\t".to_owned()
            } else {
                " ".repeat(tab.tab_size)
            };
            let snippets = templates::suggestions(&text, offset, &line, prefix, &unit);
            let Some(client) = client else {
                return Ok(CompletionResponse::Array(snippets));
            };
            let response: Option<CompletionResponse> = match client
                .request("textDocument/completion", text, position)
                .await
            {
                Ok(response) => response,
                Err(_) if !snippets.is_empty() => None,
                Err(err) => return Err(err),
            };
            let mut list = match response {
                Some(CompletionResponse::Array(items)) => lsp_types::CompletionList {
                    is_incomplete: false,
                    items,
                },
                Some(CompletionResponse::List(list)) => list,
                None => return Ok(CompletionResponse::Array(snippets)),
            };
            let items = &mut list.items;
            items.retain(|item| {
                item.filter_text
                    .as_ref()
                    .unwrap_or(&item.label)
                    .starts_with(prefix)
            });
            items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
            // Exact snippet triggers win; partial matches follow ordinary names.
            let (exact, partial): (Vec<_>, Vec<_>) =
                snippets.into_iter().partition(|s| s.label == prefix);
            items.splice(..0, exact);
            items.extend(partial);
            Ok(CompletionResponse::List(list))
        })
    }
}

#[test]
fn override_order_and_decorators_follow_the_parent_definitions() {
    let source = r#"class Root:
    def choose(self, value): pass
    def __len__(self) -> int: return 1
    @abstractmethod
    def required(self): ...
    @staticmethod
    def parse(value: str): pass
    @final
    def locked(self): pass
class Left(Root):
    pass
class Right(Root):
    @classmethod
    def choose(cls, *, value: tuple[int, int] = (1, 2)) -> int: pass
class Child(Left, Right):
    def parse(self): pass
    def "#;
    let text = Rope::from(source);
    let items = smol::block_on(method_items(&text, text.len(), "    def ", None)).unwrap();
    let body = |name: &str| {
        let item = items.iter().find(|item| item.label == name).unwrap();
        let Some(lsp_types::CompletionTextEdit::Edit(edit)) = &item.text_edit else {
            panic!()
        };
        edit.new_text.clone()
    };
    assert_eq!(
        body("choose"),
        "@classmethod\n    def choose(cls, *, value: tuple[int, int] = (1, 2)) -> int:\n        return super().choose(value=value)"
    );
    assert_eq!(body("required"), "def required(self):\n        pass");
    assert_eq!(items.iter().filter(|i| i.label == "__len__").count(), 1);
    assert!(body("__len__").ends_with("return super().__len__()"));
    assert!(
        !items
            .iter()
            .any(|i| matches!(i.label.as_str(), "parse" | "locked"))
    );
}

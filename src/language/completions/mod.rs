mod call;
mod context;
pub(crate) use call::call_arguments;
mod methods;
mod overrides;
mod templates;

pub(crate) use context::method_receiver;

use super::Ty;
use anyhow::Result;
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{CompletionProvider, Rope, RopeExt, TabSize};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse,
    CompletionTriggerKind,
};

fn matches_name(name: &str, prefix: &str) -> bool {
    name.starts_with(prefix)
        || (!prefix.starts_with('_') && name.trim_start_matches('_').starts_with(prefix))
}

pub(super) fn filter_names(
    items: &mut Vec<CompletionItem>,
    prefix: &str,
    replacement: lsp_types::Range,
) {
    items.retain_mut(|item| {
        let name = item.filter_text.as_ref().unwrap_or(&item.label);
        if !name.starts_with(prefix) {
            if !matches!(
                item.kind,
                Some(
                    CompletionItemKind::FUNCTION
                        | CompletionItemKind::METHOD
                        | CompletionItemKind::VARIABLE
                        | CompletionItemKind::VALUE
                        | CompletionItemKind::FIELD
                        | CompletionItemKind::PROPERTY
                        | CompletionItemKind::CONSTANT
                )
            ) || !matches_name(name, prefix)
            {
                return false;
            }
            // Replace only the typed prefix, including when ty supplies just a label.
            if item.text_edit.is_none() && item.insert_text.is_none() {
                item.insert_text = Some(item.label.clone());
            }
        }
        replace_prefix(item, replacement);
        true
    });
    items.sort_by(|a, b| {
        let indirect = |item: &CompletionItem| {
            !item
                .filter_text
                .as_ref()
                .unwrap_or(&item.label)
                .starts_with(prefix)
        };
        indirect(a)
            .cmp(&indirect(b))
            .then_with(|| a.sort_text.cmp(&b.sort_text))
    });
}

pub(crate) struct Completions {
    pub client: Option<Ty>,
    pub tab: TabSize,
    pub method_name: std::rc::Rc<std::cell::Cell<Option<usize>>>,
}

// Some overloads (notably print) have hover docs but no completion docs.
// Resolve only the selected identifier against a private copy of the buffer.
impl Ty {
    pub(crate) async fn completion_docs(
        &self,
        text: Rope,
        cursor: usize,
        name: String,
    ) -> Option<String> {
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let start = cursor
            - text
                .chars_at(cursor)
                .reversed()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .map(char::len_utf8)
                .sum::<usize>();
        let end = cursor
            + text
                .chars_at(cursor)
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .map(char::len_utf8)
                .sum::<usize>();
        let mut source = text.to_string();
        source.replace_range(start..end, &name);
        let hover = self
            .documented_hover(Rope::from(source.as_str()), start)
            .await
            .ok()??;
        super::hover::hover_docs(&hover).map(str::to_owned)
    }
}

pub(super) async fn method_items(
    text: &Rope,
    offset: usize,
    line: &str,
    client: Option<&Ty>,
    method_name: Option<usize>,
) -> Option<Vec<CompletionItem>> {
    let mut context = context::MethodContext::detect(text, offset, line, method_name)?;
    let mut items = overrides::suggestions(&mut context, text, client).await;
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
        let client = self.client.clone();
        let tab = self.tab;
        let method_name = self.method_name.get();
        let text = text.clone();
        cx.background_spawn(async move {
            let position = text.offset_to_position(offset);
            let line = text
                .slice(text.line_start_offset(position.line as usize)..offset)
                .to_string();
            if let Some(items) =
                method_items(&text, offset, &line, client.as_ref(), method_name).await
            {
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
            let replacement =
                lsp_types::Range::new(text.offset_to_position(offset - prefix.len()), position);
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
            filter_names(items, prefix, replacement);
            // Exact snippet triggers win; partial matches follow ordinary names.
            let (exact, partial): (Vec<_>, Vec<_>) =
                snippets.into_iter().partition(|s| s.label == prefix);
            items.splice(..0, exact);
            items.extend(partial);
            Ok(CompletionResponse::List(list))
        })
    }
}

// GPUI appends insertText at the caret. ty sends the full literal or
// imported name, so explicitly replace the prefix the user typed.
pub(crate) fn replace_prefix(item: &mut CompletionItem, range: lsp_types::Range) {
    if item.text_edit.is_none()
        && let Some(value) = item.insert_text.take()
    {
        item.text_edit = Some(lsp_types::CompletionTextEdit::Edit(
            lsp_types::TextEdit::new(range, value),
        ));
    }
}

#[test]
fn overrides_rank_after_shadowing_and_final_methods_block_snippets() {
    let source = r#"class Base:
    def __len__(self): pass
    def locked(self): pass
    @abstractmethod
    def implemented(self): pass
class Parent(Base):
    def __str__(self): pass
    def __hidden(self): pass
    def _hook(self): pass
    def public(self): pass
    def implemented(self): pass
    @abc.abstractmethod
    def _required(self): pass
    @typing.final
    def locked(self): pass
    @final
    def __len__(self): pass
class Child(Parent):
    def "#;
    for prefix in ["", "_", "__"] {
        let text = Rope::from(format!("{source}{prefix}").as_str());
        let line = format!("    def {prefix}");
        let items = smol::block_on(method_items(&text, text.len(), &line, None, None)).unwrap();
        let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        assert!(
            !labels
                .iter()
                .any(|name| matches!(*name, "locked" | "__len__" | "__hidden"))
        );
        let expected = ["_required", "public", "implemented", "_hook", "__str__"];
        assert!(
            labels.starts_with(
                &expected
                    .into_iter()
                    .filter(|name| name.starts_with(prefix))
                    .collect::<Vec<_>>()
            )
        );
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
    let items = smol::block_on(method_items(&text, text.len(), "    def ", None, None)).unwrap();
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

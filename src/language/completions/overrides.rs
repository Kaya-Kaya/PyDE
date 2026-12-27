//! Resolve base classes without importing or running the user's Python code.
mod generate;

use std::collections::{HashMap, VecDeque};

use gpui_component::input::{Rope, RopeExt};
use lsp_types::{CompletionItem, GotoDefinitionResponse, Position};
use tree_sitter::{Node, Parser, Tree};
use url::Url;

use super::{Ty, context::MethodContext};

#[derive(Clone)]
pub(super) struct Base {
    name: String,
    position: Position,
    qualified: bool,
}

pub(super) fn bases(class: Node, source: &str, text: &Rope) -> Vec<Base> {
    let Some(args) = class.child_by_field_name("superclasses") else {
        return Vec::new();
    };
    let mut walk = args.walk();
    args.named_children(&mut walk)
        .filter_map(|mut base| {
            // Resolve the class, not its type arguments or metaclass keyword.
            if base.kind() == "subscript" {
                base = base.child_by_field_name("value")?;
            }
            let qualified = base.kind() == "attribute";
            if qualified {
                base = base.child_by_field_name("attribute")?;
            }
            if base.kind() != "identifier" {
                return None;
            }
            Some(Base {
                name: source[base.byte_range()].to_owned(),
                position: text.offset_to_position(base.start_byte()),
                qualified,
            })
        })
        .collect()
}

struct Source {
    text: Rope,
    code: String,
    tree: Tree,
}

impl Source {
    fn parse(text: Rope) -> Option<Self> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .ok()?;
        let code = text.to_string();
        let tree = parser.parse(&code, None)?;
        Some(Self { text, code, tree })
    }

    fn class_at(&self, position: Position) -> Option<Node<'_>> {
        if position.line as usize >= self.text.lines_len() {
            return None;
        }
        let start = self.text.position_to_offset(&position);
        let name = self
            .tree
            .root_node()
            .named_descendant_for_byte_range(start, start.checked_add(1)?)?;
        let class = name.parent()?;
        (class.kind() == "class_definition" && class.child_by_field_name("name") == Some(name))
            .then_some(class)
    }

    // Simple local bases also work when the language server is offline.
    fn local_base(&self, base: &Base) -> Option<Position> {
        if base.qualified {
            return None;
        }
        let mut walk = self.tree.walk();
        self.tree
            .root_node()
            .named_children(&mut walk)
            .take_while(|node| node.start_position().row < base.position.line as usize)
            .filter_map(|node| {
                let class = node.child_by_field_name("definition").unwrap_or(node);
                let name = class.child_by_field_name("name")?;
                (class.kind() == "class_definition" && self.code[name.byte_range()] == base.name)
                    .then(|| self.text.offset_to_position(name.start_byte()))
            })
            .last()
    }
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct ClassId {
    uri: String,
    position: Position,
}

async fn definition(client: &Ty, buffer: &Rope, uri: &str, base: &Base) -> Option<ClassId> {
    let response: GotoDefinitionResponse = client
        .request_at(
            "textDocument/definition",
            buffer.clone(),
            Some(base.position),
            Some(uri.to_owned()),
        )
        .await
        .ok()?;
    let location = match response {
        GotoDefinitionResponse::Scalar(location) => location,
        GotoDefinitionResponse::Array(items) => items.into_iter().next()?,
        GotoDefinitionResponse::Link(items) => {
            let link = items.into_iter().next()?;
            return Some(ClassId {
                uri: link.target_uri.as_str().into(),
                position: link.target_selection_range.start,
            });
        }
    };
    Some(ClassId {
        uri: location.uri.as_str().into(),
        position: location.range.start,
    })
}

async fn load(uri: &str) -> Option<Source> {
    let path = Url::parse(uri).ok()?.to_file_path().ok()?;
    if !matches!(path.extension()?.to_str()?, "py" | "pyi" | "pyw")
        || !smol::fs::metadata(&path).await.ok()?.is_file()
    {
        return None;
    }
    let code = smol::fs::read_to_string(path).await.ok()?;
    Source::parse(Rope::from(code.as_str()))
}

pub(super) async fn suggestions(
    context: &mut MethodContext,
    text: &Rope,
    client: Option<&Ty>,
) -> Vec<CompletionItem> {
    if context.bases.is_empty() {
        return vec![];
    }
    let Some(current) = Source::parse(text.clone()) else {
        return vec![];
    };
    let uri = client.map_or("", |client| client.uri.as_str()).to_owned();
    let mut sources = HashMap::from([(uri.clone(), current)]);
    let mut classes = HashMap::new();
    let mut parents = vec![Vec::new()];
    let mut methods = vec![Vec::new()];
    let mut queue = VecDeque::from([(0, uri, context.bases.clone())]);
    let mut remaining = 64;
    while let Some((child, uri, bases)) = queue.pop_front() {
        for base in bases {
            // Bound work on cyclic or unusually large inheritance graphs.
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            let resolved = match client {
                Some(client) => definition(client, text, &uri, &base).await,
                None => None,
            };
            let Some(id) = resolved.or_else(|| {
                Some(ClassId {
                    uri: uri.clone(),
                    position: sources.get(&uri)?.local_base(&base)?,
                })
            }) else {
                continue;
            };
            if let Some(&index) = classes.get(&id) {
                parents[child].push(index);
                continue;
            }
            if !sources.contains_key(&id.uri) {
                let Some(source) = load(&id.uri).await else {
                    continue;
                };
                sources.insert(id.uri.clone(), source);
            }
            let source = &sources[&id.uri];
            let Some(class) = source.class_at(id.position) else {
                continue;
            };
            let index = methods.len();
            parents[child].push(index);
            parents.push(vec![]);
            methods.push(generate::methods(class, &source.code, context));
            queue.push_back((
                index,
                id.uri.clone(),
                self::bases(class, &source.code, &source.text),
            ));
            classes.insert(id, index);
        }
    }
    // Resolve shadowing before ranking so a concrete override takes precedence
    // over an abstract ancestor. Reserve final names for the snippet pass too.
    let mut result = Vec::new();
    for index in linearize(0, &parents, &mut HashMap::new()).unwrap_or_default() {
        for candidate in methods[index].drain(..) {
            if context.existing.insert(candidate.name)
                && let Some(suggestion) = candidate.suggestion
            {
                result.push(suggestion);
            }
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result.into_iter().map(|(_, item)| item).collect()
}

// Python's C3 merge: a base may precede its siblings only if it is not
// an ancestor waiting behind another base in any remaining chain.
fn linearize(
    index: usize,
    parents: &[Vec<usize>],
    memo: &mut HashMap<usize, Option<Vec<usize>>>,
) -> Option<Vec<usize>> {
    if let Some(known) = memo.get(&index) {
        return known.clone();
    }
    memo.insert(index, None);
    let mut chains = Vec::new();
    for &parent in &parents[index] {
        chains.push(linearize(parent, parents, memo)?);
    }
    chains.push(parents[index].clone());
    let mut order = vec![index];
    while chains.iter().any(|chain| !chain.is_empty()) {
        let next = chains
            .iter()
            .filter_map(|chain| chain.first().copied())
            .find(|candidate| {
                !chains
                    .iter()
                    .any(|chain| chain.iter().skip(1).any(|id| id == candidate))
            })?;
        order.push(next);
        for chain in &mut chains {
            if chain.first() == Some(&next) {
                chain.remove(0);
            }
        }
    }
    memo.insert(index, Some(order.clone()));
    Some(order)
}

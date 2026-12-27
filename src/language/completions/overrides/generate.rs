use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, TextEdit};
use tree_sitter::Node;

use super::MethodContext;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Abstract,
    Public,
    Internal,
    Special,
}

pub(super) struct Candidate {
    pub name: String,
    // A final method reserves its name without offering a completion.
    pub suggestion: Option<(Priority, CompletionItem)>,
}

pub(super) fn methods(class: Node, source: &str, context: &MethodContext) -> Vec<Candidate> {
    let Some(body) = class.child_by_field_name("body") else {
        return vec![];
    };
    let Some(name) = class.child_by_field_name("name") else {
        return vec![];
    };
    let mut walk = body.walk();
    body.named_children(&mut walk)
        .filter_map(|node| generate(node, &source[name.byte_range()], source, context))
        .collect()
}

fn generate(node: Node, owner: &str, source: &str, context: &MethodContext) -> Option<Candidate> {
    let method = node.child_by_field_name("definition").unwrap_or(node);
    if method.kind() != "function_definition" {
        return None;
    }
    let name = &source[method.child_by_field_name("name")?.byte_range()];
    let asynchronous = method.child(0)?.kind() == "async";
    if !super::super::matches_name(name, &context.prefix)
        || context.existing.contains(name)
        || (name.starts_with("__") && !name.ends_with("__"))
    {
        return None;
    }

    let mut decorator = None;
    let mut abstract_method = false;
    let mut walk = node.walk();
    for child in node
        .named_children(&mut walk)
        .filter(|n| n.kind() == "decorator")
    {
        let expr = child.named_child(0)?;
        let kind = source[expr.byte_range()].rsplit('.').next()?;
        match kind {
            "classmethod" | "staticmethod" | "property" => decorator = Some(kind),
            "abstractmethod" => abstract_method = true,
            "final" => {
                return Some(Candidate {
                    name: name.into(),
                    suggestion: None,
                });
            }
            "overload" | "setter" | "deleter" => return None,
            _ => (),
        }
    }
    if context.asynchronous && !asynchronous {
        return None;
    }
    let priority = if abstract_method {
        Priority::Abstract
    } else if name.starts_with("__") {
        Priority::Special
    } else if name.starts_with('_') {
        Priority::Internal
    } else {
        Priority::Public
    };
    let mut header = String::new();
    if let Some(kind) = decorator
        && !context.decorators.contains(kind)
    {
        header.push_str(&format!("@{kind}\n{}", context.indent));
    }
    if asynchronous {
        header.push_str("async ");
    }
    header.push_str("def ");
    header.push_str(name);
    if let Some(generics) = method.child_by_field_name("type_parameters") {
        header.push_str(&source[generics.byte_range()]);
    }
    let params = method.child_by_field_name("parameters")?;
    if params.has_error() {
        return None;
    }
    let mut args = Vec::new();
    let mut keywords = false;
    let mut skip_receiver = decorator != Some("staticmethod") && name != "__new__";
    let mut declarations = Vec::new();
    let mut walk = params.walk();
    for param in params.named_children(&mut walk).filter(|n| !n.is_extra()) {
        let declaration = &source[param.byte_range()];
        declarations.push(declaration);
        match declaration {
            "/" => continue,
            "*" => {
                keywords = true;
                continue;
            }
            _ => (),
        }
        // Extract only the binding, never commas or identifiers inside a
        // nested annotation/default. Forward keyword-only parameters by name.
        let binding = param
            .child_by_field_name("name")
            .or_else(|| param.named_child(0))
            .unwrap_or(param);
        let arg = &source[binding.byte_range()];
        if declaration.starts_with('*') {
            keywords = true;
            let stars = if declaration.starts_with("**") {
                "**"
            } else {
                "*"
            };
            args.push(format!("{stars}{}", arg.trim_start_matches('*')));
        } else if skip_receiver {
            skip_receiver = false;
        } else if keywords {
            args.push(format!("{arg}={arg}"));
        } else {
            args.push(arg.to_owned());
        }
    }
    header.push_str(&format!("({})", declarations.join(", ")));
    let result = method
        .child_by_field_name("return_type")
        .map(|n| &source[n.byte_range()]);
    if let Some(result) = result {
        header.push_str(&format!(" -> {result}"));
    }
    header.push(':');
    let body = if abstract_method || decorator == Some("staticmethod") {
        // A static method has no receiver for zero-argument super().
        "pass".to_owned()
    } else if decorator == Some("property") {
        format!("return super().{name}")
    } else {
        let ret = if name == "__init__" || result == Some("None") {
            ""
        } else {
            "return "
        };
        let wait = if asynchronous { "await " } else { "" };
        format!("{ret}{wait}super().{name}({})", args.join(", "))
    };
    let mut replacement = format!("{header}\n{}", context.body_indent);
    let start = replacement.len();
    replacement.push_str(&body);
    let end = replacement.len();
    let item = CompletionItem {
        label: name.into(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some(format!("Override {owner}")),
        documentation: Some(Documentation::String(format!(
            "```python\n{replacement}\n```"
        ))),
        data: Some(serde_json::json!({"pydeStops": [[start..end], [end..end]]})),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
            context.range,
            replacement,
        ))),
        ..Default::default()
    };
    Some(Candidate {
        name: name.into(),
        suggestion: Some((priority, item)),
    })
}

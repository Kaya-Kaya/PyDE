use std::collections::HashSet;

use super::overrides::{Base, bases};
use gpui_component::input::{Rope, RopeExt};

pub(super) struct MethodContext {
    pub prefix: String,
    pub indent: String,
    pub bases: Vec<Base>,
    pub decorators: HashSet<String>,
    pub body_indent: String,
    pub existing: HashSet<String>,
    pub range: lsp_types::Range,
    pub asynchronous: bool,
    receiver: Option<&'static str>,
}

impl MethodContext {
    pub fn detect(
        text: &Rope,
        offset: usize,
        line: &str,
        method_name: Option<usize>,
    ) -> Option<Self> {
        Self::parse(text, offset, line, false, method_name)
    }

    fn parse(
        text: &Rope,
        offset: usize,
        line: &str,
        after_open: bool,
        method_name: Option<usize>,
    ) -> Option<Self> {
        let statement = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - statement.len()];
        let asynchronous = statement.starts_with("async ");
        let prefix = statement
            .strip_prefix("async ")
            .unwrap_or(statement)
            .strip_prefix("def ")?
            .trim_start();
        if indent.is_empty()
            || (after_open && prefix.is_empty())
            || prefix.starts_with(|c: char| c.is_numeric())
            || !prefix.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            return None;
        }
        let row = text.offset_to_point(offset).row;
        let mut end = text.line_end_offset(row);
        let suffix = text.slice(offset..end).to_string();
        // Only replace a live snippet's untouched scaffold, never a user's body.
        if method_name == Some(offset - prefix.len()) && suffix.ends_with("(self):") {
            if !matches!(suffix.as_str(), "(self):" | "name(self):") || row + 1 >= text.lines_len()
            {
                return None;
            }
            let body = text.slice_line(row + 1).to_string();
            if body.trim_start() != "pass" || !body.starts_with(indent) {
                return None;
            }
            end = text.line_end_offset(row + 1);
        } else if !matches!(suffix.trim(), "" | "()" | "():" | ":") {
            return None;
        }

        // Parse a complete declaration in place of the unfinished line. Otherwise
        // Tree-sitter can put `def __` outside the class in an ERROR node.
        let start = offset - statement.len();
        let mut source = text.to_string();
        source.replace_range(start..end, "def __pyde_candidate__(): pass");
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .ok()?;
        let tree = parser.parse(&source, None)?;
        let method = tree
            .root_node()
            .named_descendant_for_byte_range(start, start + 3)?;
        if method.kind() != "function_definition" {
            return None;
        }
        let mut block = method.parent()?;
        let mut decorators = HashSet::new();
        let mut receiver = match prefix {
            "__new__" | "__init_subclass__" | "__class_getitem__" => Some("cls"),
            _ => Some("self"),
        };
        if block.kind() == "decorated_definition" {
            let mut walk = block.walk();
            for decorator in block
                .named_children(&mut walk)
                .filter(|n| n.kind() == "decorator")
            {
                let Some(expr) = decorator.named_child(0) else {
                    continue;
                };
                decorators.insert(
                    source[expr.byte_range()]
                        .trim_start_matches("builtins.")
                        .to_owned(),
                );
                match &source[expr.byte_range()] {
                    "staticmethod" | "builtins.staticmethod" => receiver = None,
                    "classmethod" | "builtins.classmethod" => receiver = Some("cls"),
                    _ => (),
                }
            }
            block = block.parent()?;
        }
        let class = block.parent()?;
        if block.kind() != "block" || class.kind() != "class_definition" {
            return None;
        }
        let class_indent = class.start_position().column;
        let unit = indent.get(class_indent..)?;
        if unit.is_empty() {
            return None;
        }
        let mut existing = HashSet::new();
        let mut walk = block.walk();
        for child in block.named_children(&mut walk) {
            let definition = child.child_by_field_name("definition").unwrap_or(child);
            if definition.kind() == "function_definition"
                && definition != method
                && let Some(name) = definition.child_by_field_name("name")
            {
                existing.insert(source[name.byte_range()].to_owned());
            }
        }
        Some(Self {
            prefix: prefix.to_owned(),
            indent: indent.to_owned(),
            bases: bases(class, &source, text),
            decorators,
            body_indent: format!("{indent}{unit}"),
            existing,
            asynchronous,
            receiver,
            range: lsp_types::Range::new(
                text.offset_to_position(start),
                text.offset_to_position(end),
            ),
        })
    }
}

pub(crate) fn method_receiver(text: &Rope, open: usize) -> Option<&'static str> {
    let start = text.line_start_offset(text.offset_to_point(open).row);
    let line = text.slice(start..open).to_string();
    MethodContext::parse(text, open, &line, true, None)?.receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(source: &str) -> Option<MethodContext> {
        let (before, after) = source.split_once('|').unwrap();
        let text = Rope::from(format!("{before}{after}").as_str());
        MethodContext::detect(&text, before.len(), before.lines().last().unwrap(), None)
    }

    #[test]
    fn requires_def_in_a_class_body() {
        for source in [
            "def __|",
            "class A:\n    __|",
            "class A:\n    # def __|",
            "class A:\n    def f(self):\n        def __|",
            "class A:\n    \"\"\"doc\n    def __|\n    \"\"\"",
            "class A:\n    def __|(self, custom): pass",
        ] {
            assert!(detect(source).is_none(), "{source}");
        }
    }

    #[test]
    fn detects_decorated_and_later_methods_in_the_same_class_only() {
        let context = detect("class Outer:\n  def __eq__(self, other): pass\n  class Inner:\n    @staticmethod\n    def __new__(cls): pass\n    def __|():\n    def __len__(self): pass").unwrap();
        assert_eq!(
            context.existing,
            HashSet::from(["__new__".into(), "__len__".into()])
        );
        assert_eq!(context.body_indent, "      ");
        let items = super::super::methods::suggestions(context);
        assert!(items.iter().any(|i| i.label == "__eq__"));
        assert!(
            !items
                .iter()
                .any(|i| matches!(i.label.as_str(), "__new__" | "__len__"))
        );
    }
}

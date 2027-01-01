use crate::snippets::Snippet;

// ty provides the bound signature in completion details. Parse the first
// overload as Python so nested types and default expressions stay intact.
pub(crate) fn call_arguments(detail: &str) -> Option<Snippet> {
    let signature = &detail[detail.find('(')?..];
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .ok()?;
    let source = format!("def f{signature}: pass");
    let tree = parser.parse(&source, None)?;
    let parameters = tree
        .root_node()
        .named_child(0)?
        .child_by_field_name("parameters")?;
    if parameters.has_error() {
        return None;
    }
    let mut keywords = false;
    let mut args = Vec::new();
    let mut walk = parameters.walk();
    for param in parameters.named_children(&mut walk) {
        let declaration = &source[param.byte_range()];
        if declaration.starts_with('*') {
            keywords = true;
            continue;
        }
        if declaration == "/" || param.child_by_field_name("value").is_some() {
            continue;
        }
        let binding = param.named_child(0).unwrap_or(param);
        if binding.kind() != "identifier" {
            return None;
        }
        let name = &source[binding.byte_range()];
        let key = if keywords {
            format!("{name}=")
        } else {
            String::new()
        };
        args.push(format!("{key}${{{}:{name}}}", args.len() + 1));
    }
    (!args.is_empty()).then(|| Snippet::expand(&format!("({})$0", args.join(", "))))
}

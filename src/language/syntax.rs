use gpui_component::highlighter::{GrammarConfig, LanguageRegistry};

pub(crate) fn init() {
    let grammar = GrammarConfig::new(
        "python",
        tree_sitter_python::LANGUAGE.into(),
        vec![],
        include_str!("python.scm"),
        "",
        "",
    );
    LanguageRegistry::singleton().register("python", &grammar);
}

#[test]
fn python_roles_use_the_rendered_theme() {
    use gpui_component::{
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::Rope,
    };
    let source = r#"@tools.register()
class Person:
    def greet(self, name: str, tags: dict[str, set[int]], *args, **kwargs) -> list[Person]:
        if name is not None and True:
            self.name = name
            self.show(f'Hi {name}')
        return [Person(), mod.Other(), list(), make()]
MAX_SIZE = 42
"#;
    tree_sitter::Query::new(
        &tree_sitter_python::LANGUAGE.into(),
        include_str!("python.scm"),
    )
    .unwrap();
    init();
    let mut highlighter = SyntaxHighlighter::new("python");
    let theme = HighlightTheme::default_dark();
    highlighter.update(None, &Rope::from(source), None);
    let styles = highlighter.styles(&(0..source.len()), &*theme);
    for (part, token, role) in [
        ("register", "register", "attribute"),
        ("class Person", "Person", "type"),
        ("greet", "greet", "function"),
        ("name: str", "name", "variable.special"),
        ("*args", "args", "variable.special"),
        ("**kwargs", "kwargs", "variable.special"),
        ("dict[", "dict", "type"),
        ("set[", "set", "type"),
        ("int]", "int", "type"),
        ("list[", "list", "type"),
        ("Person]", "Person", "type"),
        ("is not", "is", "keyword"),
        ("None", "None", "boolean"),
        ("self.name", "name", "property"),
        ("show", "show", "function"),
        ("Hi", "Hi", "string"),
        ("Person()", "Person", "type"),
        ("Other()", "Other", "type"),
        ("list()", "list", "type"),
        ("make()", "make", "function"),
        ("MAX_SIZE", "MAX_SIZE", "constant"),
        ("42", "42", "number"),
    ] {
        let byte = source.find(part).unwrap() + part.find(token).unwrap();
        let color = styles
            .iter()
            .find(|(r, _)| r.contains(&byte))
            .and_then(|(_, s)| s.color);
        assert_eq!(
            color,
            theme.style.syntax.style(role).unwrap().color,
            "{part}"
        );
    }
    for symbol in ["->", "=", "{name}"] {
        let byte = source.find(symbol).unwrap() + usize::from(symbol == "{name}");
        let color = styles
            .iter()
            .find(|(r, _)| r.contains(&byte))
            .and_then(|(_, s)| s.color);
        assert_eq!(color, None, "{symbol} should use the default foreground");
    }
}

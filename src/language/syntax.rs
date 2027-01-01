use super::markdown::{Heading, outline};
use gpui::{Context, Entity, HighlightStyle, SharedString, Task, Window};
use gpui_component::{
    highlighter::{GrammarConfig, LanguageRegistry, SyntaxHighlighter},
    input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
        InputHighlighterFactory, Rope, RopeExt,
    },
};
use std::{cell::RefCell, ops::Range, rc::Rc, time::Duration};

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

pub(crate) fn highlighter() -> InputHighlighterFactory {
    Rc::new(|language| {
        if !matches!(language, "python" | "markdown") {
            return None;
        }
        Some(Box::new(EditorHighlighter {
            syntax: Rc::new(RefCell::new(SyntaxHighlighter::new(language))),
            headings: None,
            pending: None,
        }))
    })
}

// Standalone Markdown uses the editor's incremental parse to group preview
// rows. Notebook cells continue to use the ordinary highlighter.
pub(crate) fn markdown_highlighter(
    syntax: Rc<RefCell<SyntaxHighlighter>>,
    headings: Entity<Rc<Vec<Heading>>>,
) -> InputHighlighterFactory {
    Rc::new(move |_| {
        Some(Box::new(EditorHighlighter {
            syntax: syntax.clone(),
            headings: Some(headings.clone()),
            pending: None,
        }))
    })
}

struct EditorHighlighter {
    syntax: Rc<RefCell<SyntaxHighlighter>>,
    headings: Option<Entity<Rc<Vec<Heading>>>>,
    pending: Option<Task<()>>,
}

fn tree_edit(edit: InputEdit) -> tree_sitter::InputEdit {
    let point = |p: gpui_component::input::Point| tree_sitter::Point::new(p.row, p.column);
    tree_sitter::InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: point(edit.start_position),
        old_end_position: point(edit.old_end_position),
        new_end_position: point(edit.new_end_position),
    }
}

impl InputHighlighter for EditorHighlighter {
    fn language(&self) -> SharedString {
        self.syntax.borrow().language().clone()
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.syntax.borrow().styles(range, resolver)
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.pending = None;
        let first = self.syntax.borrow().is_empty();
        let budget = Duration::from_millis(if first { 16 } else { 2 });
        if self
            .syntax
            .borrow_mut()
            .update(edit.map(tree_edit), text, Some(budget))
        {
            if let Some(headings) = &self.headings
                && let Some(tree) = self.syntax.borrow().tree()
            {
                headings.update(cx, |current, cx| {
                    *current = Rc::new(outline(tree, text));
                    cx.notify();
                });
            }
            return;
        }

        // A timed-out highlighter already holds the new text, so retry on a
        // fresh parser off the UI thread. Dropping the task cancels delivery.
        let syntax = self.syntax.clone();
        let language = self.language();
        let snapshot = text.clone();
        let headings = self.headings.clone();
        let needs_outline = headings.is_some();
        self.pending = Some(cx.spawn_in(window, async move |editor, cx| {
            if !first {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
            let (parsed, folds, sections) = cx
                .background_executor()
                .spawn(async move {
                    let mut parsed = SyntaxHighlighter::new(&language);
                    parsed.update(None, &snapshot, None);
                    let folds = parsed
                        .tree()
                        .filter(|_| folding && language == "python")
                        .map(|tree| super::folding::ranges(tree, &snapshot, 0..=usize::MAX))
                        .unwrap_or_default();
                    let sections = parsed
                        .tree()
                        .filter(|_| needs_outline)
                        .map(|tree| outline(tree, &snapshot));
                    (parsed, folds, sections)
                })
                .await;
            let _ = editor.update(cx, |editor, cx| {
                if editor.text() == parsed.text() {
                    *syntax.borrow_mut() = parsed;
                    if let (Some(headings), Some(sections)) = (headings, sections) {
                        headings.update(cx, |current, cx| {
                            *current = Rc::new(sections);
                            cx.notify();
                        });
                    }
                    editor.apply_highlighter_fold_candidates(folds, cx);
                }
            });
        }));
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        if let Some(((last, text), earlier)) = edits.split_last() {
            for (edit, snapshot) in earlier {
                self.syntax
                    .borrow_mut()
                    .edit_tree(Some(tree_edit(*edit)), snapshot);
            }
            self.update(Some(*last), text, folding, window, cx);
        }
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        if self.language() != "python" {
            return Vec::new();
        }
        self.syntax
            .borrow()
            .tree()
            .map(|tree| super::folding::ranges(tree, text, 0..=usize::MAX))
            .unwrap_or_default()
    }

    fn fold_ranges_for_edit(&self, range: Range<usize>, text: &Rope) -> Vec<FoldRange> {
        if self.language() != "python" {
            return Vec::new();
        }
        let rows = text.offset_to_point(range.start).row
            ..=text.offset_to_point(range.end.min(text.len())).row;
        self.syntax
            .borrow()
            .tree()
            .map(|tree| super::folding::ranges(tree, text, rows))
            .unwrap_or_default()
    }
}

#[test]
fn markdown_highlights_blocks_inline_content_and_python_fences() {
    use gpui_component::highlighter::HighlightTheme;
    init();
    let source = "# Title\n\nSome **bold** and `code`.\n\n```python\nreturn 42\n```\n";
    let mut syntax = SyntaxHighlighter::new("markdown");
    assert!(syntax.update(None, &Rope::from(source), None));
    let theme = HighlightTheme::default_dark();
    let styles = syntax.styles(&(0..source.len()), &*theme);
    let style = |token: &str| {
        let start = source.find(token).unwrap();
        &styles
            .iter()
            .find(|(range, _)| range.contains(&start))
            .unwrap()
            .1
    };
    assert_eq!(style("bold").font_weight, Some(gpui::FontWeight::BOLD));
    assert!(style("code").color.is_some());
    for (token, role) in [("Title", "title"), ("return", "keyword"), ("42", "number")] {
        assert_eq!(
            style(token).color,
            theme.style.syntax.style(role).unwrap().color,
            "{token}"
        );
    }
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

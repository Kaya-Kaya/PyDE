use super::{Workspace, bind_keys};
use crate::document::Document;
use gpui::{App, px};
use lsp_types::{Diagnostic, DiagnosticSeverity};

#[gpui::test]
fn gutter_click_toggles_breakpoint_and_tracks_insertions(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton::Left, point};
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("x = 1\nprint(x)");
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    let lines = |w: &Workspace, cx: &App| w.breakpoint_lines(cx);
    let click = |cx: &mut gpui::VisualTestContext, row| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = editor.read_with(cx, |e, _| e.row_bounds(row).unwrap());
        let pos = point(
            bounds.left() + super::breakpoints::WIDTH / 2.,
            bounds.center().y,
        );
        cx.simulate_mouse_down(pos, Left, Default::default());
        cx.simulate_mouse_up(pos, Left, Default::default());
    };
    click(cx, 1);
    assert_eq!(view.read_with(cx, lines), vec![2]);
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(0..0, cx)));
    cx.simulate_input("# before\n");
    assert_eq!(view.read_with(cx, lines), vec![3]);
    click(cx, 2);
    assert!(view.read_with(cx, lines).is_empty());
}

#[gpui::test]
fn enter_sends_console_input_without_editing_the_buffer(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (tx, rx) = smol::channel::bounded(2);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_document(Document::default(), window, cx);
        workspace.stdin = Some(tx);
        workspace.output = "Earlier output\nName: ".into();
        workspace
            .stdin_field
            .update(cx, |field, cx| field.focus(window, cx));
        workspace
    });
    cx.simulate_input("Ada");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    view.read_with(cx, |workspace, cx| {
        let previous = workspace.output_scroll.bounds_for_item(0).unwrap();
        let prompt = workspace.output_scroll.bounds_for_item(1).unwrap();
        let typed = workspace
            .stdin_field
            .read(cx)
            .range_to_bounds(&(0..3))
            .unwrap();
        assert_eq!(prompt.size.height, previous.size.height);
        assert_eq!(typed.top(), previous.bottom());
        assert_eq!(typed.bottom(), prompt.bottom());
    });
    cx.simulate_keystrokes("enter enter");
    assert_eq!(rx.try_recv().unwrap(), "Ada\n");
    assert_eq!(rx.try_recv().unwrap(), "\n");
    assert!(view.read_with(cx, |workspace, cx| {
        workspace.editor.read(cx).text().len() == 0
    }));
}

#[gpui::test]
fn drag_workspace_dividers(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton::Left, point};
    cx.update(gpui_component::init);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_document(Document::default(), window, cx);
        workspace.set_problems(vec![Diagnostic::default()], cx);
        workspace
    });
    cx.run_until_parked();
    let bounds = |workspace: &Workspace, _: &App| workspace.output_scroll.bounds();
    let initial = view.read_with(cx, bounds);
    let mut drag = |start, end| {
        cx.simulate_mouse_down(start, Left, Default::default());
        cx.simulate_mouse_move(end, Some(Left), Default::default());
        cx.simulate_mouse_up(end, Left, Default::default());
        cx.run_until_parked();
        view.read_with(cx, bounds)
    };
    let edge = point(initial.left() - px(2.), initial.center().y);
    let wider = drag(edge, edge - point(px(60.), px(0.)));
    assert!(wider.size.width > initial.size.width + px(40.));
    let edge = point(wider.center().x, wider.bottom() - px(2.));
    let shorter = drag(edge, edge - point(px(0.), px(60.)));
    assert!(shorter.size.height < wider.size.height - px(40.));

    // Editing clears GPUI's diagnostics before the next report arrives.
    cx.simulate_input("x");
    cx.update(|window, cx| {
        view.update(cx, |_, cx| cx.notify());
        window.draw(cx).clear(cx);
    });
    assert_eq!(view.read_with(cx, bounds).size.height, shorter.size.height);
    cx.update(|window, cx| {
        view.update(cx, |workspace, cx| workspace.set_problems(Vec::new(), cx));
        window.draw(cx).clear(cx);
    });
    assert!(view.read_with(cx, bounds).size.height > shorter.size.height);
}

#[gpui::test]
fn hover_tracks_both_halves_of_a_single_character(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("abc x");
    let editor = view.read_with(cx, |workspace, _| workspace.editor.clone());
    let draw = |cx: &mut gpui::VisualTestContext, starts: &[u32]| {
        cx.update(|window, cx| {
            let items = starts
                .iter()
                .map(|&col| Diagnostic {
                    range: lsp_types::Range::new(
                        lsp_types::Position::new(0, col),
                        lsp_types::Position::new(0, col + 1),
                    ),
                    severity: Some(DiagnosticSeverity::ERROR),
                    message: "Unknown name".into(),
                    ..Default::default()
                })
                .collect();
            view.update(cx, |workspace, cx| workspace.set_problems(items, cx));
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    };
    draw(cx, &[4]);
    let bounds = editor.read_with(cx, |editor, _| editor.range_to_bounds(&(4..5)).unwrap());
    let hovered = |view: &Workspace, _: &App| view.hovered_problem;
    for x in [bounds.left() + px(1.), bounds.right() - px(1.)] {
        cx.simulate_mouse_move(gpui::point(x, bounds.center().y), None, Default::default());
        assert_eq!(view.read_with(cx, hovered), Some(0));
    }
    draw(cx, &[0, 4]);
    assert_eq!(view.read_with(cx, hovered), Some(1));
    let highlights = |view: &Workspace, cx: &App| view.problem_highlight.get_ranges(cx);
    for (index, range) in [(0, 0..1), (1, 4..5)] {
        let row = view.read_with(cx, |view, _| {
            view.problems_scroll.bounds_for_item(index).unwrap()
        });
        cx.simulate_mouse_move(row.center(), None, Default::default());
        assert_eq!(view.read_with(cx, highlights), vec![range]);
    }
    cx.simulate_mouse_move(
        gpui::point(bounds.right() + px(4.), bounds.center().y),
        None,
        Default::default(),
    );
    assert_eq!(view.read_with(cx, hovered), None);
    assert!(view.read_with(cx, highlights).is_empty());
}

#[gpui::test]
fn option_arrows_move_lines_and_keep_the_selection(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |workspace, _| workspace.editor.clone());
    let source = "top\nπ = 1\nprint(π)\nlast\n";
    cx.simulate_input(source);
    let block = "π = 1\nprint(π)\n";
    cx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.set_selected_range_with_direction(4..4 + block.len(), true, cx)
        })
    });
    cx.simulate_keystrokes("alt-up alt-up");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.value().as_ref(), "π = 1\nprint(π)\ntop\nlast\n");
        assert_eq!(e.selections(), vec![(0..block.len(), true)]);
    });
    cx.simulate_keystrokes("alt-down alt-down alt-down");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.value().as_ref(), "top\nlast\nπ = 1\nprint(π)\n");
        assert_eq!(e.selected_text().to_string(), block);
    });
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(1..1, cx)));
    cx.simulate_keystrokes("alt-down");
    editor.read_with(cx, |e, _| {
        assert!(e.value().starts_with("last\ntop\n"));
        assert_eq!(e.cursor(), 6);
    });
}

#[gpui::test]
fn toggle_comments_preserves_selected_lines(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |workspace, _| workspace.editor.clone());
    let source = "if π:\n    print(π)\n\nnext_line";
    cx.simulate_input(source);
    cx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.set_selected_range(1..source.find("next_line").unwrap(), cx)
        })
    });
    let value = |e: &gpui_component::input::EditorState, _: &App| e.value().to_string();
    cx.simulate_keystrokes("cmd-/");
    assert_eq!(
        editor.read_with(cx, value),
        "# if π:\n#     print(π)\n\nnext_line"
    );
    cx.simulate_keystrokes("cmd-/");
    assert_eq!(editor.read_with(cx, value), source);
    cx.simulate_keystrokes("right cmd-/");
    assert!(editor.read_with(cx, value).ends_with("# next_line"));
}

#[gpui::test]
fn save_focused_editor(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.py");
    std::fs::write(&path, "x = 1\n").unwrap();
    let document = Document::open(&path).unwrap();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Workspace::with_document(document, window, cx));
    let dirty = |workspace: &Workspace, cx: &App| {
        workspace
            .document
            .is_dirty(workspace.editor.read(cx).text())
    };
    assert!(!view.read_with(cx, dirty));
    cx.simulate_keystrokes("a");
    assert!(view.read_with(cx, dirty));
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert!(!view.read_with(cx, dirty));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "ax = 1\n");
}

#[gpui::test]
fn opening_method_parameters_inserts_the_receiver(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    for (prefix, receiver) in [
        ("class A:\n    def greet", "self"),
        ("class A:\n    @property\n    def name", "self"),
        ("class A:\n    async def fetch", "self"),
        ("class A:\n    @classmethod\n    def create", "cls"),
        ("class A:\n    def __new__", "cls"),
        ("class A:\n    @staticmethod\n    def validate", ""),
        ("class A:\n    def f(self):\n        def helper", ""),
        ("def calculate", ""),
    ] {
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.set_value(prefix, window, cx);
                e.set_selected_range(prefix.len()..prefix.len(), cx);
            })
        });
        cx.simulate_input("(");
        editor.read_with(cx, |e, _| {
            assert_eq!(e.value().as_ref(), format!("{prefix}({receiver})"));
            assert_eq!(e.cursor(), prefix.len() + 1 + receiver.len());
        });
        cx.simulate_input(")");
        assert_eq!(
            editor.read_with(cx, |e, _| e.value().to_string()),
            format!("{prefix}({receiver})")
        );
    }
}

#[gpui::test]
fn inherited_method_forwards_arguments_and_selects_the_body(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    let source = "class Parent:\n    async def fetch(self, url: str, /, *args: int, timeout: int = 5, **kwargs) -> str: ...\n\nclass Child(Parent):\n    def fe";
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.set_value(source, window, cx);
            e.set_selected_range(source.len()..source.len(), cx);
        })
    });
    cx.simulate_input("t");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        let body = "return await super().fetch(url, *args, timeout=timeout, **kwargs)";
        assert!(e.value().ends_with(&format!("    async def fetch(self, url: str, /, *args: int, timeout: int = 5, **kwargs) -> str:\n        {body}")), "{}", e.value());
        assert_eq!(e.selected_text().to_string(), body);
    });
}

#[gpui::test]
fn class_method_completion_selects_body_and_undo_restores_prefix(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.simulate_input("class Person:\n    def");
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.completion_menu_state().open));
    for ch in ["_", "_", "e", "q"] {
        cx.simulate_input(ch);
    }
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(
            e.value().as_ref(),
            "class Person:\n    def __eq__(self, other: object) -> bool:\n        pass"
        );
        assert_eq!(e.selected_text().to_string(), "pass");
    });
    cx.simulate_keystrokes("tab");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selected_range(), e.text().len()..e.text().len())
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "class Person:\n    def __eq"
    );
}

#[gpui::test]
fn linked_comprehension_stops_edit_together_and_navigate(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.simulate_input("values = listcomp");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.value().as_ref(), "values = [item for item in items]");
        assert_eq!(e.selections().len(), 2);
    });
    cx.simulate_input("πx");
    cx.simulate_keystrokes("tab");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.value().as_ref(), "values = [πx for πx in items]");
        assert_eq!(e.selected_text().to_string(), "items");
    });
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(editor.read_with(cx, |e, _| e.selections().len()), 2);
    cx.simulate_keystrokes("tab tab");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selected_range(), e.text().len()..e.text().len())
    });
}

#[gpui::test]
fn loop_snippet_keeps_indentation_and_selects_each_stop(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.simulate_input("if ready:\n    forr");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(
            e.value().as_ref(),
            "if ready:\n    for i in range(n):\n        pass"
        );
        assert_eq!(e.selected_text().to_string(), "i");
    });
    cx.simulate_input("index");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        editor.read_with(cx, |e, _| e.selected_text().to_string()),
        "n"
    );
    cx.simulate_input("10");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        editor.read_with(cx, |e, _| e.selected_text().to_string()),
        "pass"
    );
    cx.simulate_keystrokes("escape");
    assert!(view.read_with(cx, |workspace, _| workspace.snippet.is_none()));
}

#[gpui::test]
fn tab_accepts_selection_then_indents(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |view, _| view.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let items = ["pow", "print"]
                .into_iter()
                .map(|label| lsp_types::CompletionItem {
                    label: label.into(),
                    ..Default::default()
                })
                .collect();
            editor.present_completion_items(0, "", items, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("down tab");
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), "print");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let value = editor.read_with(cx, |e, _| e.value().to_string());
    assert!(value.len() > 5 && value.trim() == "print");
    cx.simulate_keystrokes("backspace");
    assert_eq!(editor.read_with(cx, |e, _| e.text().len()), value.len() - 1);
    cx.simulate_keystrokes("enter tab tab backspace");
    let indent = editor.read_with(cx, |e, _| e.indent_tab_size().tab_size);
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().split('\n').next_back().unwrap().len()),
        indent
    );
    cx.simulate_keystrokes("backspace");
    assert!(editor.read_with(cx, |e, _| e.value().ends_with('\n')));
}

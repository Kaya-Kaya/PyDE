use super::{Workspace, bind_keys};
use crate::document::Document;
use gpui::{App, px};
use lsp_types::{Diagnostic, DiagnosticSeverity};

#[gpui::test]
fn markdown_outline_collapses_nested_sections_without_moving_caret(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "# A\n## Part\n### Child\n## Peer\n# B\n## Part\n### Other".into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let toggle = |cx: &mut gpui::VisualTestContext, selector| {
        let pos = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
    };
    assert!(cx.debug_bounds("outline-toggle-2").is_none());
    toggle(cx, "outline-toggle-1");
    assert!(cx.debug_bounds("markdown-heading-2").is_none());
    assert!(cx.debug_bounds("markdown-heading-3").is_some());
    assert!(cx.debug_bounds("markdown-heading-6").is_some());
    toggle(cx, "outline-toggle-0");
    assert!(cx.debug_bounds("markdown-heading-1").is_none());
    assert!(cx.debug_bounds("markdown-heading-4").is_some());
    toggle(cx, "outline-toggle-0");
    assert!(cx.debug_bounds("markdown-heading-2").is_none());
    toggle(cx, "outline-toggle-1");
    assert!(cx.debug_bounds("markdown-heading-2").is_some());
    assert_eq!(view.read_with(cx, |w, cx| w.editor.read(cx).cursor()), 0);
}

#[gpui::test]
fn markdown_outline_navigates_and_tracks_edits(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = format!("# Title\n\n{}## Section\n\nText", "body\n".repeat(150)).into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    let first = cx.debug_bounds("markdown-heading-0").unwrap();
    let section = cx.debug_bounds("markdown-heading-152").unwrap();
    assert!(first.left() >= editor.read_with(cx, |e, _| e.input_bounds().right()));
    cx.simulate_click(section.center(), Default::default());
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.cursor_position().line, 152);
        assert!(e.visible_row_range().unwrap().contains(&152));
    });
    cx.simulate_input("plain ");
    cx.run_until_parked();
    // Allow a timed-out incremental parse to complete on the background executor.
    cx.update(|_, cx| cx.background_executor().clone())
        .advance_clock(std::time::Duration::from_millis(160));
    cx.run_until_parked();
    view.read_with(cx, |w, cx| {
        let e = w.editor.read(cx);
        assert!(
            e.value().ends_with("plain ## Section\n\nText"),
            "{:?} {:?}",
            e.cursor_position(),
            e.value()
        );
        assert_eq!(w.markdown.as_ref().unwrap().headings.read(cx).len(), 1);
    });
    assert!(cx.debug_bounds("markdown-heading-152").is_none());
    assert!(cx.debug_bounds("markdown-heading-0").is_some());
    view.update_in(cx, |w, _, cx| {
        w.folder = Some(std::env::current_dir().unwrap());
        cx.notify();
    });
    cx.run_until_parked();
    let heading = cx.debug_bounds("markdown-heading-0").unwrap();
    let output = view.read_with(cx, |w, _| w.output_scroll.bounds());
    assert!(output.top() > heading.bottom() && output.size.height > px(0.));
}

#[gpui::test]
fn markdown_emphasis_shortcuts(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "one two café".into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-b");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "**one** two café"
    );
    cx.simulate_keystrokes("ctrl-i ctrl-b");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "*one* two café"
    );
    cx.simulate_keystrokes("ctrl-i");
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(0..7, cx)));
    cx.simulate_keystrokes("ctrl-b");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "**one two** café"
    );
    cx.simulate_keystrokes("ctrl-b");
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(13..13, cx)));
    cx.simulate_keystrokes("ctrl-i");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "one two *café*"
    );
}

#[gpui::test]
fn notebook_markdown_emphasis_shortcuts(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    doc.saved = r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"id":"md","cell_type":"markdown","metadata":{},"source":"one two"}]}"#.into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let pos = cx.debug_bounds("cell-markdown-0").unwrap().center();
    cx.simulate_click(pos, Default::default());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-editor-0").is_some());
    let editor = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).cell_editor(0)
    });
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(0..7, cx)));
    cx.simulate_keystrokes("ctrl-i ctrl-b");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "***one two***"
    );
    cx.simulate_keystrokes("ctrl-i ctrl-b");
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "one two"
    );
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-markdown-0").is_some());
}

#[gpui::test]
fn notebook_markdown_equations(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    let equations = (0..36)
        .map(|i| format!("$x_{{{i}}}+y=2$ "))
        .collect::<String>();
    doc.saved = serde_json::json!({
        "nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[
            {"id":"md","cell_type":"markdown","metadata":{},"source":equations},
            {"id":"result","cell_type":"code","metadata":{},"source":"","execution_count":1,
                "outputs":[{"output_type":"display_data","metadata":{},"data":{"text/markdown":"$$\n\\sqrt{x}\n$$"}}]}
        ]
    }).to_string().as_str().into();
    let (_view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("inline-math").is_some());
    assert!(cx.debug_bounds("display-math").is_some());
}

#[gpui::test]
fn notebook_markdown_leaves_code_and_prices_literal(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    doc.saved = serde_json::json!({
        "nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[
            {"id":"md","cell_type":"markdown","metadata":{},"source":"`$x$`, $5 and $10.\n\n```\n$$x$$\n```"}
        ]
    }).to_string().as_str().into();
    let (_view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("inline-math").is_none());
    assert!(cx.debug_bounds("display-math").is_none());
}

#[gpui::test]
fn notebook_cell_actions_keep_the_viewport_in_place(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    let cells: Vec<_> = (0..3).map(|i| serde_json::json!({
        "id": i.to_string(), "cell_type": "raw", "metadata": {}, "source": "line\n".repeat(100)
    })).collect();
    doc.saved = serde_json::json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":cells})
        .to_string()
        .into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let book = view.read_with(cx, |w, _| w.notebook.clone().unwrap());
    let scroll = book.read_with(cx, |b, _| b.scroll.clone());
    let first = book.read_with(cx, |b, _| b.cell_editor(0));
    scroll.scroll_by(px(240.));
    book.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let top = cx.debug_bounds("cell-editor-0").unwrap().top();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("cell-editor-0").unwrap().top(), top);
    cx.simulate_keystrokes("d d");
    cx.run_until_parked();
    assert_ne!(book.read_with(cx, |b, _| b.cell_editor(0)), first);
    assert_eq!(cx.debug_bounds("cell-editor-0").unwrap().top(), top);

    scroll.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(4.),
    });
    book.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let pos = if id == "delete-cell-0" {
            cx.debug_bounds("run-cell-0").unwrap().center()
        } else {
            let bounds = scroll.viewport_bounds();
            gpui::point(bounds.center().x, bounds.top() + px(10.))
        };
        cx.simulate_mouse_move(pos, None, Default::default());
        cx.run_until_parked();
        let pos = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
        assert_eq!(scroll.logical_scroll_top().item_ix, 0);
        assert_eq!(scroll.logical_scroll_top().offset_in_item, px(4.));
    };
    let original = book.read_with(cx, |b, _| b.cell_editor(0));
    for id in ["insert-code-0", "insert-markdown-0"] {
        click(cx, id);
        assert_eq!(book.read_with(cx, |b, _| b.cell_editor(1)), original);
        click(cx, "delete-cell-0");
        assert_eq!(book.read_with(cx, |b, _| b.cell_editor(0)), original);
    }

    // The last add bar is visible even when the new editor will be below the viewport.
    scroll.scroll_to_end();
    book.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let add = cx.debug_bounds("insert-markdown-2").unwrap().center();
    let before = cx.debug_bounds("cell-editor-1").unwrap().top();
    cx.simulate_click(add, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("cell-editor-1").unwrap().top(), before);
    cx.simulate_input("new");
    cx.run_until_parked();
    assert_eq!(
        book.read_with(cx, |b, cx| b.cell_editor(2).read(cx).value().to_string()),
        "new"
    );
}

#[gpui::test]
fn clicking_partially_visible_markdown_preserves_scroll(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    doc.saved = serde_json::json!({
        "nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[
            {"id":"first","cell_type":"raw","metadata":{},"source":"first"},
            {"id":"md","cell_type":"markdown","metadata":{},"source":"A paragraph.\n\n".repeat(80)}
        ]
    })
    .to_string()
    .as_str()
    .into();
    let (_view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let bounds = cx.debug_bounds("cell-markdown-1").unwrap();
    let position = bounds.origin + gpui::point(px(30.), px(20.));
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-300.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let top = cx.debug_bounds("cell-markdown-1").unwrap().top();
    assert!(top < bounds.top());
    cx.simulate_click(position, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("cell-markdown-1").unwrap().top(), top);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-editor-1").is_some());
}

#[gpui::test]
fn large_notebook_viewport(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    let cells:Vec<_>=(0..400).map(|i|serde_json::json!({"id":i.to_string(),"cell_type":"code","metadata":{},"source":format!("x = {i}\nprint(x)"),"outputs":[{"output_type":"stream","name":"stdout","text":format!("{i}\n")}],"execution_count":i})).collect();
    doc.saved = gpui_component::input::Rope::from(
        serde_json::json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":cells})
            .to_string()
            .as_str(),
    );
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let book = view.read_with(cx, |w, _| w.notebook.clone().unwrap());
    let first = book.read_with(cx, |b, _| b.cell_editor(0));
    assert!(cx.debug_bounds("cell-editor-399").is_none());
    let snapshot = book.update(cx, |b, cx| b.test_report_snapshot(cx));
    view.update(cx, |w, cx| {
        let mut report = super::DiagnosticSet::new(&snapshot.text);
        for i in 0..400 {
            let mut diagnostic = Diagnostic {
                range: lsp_types::Range::new(
                    lsp_types::Position::new(i * 3, 0),
                    lsp_types::Position::new(i * 3, 1),
                ),
                severity: Some(DiagnosticSeverity::ERROR),
                message: format!("Unresolved reference `missing_{i}`"),
                ..Default::default()
            };
            report.push(diagnostic.clone());
            diagnostic.range.start.line = 0;
            diagnostic.range.end.line = 0;
            book.read(cx).cell_editor(i as usize).update(cx, |e, cx| {
                e.diagnostics_mut().unwrap().push(diagnostic);
                cx.notify();
            });
        }
        w.update_problem_rows(Some(report), cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("problem-0").is_some());
    assert!(cx.debug_bounds("problem-399").is_none());
    let point = first.read_with(cx, |e, _| e.range_to_bounds(&(0..1)).unwrap().center());
    cx.simulate_mouse_move(point, None, Default::default());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |w, _| w.hovered_problem), Some(0));
    let scroll = book.read_with(cx, |b, _| b.scroll.clone());
    let height = scroll.bounds_for_item(0).unwrap().size.height;
    for _ in 0..4 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), -height * 3.)),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |w, _| w.hovered_problem), None);
        assert_eq!(
            view.read_with(cx, |w, _| w.problems_scroll.logical_scroll_top().item_ix),
            0
        );
    }
    cx.update(|_, cx| cx.background_executor().clone())
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |w, _| w.hovered_problem), Some(12));
    scroll.scroll_to(gpui::ListOffset::default());
    book.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    cx.simulate_input("#");
    cx.run_until_parked();
    let position = cx.debug_bounds("cell-editor-0").unwrap().center();
    for _ in 0..8 {
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-180.))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("cell-editor-1").is_none());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    cx.run_until_parked();
    cx.simulate_input("399");
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-editor-399").is_some());
    assert!(cx.debug_bounds("cell-editor-0").is_none());
    assert_eq!(
        first.read_with(cx, |e, _| e.value().to_string()),
        "#x = 0\nprint(x)"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.run_until_parked();
    assert_eq!(
        first.read_with(cx, |e, _| e.value().to_string()),
        "x = 0\nprint(x)"
    );
    view.update(cx, |w, cx| {
        super::scroll::reveal(&w.problems_scroll, 399);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("problem-399").is_some());
    assert!(cx.debug_bounds("problem-0").is_none());
}

#[gpui::test]
fn notebook_scrolls_over_wrapped_source_and_long_output(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Notebook);
    doc.saved = gpui_component::input::Rope::from(serde_json::json!({
        "nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{
            "id":"a","cell_type":"code","metadata":{},"source":"# word ".repeat(140),
            "outputs":[{"output_type":"stream","name":"stdout","text":"line\n".repeat(100)}],"execution_count":1
        }]
    }).to_string().as_str());
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).cell_editor(0)
    });
    let output = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("cell-output-0").unwrap();
    let source = cx.debug_bounds("cell-editor-0").unwrap();
    assert!(source.size.height > px(100.), "{source:?}");
    assert!(output(cx).size.height > px(1000.));
    for position in [
        source.origin + gpui::point(px(70.), px(14.)),
        output(cx).origin + gpui::point(px(40.), px(100.)),
    ] {
        let before = output(cx).top();
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-60.))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert!(
            output(cx).top() < before,
            "notebook did not scroll at {position:?}"
        );
        assert_eq!(editor.read_with(cx, |e, _| e.scroll_offset().y), px(0.));
    }
}

#[gpui::test]
fn notebook_code_actions_use_the_python_menu_and_edit_only_the_target_cell(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let doc = Document::untitled(crate::document::FileKind::Notebook);
    let (view, cx) =
        cx.add_window_view(move |window, cx| Workspace::with_document(doc, window, cx));
    cx.run_until_parked();
    cx.simulate_input("first = 42");
    cx.simulate_keystrokes("escape b");
    cx.run_until_parked();
    let controls = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).cell_controls(1)
    });
    let body = "print(first)\n".repeat(100);
    let source = format!("import os\n{body}");
    cx.update(|window, cx| {
        controls.update(cx, |controls, cx| {
            controls.editor.update(cx, |editor, cx| {
                editor.set_value(source.clone(), window, cx);
                editor.set_selected_range(2..2, cx);
            });
            controls.set_actions(
                crate::language::Actions::with_test_fix(source.as_str().into()),
                cx,
            );
        })
    });
    cx.run_until_parked();
    let bulb = cx.debug_bounds("code-actions").unwrap().center();
    cx.simulate_click(bulb, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("action-menu").is_some());
    // Scroll the action's source line behind the notebook toolbar while the
    // cell is still rendered, then bring it back into view.
    let scroll = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).scroll.clone()
    });
    let distance = bulb.y - scroll.viewport_bounds().top() + px(6.);
    let move_by = |cx: &mut gpui::VisualTestContext, delta| {
        scroll.scroll_by(delta);
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    };
    move_by(cx, distance);
    assert!(cx.debug_bounds("code-actions").is_none());
    assert!(cx.debug_bounds("action-menu").is_none());
    move_by(cx, -distance);
    assert!(cx.debug_bounds("code-actions").is_some());
    assert!(cx.debug_bounds("action-menu").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("action-menu").is_none());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-."
    } else {
        "ctrl-."
    });
    cx.run_until_parked();
    let menu = cx.debug_bounds("action-menu").unwrap().center();
    cx.simulate_click(menu, Default::default());
    cx.run_until_parked();
    view.read_with(cx, |w, cx| {
        let book = w.notebook.as_ref().unwrap().read(cx);
        assert_eq!(book.cell_editor(0).read(cx).value().as_ref(), "first = 42");
        assert_eq!(book.cell_editor(1).read(cx).value().as_ref(), body.as_str());
    });
}

#[gpui::test]
fn notebook_tab_completes_in_focused_cell_and_saves_local_edits(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cells.ipynb");
    let source = serde_json::json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[
        {"id":"a","cell_type":"code","execution_count":null,"metadata":{},"source":"π = 42","outputs":[]},
        {"id":"b","cell_type":"code","execution_count":null,"metadata":{},"source":"pr","outputs":[]}
    ]});
    std::fs::write(&path, source.to_string()).unwrap();
    let doc = Document::open(&path).unwrap();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).cell_editor(1)
    });
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.set_selected_range(2..2, cx);
            let items = ["property", "print"]
                .into_iter()
                .map(|label| lsp_types::CompletionItem {
                    label: label.into(),
                    kind: Some(lsp_types::CompletionItemKind::FUNCTION),
                    ..Default::default()
                })
                .collect();
            e.present_completion_items(0, "pr", items, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("down tab");
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "print()"
    );
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 6);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-/"
    } else {
        "ctrl-/"
    });
    cx.run_until_parked();
    cx.dispatch_action(super::Save);
    cx.run_until_parked();
    let saved: serde_json::Value =
        serde_json::from_str(&Document::open(&path).unwrap().saved.to_string()).unwrap();
    assert_eq!(saved["cells"][0], source["cells"][0]);
    assert_eq!(saved["cells"][1]["source"], "# print()");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z cmd-z"
    } else {
        "ctrl-z ctrl-z"
    });
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), "pr");
}

#[gpui::test]
fn markdown_list_continuations_keep_their_own_lines(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "Intro\n\n- first\n  second\n  third\n- last".into();
    let (_view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let item = cx.debug_bounds("markdown-preview-2").unwrap();
    let last = cx.debug_bounds("markdown-preview-5").unwrap();
    assert!(
        item.size.height >= last.size.height * 3.,
        "{item:?} {last:?}"
    );
}

#[gpui::test]
fn large_markdown_previews_each_scroll_frame_while_parse_is_pending(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "## Heading\n**Body** with `code`\n- item\n\n"
        .repeat(1000)
        .into();
    let (view, cx) = cx.add_window_view(move |w, cx| {
        let workspace = Workspace::with_document(doc, w, cx);
        // Hold the shared tree empty without relying on parser timing.
        workspace.editor.update(cx, |e, cx| {
            e.set_highlighter_factory(std::rc::Rc::new(|_| None), cx);
        });
        workspace
    });
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    for y in [0., 1359., 56023., 3040.] {
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.set_scroll_offset(gpui::point(px(0.), px(-y)), cx)
            });
            window.draw(cx).clear(cx);
            let state = editor.read(cx);
            let input = state.input_bounds().scale(window.scale_factor());
            let left = (state.text_bounds().unwrap().left() + state.text_origin_offset().unwrap())
                .scale(window.scale_factor())
                .round();
            let quads = window.painted_quads();
            for row in state.visible_row_range().unwrap().filter(|r| r % 4 != 3) {
                let b = state.row_bounds(row).unwrap().scale(window.scale_factor());
                let mid = b.center().y;
                if mid > input.top() && mid < input.bottom() {
                    assert!(
                        quads.iter().any(|q| q.bounds.left() == left
                            && q.bounds.right() == input.right()
                            && q.bounds.top() <= mid
                            && q.bounds.bottom() > mid),
                        "missing preview for row {row} at scroll offset {y}"
                    );
                }
            }
        });
    }
}

#[gpui::test]
fn markdown_preview_covers_partially_scrolled_rows(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "**text** [link](https://example.com)\n".repeat(200).into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            let height = e.line_height().unwrap();
            e.set_scroll_offset(gpui::point(px(0.), -height * 5.5), cx);
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let state = editor.read(cx);
        let input = state.input_bounds().scale(window.scale_factor());
        let left = (state.text_bounds().unwrap().left() + state.text_origin_offset().unwrap())
            .scale(window.scale_factor())
            .round();
        let quads = window.painted_quads();
        let covers = |y| {
            quads.iter().any(|q| {
                q.bounds.left() == left
                    && q.bounds.right() == input.right()
                    && q.bounds.top() < y
                    && q.bounds.bottom() > y
            })
        };
        assert!(covers(input.top()));
        assert!(covers(input.bottom()));
    });
}

#[gpui::test]
fn markdown_heading_source_tracks_size_and_clicks(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "intro\n## Heading\n".into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let preview = cx.debug_bounds("markdown-preview-1").unwrap();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let source = cx.debug_bounds("markdown-source-1").unwrap();
    assert_eq!(source.size.height, preview.size.height);
    let pos = source.origin + gpui::point(px(1.), source.size.height / 2.);
    cx.simulate_click(pos, Default::default());
    cx.simulate_input("#");
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |w, cx| w.editor.read(cx).value().to_string()),
        "intro\n### Heading\n"
    );
    assert!(cx.debug_bounds("markdown-source-1").unwrap().size.height < source.size.height);
}

#[gpui::test]
fn markdown_equation_fallback_stays_with_the_edited_block(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    let broken = r"\begin{notanenvironment}";
    assert!(crate::notebook::math::render_editing(broken).is_none());
    doc.saved = format!("$$x$$\n\n$${broken}$$").into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.run_until_parked();
    let before = cx.debug_bounds("editing-equation-0").unwrap();
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(2..3, cx)));
    cx.simulate_input(broken);
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("editing-equation-0"), Some(before));
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        format!("$${broken}$$\n\n$${broken}$$")
    );
    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("editing-equation-2").is_none());
    assert!(cx.debug_bounds("display-math").is_none());
}

#[gpui::test]
fn empty_display_math_stays_raw_until_typing(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "$$\n\n$$\nAfter".into();
    let (_view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    let check_empty = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        assert!(cx.debug_bounds("markdown-preview-0").is_none());
        assert!(cx.debug_bounds("markdown-preview-2").is_none());
        assert!(cx.debug_bounds("editing-equation-0").is_none());
        assert!(cx.debug_bounds("markdown-preview-3").is_some());
    };
    check_empty(cx);
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(cx.debug_bounds("editing-equation-0").is_some());
    cx.simulate_keystrokes("backspace");
    check_empty(cx);
}

#[gpui::test]
fn markdown_equation_preview_follows_edits_below_source(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let mut doc = Document::untitled(crate::document::FileKind::Markdown);
    doc.saved = "$$\nx\n$$\nAfter\n$$y$$\nEnd".into();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.run_until_parked();
    let check = |cx: &mut gpui::VisualTestContext| {
        let eq = cx.debug_bounds("editing-equation-0").unwrap();
        assert!(cx.debug_bounds("markdown-preview-0").is_none());
        editor.read_with(cx, |e, _| {
            assert_eq!(eq.top(), e.row_bounds(2).unwrap().bottom());
            assert!(eq.bottom() <= e.row_bounds(3).unwrap().top());
        });
        eq.size.height
    };
    let before = check(cx);
    cx.simulate_keystrokes("down");
    cx.simulate_input("\\frac{1}{2}");
    cx.run_until_parked();
    assert!(check(cx) > before);
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "$$\n\\frac{1}{2}x\n$$\nAfter\n$$y$$\nEnd"
    );
    cx.simulate_keystrokes("down down down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("editing-equation-0").is_none());
    let rendered = cx.debug_bounds("markdown-preview-0").unwrap();
    let middle = editor.read_with(cx, |e, _| e.row_bounds(1).unwrap().center().y);
    assert!((rendered.center().y - middle).abs() <= px(0.5));
    let single = cx.debug_bounds("editing-equation-4").unwrap();
    editor.read_with(cx, |e, _| {
        assert_eq!(single.top(), e.row_bounds(4).unwrap().bottom());
        assert!(single.bottom() <= e.row_bounds(5).unwrap().top());
    });
}

#[gpui::test]
fn standalone_markdown_follows_the_caret(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let source = "# Heading\n\nSome **bold** text\nAnother *line*\n\n$$\nx^2\n$$\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, source).unwrap();
    let doc = Document::open(&path).unwrap();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    assert!(cx.debug_bounds("markdown-preview-0").is_none());
    let heading = cx.debug_bounds("markdown-source-0").unwrap();
    assert!(heading.size.height > editor.read_with(cx, |e, _| e.line_height().unwrap()));
    assert!(cx.debug_bounds("markdown-preview-2").is_some());
    assert!(cx.debug_bounds("markdown-preview-5").is_some());
    let pos = cx.debug_bounds("markdown-preview-2").unwrap().origin + gpui::point(px(15.), px(6.));
    cx.simulate_mouse_move(pos, None, Default::default());
    cx.simulate_click(pos, Default::default());
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position().line), 2);
    assert!(cx.debug_bounds("markdown-preview-0").is_some());
    assert_eq!(
        cx.debug_bounds("markdown-preview-0").unwrap().size.height,
        heading.size.height
    );
    assert!(cx.debug_bounds("markdown-preview-2").is_none());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("markdown-preview-2").is_some());
    assert!(cx.debug_bounds("markdown-preview-3").is_none());
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), source);
    assert!(!view.read_with(cx, |w, cx| w.is_dirty(cx)));
    cx.simulate_input("edited");
    cx.run_until_parked();
    let edited = editor.read_with(cx, |e, _| e.value().to_string());
    assert_eq!(edited.replace("edited", ""), source);
    assert_ne!(edited, source);
    cx.dispatch_action(super::Save);
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(path).unwrap(), edited);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), source);
}

#[gpui::test]
fn first_save_as_markdown_previews_existing_lines(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.md");
    let (_view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("# Title\n\nBody");
    cx.dispatch_action(super::Save);
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    cx.run_until_parked();
    assert!(cx.debug_bounds("markdown-preview-0").is_some());
    assert!(cx.debug_bounds("markdown-preview-2").is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "# Title\n\nBody");
}

#[gpui::test]
fn markdown_documents_use_markdown_syntax(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Notes.MD");
    std::fs::write(&path, "# Heading\n\nSome **bold** text.").unwrap();
    for doc in [
        Document::untitled(crate::document::FileKind::Markdown),
        Document::open(&path).unwrap(),
    ] {
        let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
        cx.run_until_parked();
        view.read_with(cx, |w, cx| {
            assert_eq!(w.editor.read(cx).language_name().as_ref(), "markdown");
            assert!(w.python_editor.is_none());
        });
    }
}

#[gpui::test]
fn notebook_edits_round_trip_without_starting_a_kernel(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.ipynb");
    let source = serde_json::json!({"nbformat":4,"nbformat_minor":5,"metadata":{"custom":true},"cells":[
        {"id":"first","cell_type":"code","execution_count":3,"metadata":{},"source":["x = 1"],
         "outputs":[{"output_type":"stream","name":"stdout","text":"saved"}]}
    ]});
    std::fs::write(&path, source.to_string()).unwrap();
    let doc = Document::open(&path).unwrap();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("run-cell-0").is_some());
    cx.simulate_keystrokes("b");
    cx.run_until_parked();
    cx.simulate_input("# Notes");
    cx.simulate_keystrokes("escape m");
    cx.run_until_parked();
    let editor = view.read_with(cx, |w, cx| {
        w.notebook.as_ref().unwrap().read(cx).cell_editor(1)
    });
    assert_eq!(editor.read_with(cx, |e, _| e.language_name()), "markdown");
    assert!(view.read_with(cx, |w, cx| w.is_dirty(cx) && !w.running(cx)));
    cx.dispatch_action(super::Save);
    cx.run_until_parked();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["metadata"], source["metadata"]);
    assert_eq!(saved["cells"][0], source["cells"][0]);
    assert_eq!(saved["cells"][1]["cell_type"], "markdown");
    assert_eq!(saved["cells"][1]["source"][0], "# Notes");
    assert!(!view.read_with(cx, |w, cx| w.is_dirty(cx)));
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-editor-1").is_some());
    let run = cx.debug_bounds("run-cell-1").unwrap().center();
    cx.simulate_click(run, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("cell-editor-1").is_none());
    assert!(!view.read_with(cx, |w, cx| w.is_dirty(cx) || w.running(cx)));
    cx.simulate_keystrokes("d d");
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, cx| w.is_dirty(cx)));
}

#[gpui::test]
fn new_tab_centers_until_it_needs_to_scroll(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let (_, cx) = cx.add_window_view(|window, cx| super::Projects::new(None, vec![], window, cx));
    cx.run_until_parked();
    let bounds = |cx: &mut gpui::VisualTestContext| {
        (
            cx.debug_bounds("new-tab-page").unwrap(),
            cx.debug_bounds("new-tab-sections").unwrap(),
        )
    };
    let (page, content) = bounds(cx);
    assert!(page.size.height > content.size.height);
    assert!((page.center().y - content.center().y).abs() <= px(1.));
    cx.simulate_resize(gpui::size(px(800.), px(320.)));
    cx.run_until_parked();
    let (page, content) = bounds(cx);
    assert!(content.top() >= page.top() && content.bottom() > page.bottom());
    cx.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), -content.size.height)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(bounds(cx).1.bottom() <= page.bottom() + px(1.));
    cx.simulate_resize(gpui::size(px(800.), px(1000.)));
    cx.run_until_parked();
    let (page, content) = bounds(cx);
    assert!((page.center().y - content.center().y).abs() <= px(1.));
}

#[gpui::test]
fn project_new_tab_preferences_control_open_and_last_close(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".pyde")).unwrap();
    std::fs::write(
        root.join(".pyde/settings.toml"),
        "[editor]\nnew_tab_on_last_close = false\nnew_tab_on_project_open = false\n",
    )
    .unwrap();
    cx.update(|cx| crate::settings::folder(Some(&root), cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| super::Projects::new(Some(root), vec![], window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("empty-workspace").is_some());
    cx.dispatch_action(super::NewTab);
    cx.run_until_parked();
    cx.dispatch_action(super::CloseTab);
    cx.run_until_parked();
    assert!(cx.debug_bounds("empty-workspace").is_some());
    cx.update(|_, cx| cx.set_global(crate::settings::Settings::default()));
    cx.dispatch_action(super::NewTab);
    cx.run_until_parked();
    cx.dispatch_action(super::CloseTab);
    cx.run_until_parked();
    assert!(cx.debug_bounds("new-tab-page").is_some());
}

#[gpui::test]
fn sidebar_swipes_restore_project_buffers_and_ignore_momentum(cx: &mut gpui::TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent, TouchPhase, point};
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let roots = ["first", "second", "third"].map(|name| {
        let root = dir.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(root.join(".pyde")).unwrap();
        std::fs::write(
            root.join(".pyde/settings.toml"),
            "[sidebar]\nalways_open=true",
        )
        .unwrap();
        root
    });
    let path = roots[0].join("notes.txt");
    std::fs::write(&path, "original").unwrap();
    cx.update(|cx| crate::settings::folder(Some(&roots[0]), cx));
    let (projects, cx) = cx.add_window_view(|window, cx| {
        super::Projects::new(
            Some(roots[0].clone()),
            vec![Document::open(&path).unwrap()],
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let first = projects.read_with(cx, |p, _| p.current());
    assert!(cx.debug_bounds("new-tab-page").is_none());
    assert!(cx.debug_bounds("project-switcher").is_none());
    cx.simulate_input("edited ");
    let open = cx.debug_bounds("open-project").unwrap().center();
    cx.simulate_click(open, Default::default());
    cx.simulate_path_prompt_response(|_| Some(vec![roots[1].clone()]));
    cx.run_until_parked();
    let second = projects.read_with(cx, |p, _| p.current());
    assert_ne!(first, second);
    assert!(cx.debug_bounds("new-tab-page").is_some());
    assert!(cx.debug_bounds("project-switcher").is_some());
    projects.update(cx, |projects, cx| projects.finish_transition(cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("project-button-2").unwrap().size.width
            > cx.debug_bounds("project-button-1").unwrap().size.width
    );
    let swipe = |cx: &mut gpui::VisualTestContext, x: f32, y: f32, phase| {
        let position = cx.debug_bounds("file-tabs").unwrap().center();
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            touch_phase: phase,
            ..Default::default()
        });
        cx.run_until_parked();
        projects.read_with(cx, |p, _| p.current())
    };
    assert_eq!(swipe(cx, 60., 100., TouchPhase::Started), second);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), second);
    assert_eq!(swipe(cx, 10., 0., TouchPhase::Started), second);
    assert_eq!(swipe(cx, 10., 0., TouchPhase::Moved), second);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), second);
    assert_eq!(swipe(cx, 180., 0., TouchPhase::Started), second);
    assert_eq!(swipe(cx, -150., 0., TouchPhase::Moved), second);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), second);
    assert_eq!(swipe(cx, 55., 0., TouchPhase::Started), second);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), first);
    assert_eq!(
        first.read_with(cx, |tabs, cx| tabs
            .active_editor(cx)
            .read(cx)
            .value()
            .to_string()),
        "edited original"
    );
    assert_eq!(swipe(cx, -80., 0., TouchPhase::Moved), first);
    assert_eq!(swipe(cx, -180., 0., TouchPhase::Started), first);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), second);
    cx.simulate_click(open, Default::default());
    cx.simulate_path_prompt_response(|_| Some(vec![roots[2].clone()]));
    cx.run_until_parked();
    let third = projects.read_with(cx, |p, _| p.current());
    assert_ne!(third, second);
    assert_eq!(swipe(cx, 1000., 0., TouchPhase::Started), third);
    assert_eq!(swipe(cx, 1000., 0., TouchPhase::Moved), third);
    assert_eq!(swipe(cx, 0., 0., TouchPhase::Ended), second);
    assert_eq!(swipe(cx, 500., 0., TouchPhase::Moved), second);
    cx.simulate_click(open, Default::default());
    cx.simulate_path_prompt_response(|_| Some(vec![roots[0].clone()]));
    cx.run_until_parked();
    assert_eq!(projects.read_with(cx, |p, _| p.current()), first);
    let third_button = cx.debug_bounds("project-button-3").unwrap().center();
    cx.simulate_click(third_button, Default::default());
    cx.run_until_parked();
    assert_eq!(projects.read_with(cx, |p, _| p.current()), third);
    let close_project = if cfg!(target_os = "macos") {
        "cmd-shift-w"
    } else {
        "ctrl-shift-w"
    };
    cx.simulate_keystrokes(close_project);
    cx.run_until_parked();
    assert_eq!(projects.read_with(cx, |p, _| p.current()), second);
    cx.simulate_keystrokes(close_project);
    cx.run_until_parked();
    assert_eq!(projects.read_with(cx, |p, _| p.current()), first);
    cx.simulate_keystrokes(close_project);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(projects.read_with(cx, |p, _| p.current()), first);
    cx.simulate_keystrokes(close_project);
    cx.simulate_prompt_answer("Discard Changes and Close");
    cx.run_until_parked();
    assert!(cx.debug_bounds("new-tab-page").is_some());
    assert!(projects.read_with(cx, |p, cx| p.current().read(cx).project.is_none()));
}

#[gpui::test]
fn explorer_previews_without_switching_and_reopens_an_existing_tab(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    std::fs::create_dir(folder.join("nested")).unwrap();
    let docs = ["first.py", "second.py"].map(|name| {
        let path = folder.join(name);
        std::fs::write(&path, format!("# {name}")).unwrap();
        Document::open(&path).unwrap()
    });
    let (tabs, cx) = cx
        .add_window_view(move |window, cx| super::Tabs::without_services(docs.into(), window, cx));
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let pos = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
    };
    let first = tabs.read_with(cx, |t, cx| t.active_editor(cx));
    click(cx, "explorer-toggle");
    click(cx, "explorer-1-nested");
    assert!(cx.debug_bounds("explorer-0-first.py").is_some());
    click(cx, "explorer-up");
    click(cx, "explorer-1-second.py");
    assert!(cx.debug_bounds("file-preview").is_some());
    assert_eq!(first, tabs.read_with(cx, |t, cx| t.active_editor(cx)));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-explorer").is_none());
    assert_eq!(
        tabs.read_with(cx, |t, cx| t.active_editor(cx).read(cx).text().to_string()),
        "# second.py"
    );
    click(cx, "explorer-toggle");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-explorer").is_none());
}

#[gpui::test]
fn pinned_shortcuts_follow_sidebar_order_and_preserve_focus(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let docs = ["a.py", "b.py", "c.py"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, name).unwrap();
        Document::open(&path).unwrap()
    });
    let (tabs, cx) = cx
        .add_window_view(move |window, cx| super::Tabs::without_services(docs.into(), window, cx));
    cx.run_until_parked();
    let current = |cx: &mut gpui::VisualTestContext| {
        tabs.read_with(cx, |t, cx| t.active_editor(cx).read(cx).value().to_string())
    };
    let reveal = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_move(gpui::point(px(1.), px(155.)), None, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            tabs.update(cx, super::Tabs::finish_slide);
            window.draw(cx).clear(cx);
        });
    };
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let pos = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_mouse_move(pos, None, Default::default());
        cx.run_until_parked();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
    };
    reveal(cx);
    click(cx, "pin-tab-2");
    click(cx, "pin-tab-2");
    assert_eq!(current(cx), "a.py");
    click(cx, "pinned-tab-2");
    assert_eq!(current(cx), "b.py");
    cx.dispatch_action(super::NewTab);
    cx.run_until_parked();
    reveal(cx);
    click(cx, "pin-tab-2");
    click(cx, "Markdown");
    let replacement = tabs.read_with(cx, |t, cx| t.active_editor(cx));
    click(cx, "pinned-tab-2");
    assert_eq!(current(cx), "b.py");
    click(cx, "pinned-tab-3");
    assert!(tabs.read_with(cx, |t, cx| t.active_editor(cx) == replacement));
    reveal(cx);
    click(cx, "close-tab-2");
    let first = if cfg!(target_os = "macos") {
        "cmd-1"
    } else {
        "ctrl-1"
    };
    cx.simulate_keystrokes(first);
    cx.run_until_parked();
    assert_eq!(current(cx), "c.py");
    reveal(cx);
    click(cx, "pin-tab-0");
    assert!(cx.debug_bounds("pinned-tab-2").is_none());
    cx.simulate_keystrokes(first);
    cx.run_until_parked();
    assert_eq!(current(cx), "b.py");
    click(cx, "close-tab-0");
    assert!(cx.debug_bounds("pinned-tab-1").is_none());
}

#[gpui::test]
fn edge_tabs_preserve_edits_and_do_not_resize_the_editor(cx: &mut gpui::TestAppContext) {
    use gpui::point;
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let docs = ["a.py", "b.py", "a.py"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, name).unwrap();
        Document::open(&path).unwrap()
    });
    let (tabs, cx) = cx
        .add_window_view(move |window, cx| super::Tabs::without_services(docs.into(), window, cx));
    cx.run_until_parked();
    let first = tabs.read_with(cx, |tabs, cx| tabs.active_editor(cx));
    cx.simulate_input("# ");
    let bounds = first.read_with(cx, |e, _| e.input_bounds());
    let hover = |cx: &mut gpui::VisualTestContext, x| {
        cx.simulate_mouse_move(point(px(x), px(170.)), None, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            tabs.update(cx, super::Tabs::finish_slide);
            window.draw(cx).clear(cx);
        });
    };
    hover(cx, 8.);
    assert!(cx.debug_bounds("file-tabs").is_none());
    hover(cx, 1.);
    assert!(cx.debug_bounds("file-tabs").is_some());
    assert_eq!(bounds, first.read_with(cx, |e, _| e.input_bounds()));
    assert!(cx.debug_bounds("file-tab-2").is_none());
    let drag = |cx: &mut gpui::VisualTestContext, from, to| {
        let start = cx.debug_bounds(from).unwrap().center();
        let end = cx.debug_bounds(to).unwrap();
        let target = point(
            start.x,
            if start.y < end.top() {
                end.bottom() - px(4.)
            } else {
                end.top() + px(4.)
            },
        );
        let left = gpui::MouseButton::Left;
        cx.simulate_mouse_down(start, left, Default::default());
        cx.simulate_mouse_move(
            start + point(px(8.), px(0.)),
            Some(left),
            Default::default(),
        );
        cx.simulate_mouse_move(target, Some(left), Default::default());
        cx.simulate_mouse_up(target, left, Default::default());
        cx.run_until_parked();
    };
    drag(cx, "file-tab-0", "file-tab-1");
    assert_eq!(tabs.read_with(cx, |t, cx| t.active_editor(cx)), first);
    let top = cx.debug_bounds("file-tab-0").unwrap().center();
    cx.simulate_click(top, Default::default());
    cx.run_until_parked();
    assert_ne!(tabs.read_with(cx, |t, cx| t.active_editor(cx)), first);
    drag(cx, "file-tab-1", "file-tab-0");
    assert_ne!(tabs.read_with(cx, |t, cx| t.active_editor(cx)), first);
    for (index, id) in [(1, "file-tab-1"), (0, "file-tab-0")] {
        let pos = cx.debug_bounds(id).unwrap().center();
        assert!(pos.x > px(0.), "{pos:?}");
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
        assert_eq!(
            tabs.read_with(cx, |t, cx| t.active_editor(cx) == first),
            index == 0
        );
    }
    assert_eq!(first.read_with(cx, |e, _| e.text().to_string()), "# a.py");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.run_until_parked();
    assert_eq!(first.read_with(cx, |e, _| e.text().to_string()), "a.py");
    cx.update(|_, cx| {
        cx.global_mut::<crate::settings::Settings>()
            .new_tab_on_last_close = false;
    });
    let close = cx.debug_bounds("close-tab-1").unwrap().center();
    cx.simulate_click(close, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-tab-1").is_none());
    let close = cx.debug_bounds("close-tab-0").unwrap().center();
    cx.simulate_click(close, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-tab-0").is_none());
    hover(cx, 400.);
    assert!(cx.debug_bounds("file-tabs").is_none());
    assert!(cx.debug_bounds("empty-workspace").is_some());
    for counter in ["filter-Error", "filter-Warning", "filter-Info"] {
        assert!(cx.debug_bounds(counter).is_some());
    }
    hover(cx, 1.);
    assert!(cx.debug_bounds("file-tabs").is_some());
    assert!(cx.debug_bounds("file-tab-0").is_none());
    assert!(cx.debug_bounds("Python").is_none());
    let plus = cx.debug_bounds("new-tab").unwrap().center();
    cx.simulate_click(plus, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("new-tab-page").is_some());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-n"
    } else {
        "ctrl-n"
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-tab-1").is_some());
    for action in ["Python", "Jupyter", "Markdown"] {
        assert!(cx.debug_bounds(action).is_some());
    }
    let logo = cx.debug_bounds("new-tab-logo").unwrap();
    let size = cx.update(|_, cx| super::typography::interface(cx) * 10.);
    assert_eq!(logo.size, gpui::size(size, size));
    assert!(logo.bottom() < cx.debug_bounds("Python").unwrap().top());
    let create = cx.debug_bounds("Markdown").unwrap().center();
    cx.simulate_click(create, Default::default());
    cx.run_until_parked();
    hover(cx, 1.);
    assert!(cx.debug_bounds("new-tab-page").is_none());
    assert!(cx.debug_bounds("file-tab-1").is_some());
    assert!(cx.debug_bounds("file-tab-2").is_none());
    cx.update(|_, cx| {
        cx.global_mut::<crate::settings::Settings>()
            .new_tab_on_last_close = true;
    });
    for _ in 0..2 {
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            "ctrl-w"
        });
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("new-tab-page").is_some());
    assert!(cx.debug_bounds("file-tab-0").is_some());
    assert!(cx.debug_bounds("file-tab-1").is_none());
}

#[gpui::test]
fn notebook_find_and_replace_spans_cells_but_not_outputs(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search.ipynb");
    let source = serde_json::json!({"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[
        {"id":"a","cell_type":"code","source":"foo = 'foo'","metadata":{},"execution_count":1,"outputs":[{"output_type":"stream","name":"stdout","text":"foo"}]},
        {"id":"b","cell_type":"markdown","source":"# Foo","metadata":{}},
        {"id":"c","cell_type":"raw","source":"food foo","metadata":{}}
    ]});
    std::fs::write(&path, source.to_string()).unwrap();
    let doc = Document::open(&path).unwrap();
    let (view, cx) = cx.add_window_view(move |w, cx| Workspace::with_document(doc, w, cx));
    cx.run_until_parked();
    let book = view.read_with(cx, |w, _| w.notebook.clone().unwrap());
    let label =
        |cx: &mut gpui::VisualTestContext| book.read_with(cx, |book, cx| book.search_label(cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let below_cells =
        cx.debug_bounds("cell-editor-2").unwrap().bottom_left() + gpui::point(px(5.), px(72.));
    cx.simulate_click(below_cells, Default::default());
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-f"
    } else {
        "ctrl-h"
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("search-panel").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("search-panel").unwrap().top()
            > cx.debug_bounds("cell-editor-0").unwrap().bottom()
    );
    cx.simulate_input("foo");
    cx.run_until_parked();
    assert_eq!(label(cx), "1/5");
    for (key, expected) in [
        ("shift-enter", "5/5"),
        ("enter", "1/5"),
        ("enter", "2/5"),
        ("enter", "3/5"),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(label(cx), expected);
    }
    assert!(cx.debug_bounds("cell-editor-1").is_some());
    for name in ["Match whole word", "Toggle replace"] {
        let point = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    }
    cx.simulate_input("bar");
    cx.dispatch_action(gpui_component::input::ReplaceNext);
    cx.run_until_parked();
    assert_eq!(label(cx), "1/3");
    cx.dispatch_action(gpui_component::input::ReplaceAll);
    cx.run_until_parked();
    assert_eq!(label(cx), "0/0");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        cx.background_executor()
            .advance_clock(super::search::MOTION)
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("search-panel").is_none());
    cx.dispatch_action(super::Save);
    cx.run_until_parked();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(saved["cells"][0]["source"], "bar = 'bar'");
    assert_eq!(saved["cells"][0]["outputs"], source["cells"][0]["outputs"]);
    assert_eq!(saved["cells"][1]["source"], "# bar");
    assert_eq!(saved["cells"][2]["source"], "food bar");
}

#[gpui::test]
fn search_keys_navigate_and_replace_without_editing_the_query(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.simulate_input("var VAR variable");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    cx.run_until_parked();
    cx.simulate_input("var");
    cx.run_until_parked();
    let label =
        |e: &gpui_component::input::EditorState, _: &App| e.search_session().matcher.label();
    assert_eq!(editor.read_with(cx, label), "1/3");
    for (key, expected) in [
        ("enter", "2/3"),
        ("shift-enter", "1/3"),
        ("shift-enter", "3/3"),
        ("enter", "1/3"),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, label), expected);
    }
    for (button, expected) in [
        ("Match case", "1/2"),
        ("Match whole word", "1/1"),
        ("Toggle replace", "1/1"),
    ] {
        let point = cx.debug_bounds(button).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, label), expected);
    }
    cx.simulate_input("name");
    cx.dispatch_action(gpui_component::input::ReplaceNext);
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "name VAR variable"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |e, _| e.search_session().is_active()));
}

#[gpui::test]
fn definition_click_does_not_drag_back_to_the_call(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, Task, Window};
    use gpui_component::input::{DefinitionProvider, Rope};
    struct LocalDefinition;
    impl DefinitionProvider for LocalDefinition {
        fn definitions(
            &self,
            _: &Rope,
            _: usize,
            _: &mut Window,
            _: &mut App,
        ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
            let target = lsp_types::Range::new(
                lsp_types::Position::new(0, 4),
                lsp_types::Position::new(0, 8),
            );
            Task::ready(Ok(vec![lsp_types::LocationLink {
                origin_selection_range: None,
                target_uri: "file:///example.py".parse().unwrap(),
                target_range: target,
                target_selection_range: target,
            }]))
        }
    }
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("def show(): pass\nshow()");
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |state, _| {
            state.lsp_mut().definition_provider = Some(std::rc::Rc::new(LocalDefinition))
        });
        window.draw(cx).clear(cx);
    });
    let point = editor.read_with(cx, |state, _| {
        state.range_to_bounds(&(18..19)).unwrap().center()
    });
    let modifiers = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Default::default()
    };
    cx.simulate_mouse_move(point, None, modifiers);
    cx.run_until_parked();
    cx.simulate_mouse_down(point, Left, modifiers);
    cx.run_until_parked();
    let moved = point + gpui::point(px(1.), px(0.));
    cx.simulate_mouse_move(moved, Some(Left), Default::default());
    cx.simulate_mouse_up(moved, Left, Default::default());
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |state, _| state.selected_range()),
        4..8
    );
}

#[gpui::test]
fn gutter_and_shortcut_offer_an_undoable_fix(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let source = "import os\nprint('😀')";
    let (view, cx) = cx.add_window_view(|window, cx| {
        let w = Workspace::with_document(Document::default(), window, cx);
        w.python_editor
            .as_ref()
            .unwrap()
            .update(cx, |controls, cx| {
                controls.set_actions(crate::language::Actions::with_test_fix(source.into()), cx)
            });
        w.editor.update(cx, |e, cx| {
            e.set_value(source, window, cx);
            e.set_selected_range(2..2, cx);
        });
        w
    });
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.run_until_parked();
    let bulb = cx.debug_bounds("code-actions").unwrap().center();
    cx.simulate_click(bulb, Default::default());
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, cx| w.breakpoint_lines(cx).is_empty()));
    let initial = cx.debug_bounds("action-menu").unwrap();
    cx.update(|_, cx| {
        cx.global_mut::<crate::settings::Settings>()
            .interface_font_size = 18;
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let larger = cx.debug_bounds("action-menu").unwrap();
    assert!(larger.size.width > initial.size.width && larger.size.height > initial.size.height);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("action-menu").is_none());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-."
    } else {
        "ctrl-."
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("action-menu").is_some());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_string()),
        "print('😀')"
    );
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.text().to_string()), source);
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(2..2, cx)));
    cx.run_until_parked();
    let bulb = cx.debug_bounds("code-actions").unwrap().center();
    cx.simulate_click(bulb, Default::default());
    cx.run_until_parked();
    let action = cx.debug_bounds("action-menu").unwrap().center();
    cx.simulate_mouse_move(action, None, Default::default());
    cx.simulate_click(action, Default::default());
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_string()),
        "print('😀')"
    );
}

#[gpui::test]
fn python_folds_stay_on_headers_after_edits(cx: &mut gpui::TestAppContext) {
    use gpui_component::input::{EditorState, FoldRange};
    cx.update(gpui_component::init);
    let source = "def func():\n    a: int = 1\n    return a\n\n\nfor _ in range(num_rules):\n    filename, *depends = input().strip().split()\n    filename = filename[:-1]\n";
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut doc = Document::default();
        doc.saved = source.into();
        Workspace::with_document(doc, window, cx)
    });
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    let folds = |e: &EditorState, _: &App| e.fold_candidates().to_vec();
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, folds),
        [FoldRange::new(0, 3), FoldRange::new(5, 8)]
    );
    cx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            assert!(e.set_folded(5, true, cx));
            let start = source.find("return").unwrap();
            e.set_selected_range(start..start, cx);
        })
    });
    cx.simulate_input("a += 1\n    ");
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, folds),
        [FoldRange::new(0, 4), FoldRange::new(6, 9)]
    );
    cx.update(|_, cx| editor.update(cx, |e, cx| assert!(e.set_folded(6, false, cx))));
}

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
            bounds.left() + super::code_actions::GUTTER_WIDTH + super::breakpoints::WIDTH / 2.,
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
fn console_paste_sends_complete_lines_and_keeps_the_tail_editable(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (tx, rx) = smol::channel::bounded(1);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut w = Workspace::with_document(Document::default(), window, cx);
        w.stdin = Some(tx);
        w.stdin_field.update(cx, |f, cx| f.focus(window, cx));
        w
    });
    cx.simulate_input("Ax!");
    cx.update(|window, cx| {
        view.read(cx)
            .stdin_field
            .clone()
            .update(cx, |f, cx| f.set_selected_range(1..2, cx));
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("da\r\n\r\nBob\nZoë".into()));
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(rx.try_recv().unwrap(), "Ada\n\nBob\n");
    cx.simulate_input("?");
    cx.simulate_keystrokes("enter");
    assert_eq!(rx.try_recv().unwrap(), "Zoë?!\n");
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
fn resuming_clears_variables_while_accepting_input(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (tx, rx) = smol::channel::bounded(1);
    let (stdin, lines) = smol::channel::bounded(1);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_document(Document::default(), window, cx);
        workspace.debug_commands = Some(tx);
        workspace.stdin = Some(stdin);
        workspace.variables = Some(crate::python::Variables {
            rows: vec![crate::python::Variable {
                name: "Globals".into(),
                group: true,
                expanded: Some(true),
                ..Default::default()
            }],
            ..Default::default()
        });
        workspace
    });
    cx.run_until_parked();
    let next = cx.debug_bounds("Next").unwrap().center();
    cx.simulate_mouse_down(next, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_up(next, gpui::MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::python::DebugCommand::Resume { .. })
    ));
    assert!(cx.debug_bounds("Globals").is_none());
    assert!(cx.debug_bounds("add-watch").is_none());
    cx.simulate_input("Ada");
    cx.simulate_keystrokes("enter");
    assert_eq!(lines.try_recv().unwrap(), "Ada\n");
    assert!(view.read_with(cx, |w, _| w.variables.is_none()));
}

#[gpui::test]
fn double_click_edits_the_value_cell_without_expanding_the_row(cx: &mut gpui::TestAppContext) {
    use crate::python::{DebugCommand, Variable, Variables};
    cx.update(gpui_component::init);
    let snapshot = || Variables {
        rows: vec![Variable {
            name: "items".into(),
            type_name: "list".into(),
            value: "[1, 2]".into(),
            expanded: Some(false),
            editable: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let (tx, rx) = smol::channel::bounded(1);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_document(Document::default(), window, cx);
        workspace.debug_commands = Some(tx);
        workspace.variables = Some(snapshot());
        workspace
    });
    cx.run_until_parked();
    for action in ["escape", "expand", "enter"] {
        let bounds = cx.debug_bounds("value-0").unwrap();
        let position = bounds.center();
        cx.simulate_click(position, Default::default());
        assert!(rx.is_empty());
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv(),
            Ok(DebugCommand::BeginEdit { row: 0 })
        ));
        cx.update(|window, cx| {
            view.update(cx, |w, cx| {
                w.receive_variables(
                    Variables {
                        edit_value: Some("[1, 2]".into()),
                        ..snapshot()
                    },
                    window,
                    cx,
                )
            });
            window.draw(cx).clear(cx);
        });
        assert!(cx.debug_bounds("edit-value").unwrap().contains(&position));
        cx.simulate_input("42");
        if action == "expand" {
            cx.simulate_click(position, Default::default());
            assert!(rx.is_empty());
            assert!(cx.debug_bounds("edit-value").is_some());
            let name = gpui::point(bounds.left() - px(40.), position.y);
            cx.simulate_click(name, Default::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("edit-value").is_none());
            assert!(matches!(rx.try_recv(), Ok(DebugCommand::Toggle { row: 0 })));
            cx.update(|window, cx| {
                view.update(cx, |w, cx| w.receive_variables(snapshot(), window, cx));
            });
        } else if action == "escape" {
            cx.simulate_keystrokes("escape");
            assert!(rx.is_empty());
        } else {
            cx.simulate_keystrokes("enter");
            assert!(
                matches!(rx.try_recv(), Ok(DebugCommand::Edit {row: 0, expression}) if expression == "42")
            );
        }
        cx.run_until_parked();
    }
}

#[gpui::test]
fn exception_tabs_navigate_without_resuming(cx: &mut gpui::TestAppContext) {
    use crate::python::{DebugCommand, Pause};
    cx.update(gpui_component::init);
    let (tx, rx) = smol::channel::bounded(1);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut w = Workspace::with_document(Document::default(), window, cx);
        w.debug_commands = Some(tx);
        w
    });
    let source = "def fail():\n    1 / 0\nfail()";
    cx.simulate_input(source);
    let pause = |selected: usize| -> Pause {
        serde_json::from_value(serde_json::json!({
        "line": 2 + selected,
        "stack": {"selected": selected, "exception":{"kind":"ZeroDivisionError","message":"division by zero"},
            "frames":[{"name":"fail","line":2,"script":true,"file":"<untitled.py>","source":"1 / 0"},
                      {"name":"<module>","line":3,"script":true,"file":"<untitled.py>","source":"fail()"}]},
        "variables":{"rows":[]}
    })).unwrap()
    };
    cx.update(|window, cx| {
        view.update(cx, |w, cx| {
            w.receive_pause(pause(0), window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Next").is_none());
    assert!(cx.debug_bounds("Step").is_none());
    let banner = cx.debug_bounds("exception-message").unwrap();
    view.read_with(cx, |w, cx| {
        let editor = w.editor.read(cx);
        assert_eq!(banner.top(), editor.row_bounds(1).unwrap().bottom());
        assert!(banner.bottom() <= editor.row_bounds(2).unwrap().top());
    });
    for id in ["Call Stack", "frame-1"] {
        let point = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    }
    assert!(matches!(
        rx.try_recv(),
        Ok(DebugCommand::SelectFrame { index: 1 })
    ));
    cx.update(|window, cx| view.update(cx, |w, cx| w.receive_pause(pause(1), window, cx)));
    assert_eq!(view.read_with(cx, |w, _| w.execution_row), Some(2));
    cx.run_until_parked();
    assert!(cx.debug_bounds("frame-1").is_some());
    assert!(cx.debug_bounds("variables-list").is_none());
    for id in ["Variables", "frame-selector", "frame-option-0"] {
        let point = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    }
    assert!(matches!(
        rx.try_recv(),
        Ok(DebugCommand::SelectFrame { index: 0 })
    ));
    cx.update(|window, cx| view.update(cx, |w, cx| w.receive_pause(pause(0), window, cx)));
    assert_eq!(view.read_with(cx, |w, _| w.execution_row), Some(1));
    let point = cx.debug_bounds("Continue").unwrap().center();
    cx.simulate_click(point, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("exception-message").is_none());
    assert!(cx.debug_bounds("frame-selector").is_none());
    assert!(view.read_with(cx, |w, _| w.stack.frames.is_empty()));
}

#[gpui::test]
fn variables_fit_between_output_and_problems_only_while_debugging(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (tx, rx) = smol::channel::bounded(1);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_document(Document::default(), window, cx);
        workspace.set_problems(vec![Diagnostic::default()], cx);
        workspace.debug_commands = Some(tx);
        workspace.variables = Some(crate::python::Variables {
            rows: vec![
                crate::python::Variable {
                    name: "Locals".into(),
                    group: true,
                    expanded: Some(true),
                    ..Default::default()
                },
                crate::python::Variable {
                    name: "Globals".into(),
                    group: true,
                    expanded: Some(true),
                    ..Default::default()
                },
                crate::python::Variable {
                    name: "count".into(),
                    type_name: "int".into(),
                    value: "42".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        workspace
    });
    cx.run_until_parked();
    let table = cx.debug_bounds("variables-list").unwrap();
    let output = view.read_with(cx, |w, _| w.output_scroll.bounds());
    let problems = view.read_with(cx, |w, _| w.problems_scroll.viewport_bounds());
    assert!(table.size.height > px(0.));
    assert!(output.bottom() <= table.top() && table.bottom() <= problems.top());
    let globals = cx.debug_bounds("Globals").unwrap();
    assert!(cx.debug_bounds("Locals").unwrap().top() < globals.top());
    cx.simulate_mouse_down(
        globals.center(),
        gpui::MouseButton::Left,
        Default::default(),
    );
    cx.simulate_mouse_up(
        globals.center(),
        gpui::MouseButton::Left,
        Default::default(),
    );
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::python::DebugCommand::Toggle { row: 1 })
    ));
    cx.update(|window, cx| {
        view.update(cx, |w, cx| {
            w.clear_pause(cx);
            w.variables = Some(crate::python::Variables::default());
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds("Locals").is_none());
    let watch = cx.debug_bounds("add-watch").unwrap().center();
    cx.simulate_mouse_down(watch, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_up(watch, gpui::MouseButton::Left, Default::default());
    cx.run_until_parked();
    cx.simulate_input("count + 1");
    cx.simulate_keystrokes("enter");
    assert!(
        matches!(rx.try_recv(), Ok(crate::python::DebugCommand::Watch {expression}) if expression == "count + 1")
    );
    cx.update(|window, cx| {
        view.update(cx, |w, cx| {
            w.debug_commands = None;
            w.clear_pause(cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds("variables-list").is_none());
    assert!(view.read_with(cx, |w, _| w.output_scroll.bounds().size.height) > output.size.height);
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
fn scrolling_across_documentation_keeps_the_original_pane(cx: &mut gpui::TestAppContext) {
    check_documentation_scroll(cx, Document::default());
}

#[gpui::test]
fn scrolling_across_documentation_keeps_the_notebook_moving(cx: &mut gpui::TestAppContext) {
    check_documentation_scroll(cx, Document::untitled(crate::document::FileKind::Notebook));
}

fn check_documentation_scroll(cx: &mut gpui::TestAppContext, doc: Document) {
    use gpui::{ScrollDelta, ScrollEvent, TouchPhase, point};
    cx.update(gpui_component::init);
    let notebook = doc.is_notebook();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut w = Workspace::with_document(doc, window, cx);
        w.output = "output\n".repeat(300).into();
        w
    });
    let editor = view.read_with(cx, |w, cx| match &w.notebook {
        Some(book) => book.read(cx).cell_editor(0),
        None => w.editor.clone(),
    });
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.set_value("print(42)\n".repeat(300), window, cx)
        });
        window.draw(cx).clear(cx);
        editor.update(cx, |e, cx| {
            e.present_hover(
                180..185,
                lsp_types::Hover {
                    range: None,
                    contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                        kind: lsp_types::MarkupKind::Markdown,
                        value: "Long documentation.\n\n".repeat(100),
                    }),
                },
                cx,
            )
        });
    });
    cx.run_until_parked();
    let scroll = |cx: &mut gpui::VisualTestContext, position, touch_phase| {
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-18.))),
            touch_phase,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    let offset = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |e, _| {
            if notebook {
                e.input_bounds().top()
            } else {
                e.scroll_offset().y
            }
        })
    };
    let initial = offset(cx);
    let anchor = editor.read_with(cx, |e, _| e.range_to_bounds(&(180..185)).unwrap());
    let start = anchor.center();
    assert!(cx.debug_bounds("identifier-hover").unwrap().bottom() <= anchor.top());
    scroll(cx, start, TouchPhase::Started);
    for _ in 0..15 {
        if cx
            .debug_bounds("identifier-hover")
            .unwrap()
            .contains(&start)
        {
            break;
        }
        scroll(cx, start, TouchPhase::Moved);
    }
    assert!(
        cx.debug_bounds("identifier-hover")
            .unwrap()
            .contains(&start)
    );
    let first = offset(cx);
    assert!(first < initial);
    scroll(cx, start, TouchPhase::Moved);
    assert!(offset(cx) < first);
    // A second trackpad stroke at the same spot should keep scrolling
    // the document, even though the popup has flipped under the pointer.
    scroll(cx, start, TouchPhase::Ended);
    let after_end = offset(cx);
    assert!(
        cx.debug_bounds("identifier-hover")
            .unwrap()
            .contains(&start)
    );
    scroll(cx, start, TouchPhase::Started);
    assert!(offset(cx) < after_end);
    let popup = cx.debug_bounds("identifier-hover").unwrap().center();
    scroll(cx, popup, TouchPhase::Moved);
    let second = offset(cx);
    assert!(second < after_end);
    scroll(cx, popup, TouchPhase::Started);
    assert_eq!(offset(cx), second);
    if notebook {
        return;
    }
    let output = view.read_with(cx, |w, _| w.output_scroll.clone());
    scroll(cx, output.bounds().center(), TouchPhase::Started);
    let previous = output.offset().y;
    scroll(cx, popup, TouchPhase::Moved);
    assert!(output.offset().y < previous);
    assert_eq!(offset(cx), second);
}

#[gpui::test]
fn markdown_hover_stays_open_over_docs_and_closes_on_exit(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("print(42)");
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        editor.update(cx, |editor, cx| {
            editor.present_hover(
                0..5,
                lsp_types::Hover {
                    range: None,
                    contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                        kind: lsp_types::MarkupKind::Markdown,
                        value: "```python\nprint(value)\n```\n\nPrint a value.".into(),
                    }),
                },
                cx,
            )
        });
    });
    cx.run_until_parked();
    let popup = cx.debug_bounds("identifier-hover").unwrap();
    assert!(popup.size.width > px(60.) && popup.size.height > px(30.));
    cx.simulate_mouse_move(popup.center(), None, Default::default());
    assert!(cx.debug_bounds("identifier-hover").is_some());
    cx.simulate_mouse_move(
        popup.bottom_right() + gpui::point(px(5.), px(5.)),
        None,
        Default::default(),
    );
    cx.run_until_parked();
    assert!(cx.debug_bounds("identifier-hover").is_none());
}

#[gpui::test]
fn diagnostic_counters_filter_rows_without_changing_editor_ranges(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("abc");
    cx.update(|window, cx| {
        view.update(cx, |w, cx| {
            let items = [
                DiagnosticSeverity::ERROR,
                DiagnosticSeverity::WARNING,
                DiagnosticSeverity::INFORMATION,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, severity)| Diagnostic {
                severity: Some(severity),
                message: format!("Diagnostic {i}"),
                range: lsp_types::Range::new(
                    lsp_types::Position::new(0, i as u32),
                    lsp_types::Position::new(0, i as u32 + 1),
                ),
                ..Default::default()
            })
            .collect();
            w.set_problems(items, cx);
        });
        window.draw(cx).clear(cx);
    });
    for (row, filter) in [
        ("problem-0", "filter-Error"),
        ("problem-1", "filter-Warning"),
        ("problem-2", "filter-Info"),
    ] {
        assert!(cx.debug_bounds(row).is_some());
        let point = cx.debug_bounds(filter).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds(row).is_none());
    }
    assert_eq!(
        view.read_with(cx, |w, cx| w.editor.read(cx).diagnostics().unwrap().len()),
        3
    );
    let point = cx.debug_bounds("filter-Info").unwrap().center();
    cx.simulate_click(point, Default::default());
    cx.run_until_parked();
    let row = cx.debug_bounds("problem-2").unwrap().center();
    cx.simulate_click(row, Default::default());
    assert_eq!(view.read_with(cx, |w, cx| w.editor.read(cx).cursor()), 2);
}

#[gpui::test]
fn diagnostic_details_toggle_without_navigating(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("value");
    cx.update(|window, cx| {
        view.update(cx, |w, cx| {
            let diagnostic = Diagnostic {
                message: "Invalid value\n\ninfo: Use `int`.\ninfo: Another note.".into(),
                severity: Some(DiagnosticSeverity::ERROR),
                ..Default::default()
            };
            w.set_problems(vec![diagnostic], cx);
        });
        window.draw(cx).clear(cx);
    });
    for expanded in [true, false] {
        let point = cx.debug_bounds("diagnostic-details-0").unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
        view.read_with(cx, |w, cx| {
            assert_eq!(w.expanded_details.contains(&0), expanded);
            assert_eq!(w.editor.read(cx).cursor(), 5);
        });
    }
}

#[gpui::test]
fn overlapping_squiggles_and_hover_prioritize_severity(cx: &mut gpui::TestAppContext) {
    use gpui_component::highlighter::DiagnosticSeverity::{Error, Info, Warning};
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("abcdefghij");
    cx.update(|window, cx| {
        let diagnostic = |start, end, severity| Diagnostic {
            range: lsp_types::Range::new(
                lsp_types::Position::new(0, start),
                lsp_types::Position::new(0, end),
            ),
            severity: Some(severity),
            ..Default::default()
        };
        view.update(cx, |w, cx| {
            w.set_problems(
                vec![
                    diagnostic(0, 10, DiagnosticSeverity::INFORMATION),
                    diagnostic(1, 9, DiagnosticSeverity::WARNING),
                    diagnostic(3, 7, DiagnosticSeverity::ERROR),
                    diagnostic(3, 8, DiagnosticSeverity::WARNING),
                    diagnostic(4, 6, DiagnosticSeverity::WARNING),
                ],
                cx,
            )
        });
        window.draw(cx).clear(cx);
    });
    let point = view.read_with(cx, |w, cx| {
        let editor = w.editor.read(cx);
        let spans: Vec<_> = editor
            .diagnostics()
            .unwrap()
            .iter()
            .map(|d| (d.range.clone(), d.severity))
            .collect();
        assert_eq!(
            spans,
            [
                (0..1, Info),
                (1..3, Warning),
                (3..7, Error),
                (7..9, Warning),
                (9..10, Info)
            ]
        );
        assert_eq!(
            w.last_problems
                .as_ref()
                .unwrap()
                .iter()
                .next()
                .unwrap()
                .range,
            0..10
        );
        editor.range_to_bounds(&(4..5)).unwrap().center()
    });
    cx.simulate_mouse_move(point, None, Default::default());
    assert_eq!(view.read_with(cx, |w, _| w.hovered_problem), Some(2));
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
#[ignore = "requires Ruff or uvx"]
fn save_formats_the_file_and_buffer_as_one_undoable_change(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    cx.update(|cx| cx.set_global(crate::settings::Settings::default()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.py");
    std::fs::write(&path, "π=1\r\nprint( π )\r\n").unwrap();
    let document = Document::open(&path).unwrap();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Workspace::with_document(document, window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(3..4, cx)));
    // Keep subprocess I/O outside GPUI's deterministic scheduler.
    let snapshot = editor.read_with(cx, |e, _| e.text().clone());
    let source = snapshot.to_string();
    let formatted = smol::block_on(crate::language::format_python(&path, &source, None)).unwrap();
    let edit = super::files::FormattedSave::new(snapshot, source, formatted);
    cx.update(|window, cx| view.update(cx, |w, cx| w.apply_format(edit, window, cx)));
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "π = 1\r\nprint(π)\r\n"
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.selected_text().to_string()),
        "1"
    );
    assert!(!view.read_with(cx, |w, cx| w.document.is_dirty(w.editor.read(cx).text())));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "π=1\nprint( π )\n"
    );
}

#[gpui::test]
fn changed_tab_size_applies_to_an_open_editor(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.update(|_, cx| {
        cx.set_global(crate::settings::Settings {
            tab_size_override: std::num::NonZeroU8::new(2),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    assert_eq!(
        view.read_with(cx, |w, cx| w.editor.read(cx).value().to_string()),
        "  "
    );
}

#[gpui::test]
fn plain_text_on_open_and_first_save(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext;
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("x=1\n");
    cx.simulate_keystrokes("cmd-s");
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    cx.run_until_parked();
    let check = |w: &Workspace, cx: &App| {
        let editor = w.editor.read(cx);
        assert_eq!(editor.language_name().as_ref(), "text");
        assert!(editor.lsp().completion_provider.is_none());
        assert!(w.client.is_none() && w.format_task.is_none() && w.last_problems.is_none());
        assert!(w.status.message.is_empty());
    };
    view.read_with(cx, check);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x=1\n");
    for counter in ["filter-Error", "filter-Warning", "filter-Info"] {
        assert!(cx.debug_bounds(counter).is_some());
    }
    let doc = Document::open(&path).unwrap();
    cx.update(|window, cx| {
        let plain = cx.new(|cx| Workspace::with_document(doc, window, cx));
        plain.update(cx, |w, cx| w.start_services(cx));
        check(plain.read(cx), cx);
    });
}

#[gpui::test]
fn save_focused_editor(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(|cx| {
        cx.set_global(crate::settings::Settings {
            format_on_save: false,
            ..Default::default()
        })
    });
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
    cx.simulate_input("y=2\n");
    assert!(view.read_with(cx, dirty));
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert!(!view.read_with(cx, dirty));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "y=2\nx = 1\n");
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
fn def_snippet_offers_overrides_and_replaces_the_whole_stub(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    let source = "class Base:\n    def greet(self, who): pass\nclass Child(Base):\n    de";
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.set_value(source, window, cx);
            e.set_selected_range(source.len()..source.len(), cx);
        })
    });
    cx.simulate_input("f");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selected_text().to_string(), "name");
        let menu = e.completion_menu_state();
        assert!(menu.items.iter().any(|i| i.label == "greet"));
        assert!(menu.items.iter().any(|i| i.label == "__eq__"));
    });
    cx.simulate_input("g");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert!(
            e.value()
                .ends_with("    def greet(self, who):\n        return super().greet(who)"),
            "{}",
            e.value()
        );
        assert_eq!(e.selected_text().to_string(), "return super().greet(who)");
    });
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
    assert!(view.read_with(cx, |w, cx| {
        w.python_editor
            .as_ref()
            .unwrap()
            .read(cx)
            .completion
            .is_some()
    }));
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
    assert!(view.read_with(cx, |w, cx| {
        w.python_editor.as_ref().unwrap().read(cx).snippet.is_none()
    }));
}

#[gpui::test]
fn editing_above_a_block_preserves_its_header_indent(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    for (before, key, after) in [
        ("|def f():\n    pass", "enter", "\ndef f():\n    pass"),
        (
            "    \n|def f():\n    pass",
            "backspace",
            "def f():\n    pass",
        ),
        (
            "if x:\n    |if y:\n        pass",
            "enter",
            "if x:\n    \n    if y:\n        pass",
        ),
        (
            "if x:\n  |  if y:\n        pass",
            "enter",
            "if x:\n  \n    if y:\n        pass",
        ),
        (
            "if x:\n  |if y:\n    pass",
            "backspace",
            "if x:\nif y:\n    pass",
        ),
        (
            "if x:\n    \n|    if y:\n        pass",
            "backspace",
            "if x:\n    if y:\n        pass",
        ),
        ("if x:|\n    pass", "enter", "if x:\n    \n    pass"),
    ] {
        let cursor = before.find('|').unwrap();
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.set_value(before.replace('|', ""), window, cx);
                e.set_selected_range(cursor..cursor, cx);
            })
        });
        cx.simulate_keystrokes(key);
        assert_eq!(
            editor.read_with(cx, |e, _| e.value().to_string()),
            after,
            "{key} at {before:?}"
        );
    }
}

#[gpui::test]
fn tab_replaces_literal_and_auto_import_prefixes(cx: &mut gpui::TestAppContext) {
    use gpui_component::input::RopeExt;
    use lsp_types::{CompletionItem, Range, TextEdit};
    cx.update(gpui_component::init);
    cx.update(bind_keys);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    for (source, prefix, label, insert, expected) in [
        ("f(\"ap\")", "ap", "apple", "apple", "f(\"apple\")"),
        (
            "Pat",
            "Pat",
            "Path (import pathlib)",
            "Path",
            "from pathlib import Path\nPath",
        ),
    ] {
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.set_value(source, window, cx);
                let start = source.find(prefix).unwrap();
                let cursor = start + prefix.len();
                e.set_selected_range(cursor..cursor, cx);
                let mut item = CompletionItem {
                    label: label.into(),
                    insert_text: Some(insert.into()),
                    additional_text_edits: (insert == "Path").then(|| {
                        vec![TextEdit::new(
                            Range::default(),
                            "from pathlib import Path\n".into(),
                        )]
                    }),
                    ..Default::default()
                };
                crate::language::replace_prefix(
                    &mut item,
                    Range::new(
                        e.text().offset_to_position(start),
                        e.text().offset_to_position(cursor),
                    ),
                );
                e.present_completion_items(start, prefix, vec![item], cx);
            });
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), expected);
    }
}

#[gpui::test]
fn completion_docs_follow_selection_and_mouse_acceptance(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.lsp_mut().completion_menu.max_width = window.bounds().size.width;
            let items = ["first", "second"]
                .into_iter()
                .map(|label| lsp_types::CompletionItem {
                    label: label.into(),
                    documentation: (label == "second").then(|| {
                        lsp_types::Documentation::String("Example\n\n>>> second()\n42".into())
                    }),
                    ..Default::default()
                })
                .collect();
            e.present_completion_items(0, "", items, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("completion-docs").is_none());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let row = cx.debug_bounds("completion-row-1").unwrap();
    let docs = cx.debug_bounds("completion-docs").unwrap();
    assert!(docs.top() >= row.bottom() && docs.size.height > row.size.height);
    cx.simulate_click(row.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), "second");
    assert!(cx.debug_bounds("completion-docs").is_none());
}

#[gpui::test]
fn tab_fills_required_arguments_and_navigates_them(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.set_value("π = se", window, cx);
            e.set_selected_range(7..7, cx);
            let item = lsp_types::CompletionItem {
                label: "send".into(),
                kind: Some(lsp_types::CompletionItemKind::FUNCTION),
                detail: Some(
                    "def send(data: dict[str, int], timeout=5, *, target: str, **kwargs) -> None"
                        .into(),
                ),
                ..Default::default()
            };
            e.present_completion_items(5, "se", vec![item], cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let selected = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |e, _| e.selected_text().to_string())
    };
    assert_eq!(
        editor.read_with(cx, |e, _| e.value().to_string()),
        "π = send(data, target=target)"
    );
    assert_eq!(selected(cx), "data");
    cx.simulate_input("payload");
    cx.simulate_keystrokes("tab");
    assert_eq!(selected(cx), "target");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(selected(cx), "payload");
    cx.simulate_keystrokes("tab tab");
    editor.read_with(cx, |e, _| assert_eq!(e.cursor(), e.text().len()));
}

#[gpui::test]
fn tab_completes_calls_without_duplicating_parentheses_or_calling_imports(
    cx: &mut gpui::TestAppContext,
) {
    use gpui_component::RopeExt;
    use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, TextEdit};
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|w, cx| Workspace::with_document(Document::default(), w, cx));
    let editor = view.read_with(cx, |w, _| w.editor.clone());
    for (source, key, expected) in [
        ("π.up", "tab", "π.upper()"),
        ("π.up(value)", "tab", "π.upper(value)"),
        ("from helpers import up", "tab", "from helpers import upper"),
        ("π.up", "enter", "π.upper"),
    ] {
        let start = source.find("up").unwrap();
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.set_value(source, window, cx);
                e.set_selected_range(start + 2..start + 2, cx);
                let range = lsp_types::Range::new(
                    e.text().offset_to_position(start),
                    e.text().offset_to_position(start + 2),
                );
                let item = CompletionItem {
                    label: "upper".into(),
                    kind: Some(CompletionItemKind::METHOD),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                        range,
                        "upper".into(),
                    ))),
                    ..Default::default()
                };
                e.present_completion_items(start, "up", vec![item], cx);
            });
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, _| e.value().to_string()), expected);
    }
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

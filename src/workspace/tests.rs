use super::{Workspace, bind_keys};
use crate::document::Document;
use gpui::{App, px};
use lsp_types::{Diagnostic, DiagnosticSeverity};

#[gpui::test]
fn hover_tracks_both_halves_of_a_single_character(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| Workspace::with_document(Document::default(), window, cx));
    cx.simulate_input("abc x");
    let editor = view.read_with(cx, |workspace, _| workspace.editor.clone());
    let draw = |cx: &mut gpui::VisualTestContext, starts: &[u32]| {
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let text = editor.text().clone();
                let set = editor.diagnostics_mut().unwrap();
                set.reset(&text);
                for &col in starts {
                    set.push(Diagnostic {
                        range: lsp_types::Range::new(
                            lsp_types::Position::new(0, col),
                            lsp_types::Position::new(0, col + 1),
                        ),
                        severity: Some(DiagnosticSeverity::ERROR),
                        message: "Unknown name".into(),
                        ..Default::default()
                    });
                }
                cx.notify();
            });
            view.update(cx, |_, cx| cx.notify());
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

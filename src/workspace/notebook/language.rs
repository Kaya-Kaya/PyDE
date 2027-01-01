use super::{Notebook, typography};
use crate::language::{
    Ty,
    notebook::{CellProvider, Snapshot},
};
use crate::workspace::problems::editor_diagnostics;
use gpui::{Context, Focusable, Task, Window};
use gpui_component::{
    highlighter::DiagnosticSet,
    input::{DefinitionProvider, RopeExt},
};
use lsp_types::{DiagnosticSeverity, Position};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

#[derive(Default)]
pub(super) struct Services {
    client: Option<Ty>,
    path: Option<PathBuf>,
    root: Option<PathBuf>,
    python: Option<PathBuf>,
    snapshot: Rc<RefCell<Rc<Snapshot>>>,
    reported: Option<Rc<Snapshot>>,
    hover_pause: Option<Task<()>>,
    check: Option<Task<()>>,
    definition: Option<Task<()>>,
}

impl Notebook {
    pub(in crate::workspace) fn pause_diagnostic_hover(&mut self, cx: &mut Context<Self>) {
        if self.services.reported.is_none() {
            return;
        }
        // Let the tracker resolve the stationary pointer once momentum stops.
        self.services.hover_pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |book, cx| {
                book.services.hover_pause = None;
                cx.notify();
            });
        }));
    }

    fn rebuild_snapshot(&mut self, cx: &gpui::App) -> Rc<Snapshot> {
        let snapshot = Rc::new(Snapshot::new(
            self.cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.code())
                .map(|(i, cell)| (i, cell.editor.read(cx).text().clone())),
        ));
        self.services.snapshot.replace(snapshot.clone());
        snapshot
    }

    #[cfg(test)]
    pub(in crate::workspace) fn test_report_snapshot(&mut self, cx: &gpui::App) -> Rc<Snapshot> {
        let snapshot = self.rebuild_snapshot(cx);
        self.services.reported = Some(snapshot.clone());
        snapshot
    }

    pub(in crate::workspace) fn connect(
        &mut self,
        path: Option<PathBuf>,
        root: Option<PathBuf>,
        python: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.services.path = path
            .map(|p| p.with_extension("ipynb.py"))
            .or_else(|| root.as_ref().map(|p| p.join("untitled.ipynb.py")));
        self.services.root = root;
        self.services.python = python;
        self.reconnect(cx);
    }

    pub(super) fn kernel_interpreter(&mut self, python: Option<PathBuf>, cx: &mut Context<Self>) {
        if python.is_some() && python != self.services.python && self.interpreter.is_none() {
            self.services.python = python;
            self.reconnect(cx);
        }
    }

    pub(super) fn reconnect(&mut self, cx: &mut Context<Self>) {
        let services = &mut self.services;
        services.client = Ty::start(
            services.path.as_deref(),
            services.root.as_deref(),
            self.interpreter.clone().or_else(|| services.python.clone()),
            cx,
        )
        .ok();
        self.structure_changed(cx);
    }

    pub(super) fn structure_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_search(cx);
        self.attach_providers(cx);
        self.update_source(None, cx);
    }

    pub(super) fn attach_providers(&self, cx: &mut Context<Self>) {
        for (index, cell) in self.cells.iter().enumerate() {
            let Some(controls) = &cell.controls else {
                cell.editor.update(cx, |editor, _| {
                    let text = editor.text().clone();
                    if let Some(set) = editor.diagnostics_mut() {
                        set.reset(&text);
                    }
                });
                continue;
            };
            let provider = controls.update(cx, |controls, cx| {
                let provider = Rc::new(CellProvider {
                    snapshot: self.services.snapshot.clone(),
                    index,
                    client: self.services.client.clone(),
                    tab: cell.editor.read(cx).indent_tab_size(),
                    kernel: self.completions.clone(),
                    method_name: controls.method_name.clone(),
                });
                controls.client = self.services.client.clone();
                controls.cell = Some(provider.clone());
                provider
            });
            cell.editor.update(cx, |editor, cx| {
                let lsp = editor.lsp_mut();
                lsp.completion_menu.max_width = typography::completion_width(cx);
                lsp.completion_provider = Some(provider.clone());
                lsp.hover_provider = Some(provider.clone());
                lsp.definition_provider = Some(provider);
            });
        }
    }

    pub(super) fn update_source(&mut self, edited: Option<usize>, cx: &mut Context<Self>) {
        let Some(client) = self.services.client.clone() else {
            return;
        };
        self.services.check = None;
        self.services.reported = None;
        let snapshot = if let Some(i) = edited {
            let mut current = self.services.snapshot.borrow_mut();
            Rc::make_mut(&mut current).update_cell(i, self.cells[i].editor.read(cx).text().clone());
            current.clone()
        } else {
            self.rebuild_snapshot(cx)
        };
        self.services.definition = None;
        let path = self.services.path.clone();
        self.services.check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let (items, status, fixes) = snapshot.diagnostics(&client, path.as_deref()).await;
            let _ = this.update(cx, |book, cx| {
                if !Rc::ptr_eq(&snapshot, &book.services.snapshot.borrow()) {
                    return;
                }
                let mut reports = DiagnosticSet::new(&snapshot.text);
                let mut by_cell = std::collections::HashMap::new();
                for mut diagnostic in items {
                    let Some((span, start)) = snapshot.locate(diagnostic.range.start) else {
                        continue;
                    };
                    if diagnostic.severity == Some(DiagnosticSeverity::HINT) {
                        continue;
                    }
                    reports.push(diagnostic.clone());
                    let end = span.local(diagnostic.range.end).unwrap_or_else(|| {
                        let text = book.cells[span.index].editor.read(cx).text();
                        text.offset_to_position(text.len())
                    });
                    diagnostic.range = lsp_types::Range::new(start, end);
                    by_cell
                        .entry(span.index)
                        .or_insert_with(Vec::new)
                        .push(diagnostic);
                }
                let mut local_fixes = std::collections::HashMap::new();
                for (index, fix) in fixes.into_iter().filter_map(|fix| snapshot.local_fix(fix)) {
                    local_fixes.entry(index).or_insert_with(Vec::new).push(fix);
                }
                for span in &snapshot.spans {
                    let cell = &book.cells[span.index];
                    let editor = cell.editor.read(cx);
                    let text = editor.text().clone();
                    let diagnostics = by_cell.remove(&span.index).unwrap_or_default();
                    // Compare against the live editor: edits can clear its squiggles
                    // even when the language server returns the same report.
                    if let Some(current) = editor.diagnostics() {
                        let mut report = DiagnosticSet::new(&text);
                        for diagnostic in diagnostics {
                            report.push(diagnostic);
                        }
                        let mut next = DiagnosticSet::new(&text);
                        editor_diagnostics(&report, &mut next);
                        if !current.iter().eq(next.iter()) {
                            cell.editor.update(cx, |editor, cx| {
                                if let Some(set) = editor.diagnostics_mut() {
                                    *set = next;
                                    cx.notify();
                                }
                            });
                        }
                    }
                    if let Some(controls) = &cell.controls {
                        let fixes = local_fixes.remove(&span.index).unwrap_or_default();
                        let actions = &controls.read(cx).actions;
                        let next = actions.refreshed(text, fixes);
                        if !actions.same_actions(&next) {
                            controls.update(cx, |controls, cx| controls.set_actions(next, cx));
                        }
                    }
                }
                book.services.reported = Some(snapshot.clone());
                let _ = book.owner.update(cx, |workspace, cx| {
                    workspace.preview_problem(None, cx);
                    workspace.hovered_problem = None;
                    workspace.status = status;
                    workspace.update_problem_rows((!reports.is_empty()).then_some(reports), cx);
                    workspace.expanded_details.clear();
                    cx.notify();
                });
            });
        }));
    }

    pub(in crate::workspace) fn location(&self, pos: Position) -> Option<(usize, Position)> {
        self.services
            .snapshot
            .borrow()
            .locate(pos)
            .map(|(span, local)| (span.index, local))
    }

    pub(in crate::workspace) fn diagnostic_offset(
        &self,
        point: gpui::Point<gpui::Pixels>,
        cx: &gpui::App,
    ) -> Option<usize> {
        let snapshot = self.services.reported.as_ref()?;
        if self.services.hover_pause.is_some()
            || !Rc::ptr_eq(snapshot, &self.services.snapshot.borrow())
            || !self.scroll.viewport_bounds().contains(&point)
        {
            return None;
        }
        let first = self.scroll.logical_scroll_top().item_ix;
        let start = snapshot.spans.partition_point(|s| s.index < first);
        snapshot.spans[start..]
            .iter()
            .take_while(|s| {
                self.scroll
                    .bounds_for_item(s.index)
                    .is_some_and(|b| b.top() <= point.y)
            })
            .find_map(|span| {
                let editor = self.cells[span.index].editor.read(cx);
                if !editor.input_bounds().contains(&point) || editor.diagnostics()?.is_empty() {
                    return None;
                }
                Some(span.byte + crate::editor::character_at(editor, point)?)
            })
    }

    pub(in crate::workspace) fn diagnostic_target(
        &self,
        start: Position,
        range: std::ops::Range<usize>,
        cx: &gpui::App,
    ) -> Option<(
        gpui_component::input::RangeDecorationCollection,
        std::ops::Range<usize>,
    )> {
        let snapshot = self.services.reported.as_ref()?;
        if !Rc::ptr_eq(snapshot, &self.services.snapshot.borrow()) {
            return None;
        }
        let (span, _) = snapshot.locate(start)?;
        let cell = &self.cells[span.index];
        let editor = cell.editor.read(cx);
        if editor.diagnostics()?.is_empty() {
            return None;
        }
        Some((
            cell.problem_highlight.clone(),
            range.start.checked_sub(span.byte)?..(range.end - span.byte).min(editor.text().len()),
        ))
    }

    pub(in crate::workspace) fn jump(
        &mut self,
        pos: Position,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((index, local)) = self.location(pos) else {
            return;
        };
        self.select(index, true, window, cx);
        self.cells[index]
            .editor
            .update(cx, |e, cx| e.set_cursor_position(local, window, cx));
    }

    pub(super) fn go_to_definition(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.services.client.clone() else {
            return;
        };
        let snapshot = self.services.snapshot.borrow().clone();
        let Some(span) = snapshot.spans.iter().find(|s| s.index == index) else {
            return;
        };
        let editor = self.cells[index].editor.clone();
        let cursor = editor.read(cx).cursor();
        let request = client.definitions(&snapshot.text, span.byte + cursor, window, cx);
        self.services.definition = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(links) = request.await else { return };
            let Some(link) = links.first() else { return };
            let _ = this.update_in(cx, |book, window, cx| {
                if editor.focus_handle(cx).is_focused(window)
                    && editor.read(cx).cursor() == cursor
                    && Rc::ptr_eq(&snapshot, &book.services.snapshot.borrow())
                {
                    book.jump(link.target_selection_range.start, window, cx);
                }
            });
        }));
    }
}

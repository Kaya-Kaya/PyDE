use super::{Notebook, typography};
use crate::language::{
    Actions, Signature, Ty,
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
    check: Option<Task<()>>,
    signature_task: Option<Task<()>>,
    definition: Option<Task<()>>,
    pub(super) signature: Signature,
}

impl Notebook {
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
        self.attach_providers(cx);
        self.update_source(cx);
    }

    pub(super) fn attach_providers(&self, cx: &mut Context<Self>) {
        for (index, cell) in self.cells.iter().enumerate() {
            cell.editor.update(cx, |editor, cx| {
                if !cell.code() {
                    *editor.lsp_mut() = Default::default();
                    let text = editor.text().clone();
                    if let Some(set) = editor.diagnostics_mut() {
                        set.reset(&text);
                    }
                    return;
                }
                let provider = Rc::new(CellProvider {
                    snapshot: self.services.snapshot.clone(),
                    index,
                    client: self.services.client.clone(),
                    tab: editor.indent_tab_size(),
                    kernel: self.completions.clone(),
                    method_name: cell.method_name.clone(),
                });
                let lsp = editor.lsp_mut();
                lsp.completion_menu.max_width = typography::completion_width(cx);
                lsp.completion_provider = Some(provider.clone());
                lsp.hover_provider = Some(provider.clone());
                lsp.definition_provider = Some(provider);
            });
        }
    }

    pub(super) fn update_source(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.services.client.clone() else {
            return;
        };
        let snapshot = Rc::new(Snapshot::new(
            self.cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.code())
                .map(|(i, cell)| (i, cell.editor.read(cx).text().clone())),
        ));
        self.services.snapshot.replace(snapshot.clone());
        self.services.definition = None;
        self.signature_help(cx);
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
                    book.cells[span.index].editor.update(cx, |editor, cx| {
                        let text = editor.text().clone();
                        let mut report = DiagnosticSet::new(&text);
                        for diagnostic in by_cell.remove(&span.index).unwrap_or_default() {
                            report.push(diagnostic);
                        }
                        if let Some(set) = editor.diagnostics_mut() {
                            set.reset(&text);
                            editor_diagnostics(&report, set);
                        }
                        let actions = Actions::default()
                            .refreshed(text, local_fixes.remove(&span.index).unwrap_or_default());
                        editor.lsp_mut().code_action_providers = vec![Rc::new(actions)];
                        cx.notify();
                    });
                }
                book.services.reported = Some(snapshot.clone());
                let _ = book.owner.update(cx, |workspace, cx| {
                    workspace.preview_problem(None, cx);
                    workspace.hovered_problem = None;
                    workspace.status = status;
                    workspace.last_problems = (!reports.is_empty()).then_some(reports);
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
        if !Rc::ptr_eq(snapshot, &self.services.snapshot.borrow())
            || !self.scroll.bounds().contains(&point)
        {
            return None;
        }
        snapshot.spans.iter().find_map(|span| {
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

    pub(super) fn signature_help(&mut self, cx: &mut Context<Self>) {
        self.services.signature_task = None;
        self.services.signature = Signature::default();
        let Some(client) = self.services.client.clone() else {
            return;
        };
        let snapshot = self.services.snapshot.borrow().clone();
        let Some(span) = snapshot.spans.iter().find(|s| s.index == self.active) else {
            return;
        };
        let editor = self.cells[self.active].editor.read(cx);
        let offset = span.byte + editor.cursor();
        if offset > snapshot.text.len() || !snapshot.text.is_char_boundary(offset) {
            return;
        }
        self.services.signature_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(90))
                .await;
            let signature = Signature::for_call(&client, snapshot.text.clone(), offset)
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |book, cx| {
                book.services.signature = signature;
                cx.notify();
            });
        }));
    }
}

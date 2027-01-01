mod actions;
mod execution;
mod language;
mod output;
mod view;
use super::{Workspace, typography};
use crate::{
    document::Document,
    notebook::{Format, multiline, with_source},
};
pub(super) use actions::bind_keys;
pub(super) use execution::Control;
use gpui::{App, AppContext, Context, Entity, FocusHandle, Focusable, ScrollHandle, Window};
use gpui_component::input::{EditorState, InputEvent, InputState, Rope, TabSize};
use serde_json::Value;
use std::{collections::VecDeque, path::PathBuf, rc::Rc};

struct Cell {
    data: Value,
    rendered: bool,
    editor: Entity<EditorState>,
    problem_highlight: gpui_component::input::RangeDecorationCollection,
    collapsed: bool,
    outputs: Vec<output::Output>,
    display_ids: Vec<Option<String>>,
    snippet: Option<crate::snippets::Session>,
    method_name: Rc<std::cell::Cell<Option<usize>>>,
}

impl Cell {
    fn code(&self) -> bool {
        self.data["cell_type"] == "code"
    }
    fn id(&self) -> gpui::EntityId {
        self.editor.entity_id()
    }
    fn source(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }
    fn configure(&self, provider: Rc<execution::Completions>, cx: &mut Context<Notebook>) {
        let python = self.code();
        self.editor.update(cx, |e, cx| {
            e.set_highlighter(if python { "python" } else { "text" }, cx);
            if python {
                e.set_highlighter_factory(crate::language::python_highlighter(), cx);
                e.lsp_mut().completion_provider = Some(provider);
            } else {
                e.set_highlighter_factory(Rc::new(|_| None), cx);
                e.lsp_mut().completion_provider = None;
            }
        });
    }
    fn new(
        data: Value,
        provider: Rc<execution::Completions>,
        window: &mut Window,
        cx: &mut Context<Notebook>,
    ) -> Self {
        let size = cx.global::<crate::settings::Settings>().tab_size();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("text")
                .line_number(false)
                .folding(false)
                .tab_size(TabSize {
                    tab_size: size,
                    hard_tabs: false,
                })
                .scroll_beyond_last_line(Some(0))
                .default_value(multiline(&data["source"]).unwrap_or_default())
        });
        cx.subscribe(&editor, |this, editor, event: &InputEvent, cx| {
            let Some(i) = this.cells.iter().position(|cell| cell.editor == editor) else {
                return;
            };
            match event {
                InputEvent::Change => {
                    if this.cells[i].code() {
                        this.update_source(cx);
                    }
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.active = i;
                    this.editing = true;
                    this.signature_help(cx);
                    cx.notify();
                }
                _ => (),
            }
        })
        .detach();
        cx.subscribe_in(
            &editor,
            window,
            |book, editor, event: &gpui_component::input::InputEditsEvent, window, cx| {
                if let Some(cell) = book
                    .cells
                    .iter_mut()
                    .find(|cell| cell.editor == *editor && cell.code())
                {
                    cell.edited(event, window, cx);
                }
            },
        )
        .detach();
        let mut cursor = editor.read(cx).cursor();
        cx.observe(&editor, move |this, editor, cx| {
            if editor.read(cx).diagnostic_popover().is_some() {
                editor.update(cx, |state, cx| state.clear_diagnostic_popover(cx));
            }
            let next = editor.read(cx).cursor();
            if cursor != next {
                cursor = next;
                if this
                    .cells
                    .get(this.active)
                    .is_some_and(|c| c.editor == editor && c.code())
                {
                    this.signature_help(cx);
                }
            }
        })
        .detach();
        let outputs: Vec<_> = data["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| output::Output::new(o, cx))
            .collect();
        let cell = Self {
            rendered: data["cell_type"] == "markdown",
            data,
            problem_highlight: editor.update(cx, |e, cx| {
                e.create_range_decorations_collection(Vec::new(), cx)
            }),
            editor,
            collapsed: false,
            display_ids: vec![None; outputs.len()],
            snippet: None,
            method_name: Default::default(),
            outputs,
        };
        cell.configure(provider, cx);
        cell
    }
}

pub(super) struct Notebook {
    owner: gpui::WeakEntity<Workspace>,
    format: Format,
    cells: Vec<Cell>,
    saved_sources: Vec<(gpui::EntityId, Rope)>,
    modified: bool,
    active: usize,
    editing: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    kernel: Option<smol::channel::Sender<Value>>,
    listener: Option<gpui::Task<()>>,
    interpreter: Option<PathBuf>,
    version: String,
    running: Option<gpui::EntityId>,
    queue: VecDeque<gpui::EntityId>,
    completions: Rc<execution::Completions>,
    variables: Vec<(String, String, String)>,
    prompt: Option<(String, Entity<InputState>)>,
    error: Option<String>,
    services: language::Services,
}

impl Notebook {
    #[cfg(test)]
    pub(in crate::workspace) fn cell_editor(&self, index: usize) -> Entity<EditorState> {
        self.cells[index].editor.clone()
    }

    pub(super) fn open(
        doc: &Document,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Option<Entity<Self>> {
        if !doc.is_notebook() {
            return None;
        }
        let (format, data) = Format::parse(&doc.saved.to_string())?;
        let owner = cx.weak_entity();
        let book = cx.new(|cx| {
            let completions = Rc::new(execution::Completions::default());
            let cells: Vec<_> = data
                .into_iter()
                .map(|data| Cell::new(data, completions.clone(), window, cx))
                .collect();
            let focus = cx.focus_handle();
            let mut book = Self {
                owner,
                format,
                cells,
                active: 0,
                editing: doc.path.is_none(),
                focus,
                scroll: ScrollHandle::new(),
                modified: false,
                saved_sources: vec![],
                kernel: None,
                listener: None,
                interpreter: None,
                version: String::new(),
                running: None,
                queue: VecDeque::new(),
                completions,
                variables: vec![],
                prompt: None,
                error: None,
                services: Default::default(),
            };
            book.saved(cx);
            book.focus_active(window, cx);
            cx.observe_global::<crate::settings::Settings>(|this, cx| {
                let tab_size = cx.global::<crate::settings::Settings>().tab_size();
                for cell in &this.cells {
                    cell.editor.update(cx, |e, cx| {
                        e.set_tab_size(
                            TabSize {
                                tab_size,
                                hard_tabs: false,
                            },
                            cx,
                        )
                    });
                }
                this.attach_providers(cx);
                cx.notify();
            })
            .detach();
            book
        });
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        Some(book)
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.modified
            || self.saved_sources.len() != self.cells.len()
            || self
                .cells
                .iter()
                .zip(&self.saved_sources)
                .any(|(cell, (id, text))| cell.id() != *id || cell.editor.read(cx).text() != text)
    }
    pub(super) fn saved(&mut self, cx: &App) {
        self.saved_sources = self
            .cells
            .iter()
            .map(|cell| (cell.id(), cell.editor.read(cx).text().clone()))
            .collect();
        self.modified = false;
    }
    pub(super) fn snapshot(&self, cx: &App) -> Rope {
        Rope::from(
            self.format
                .encode(
                    self.cells
                        .iter()
                        .map(|cell| with_source(&cell.data, &cell.source(cx))),
                )
                .as_str(),
        )
    }
    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }
    fn focus_target(&self, cx: &App) -> FocusHandle {
        if let Some((_, field)) = &self.prompt {
            return field.focus_handle(cx);
        }
        if self.editing
            && let Some(cell) = self.cells.get(self.active)
        {
            cell.editor.focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        self.focus_target(cx).focus(window, cx);
    }
}

impl Drop for Notebook {
    fn drop(&mut self) {
        if let Some(tx) = self.kernel.take() {
            tx.close();
        }
    }
}

impl Workspace {
    pub(super) fn document_focus(&self, cx: &App) -> FocusHandle {
        if let Some(book) = &self.notebook {
            book.read(cx).focus_target(cx)
        } else {
            self.editor.focus_handle(cx)
        }
    }
    pub(super) fn running(&self, cx: &App) -> bool {
        self.run_task.is_some()
            || self
                .notebook
                .as_ref()
                .is_some_and(|book| book.read(cx).busy())
    }
}

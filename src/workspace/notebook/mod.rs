mod actions;
mod execution;
mod language;
mod output;
mod search;
mod view;
use super::{Workspace, markdown, typography};
use crate::{
    document::Document,
    notebook::{Format, multiline, with_source},
};
pub(super) use actions::bind_keys;
pub(super) use execution::Control;
use gpui::{App, AppContext, Context, Entity, FocusHandle, Focusable, ListState, Window};
use gpui_component::input::{EditorState, InputEvent, InputState, Rope, TabSize};
use serde_json::Value;
use std::{collections::VecDeque, path::PathBuf, rc::Rc};

struct Cell {
    data: Value,
    rendered: bool,
    editor: Entity<EditorState>,
    problem_highlight: gpui_component::input::RangeDecorationCollection,
    search_outline: gpui_component::input::RangeDecorationCollection,
    collapsed: bool,
    outputs: Option<Vec<output::Output>>,
    display_ids: Vec<Option<String>>,
    controls: Option<Entity<super::PythonEditor>>,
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
    fn configure(&mut self, scroll: &ListState, window: &Window, cx: &mut Context<Notebook>) {
        let python = self.code();
        self.controls = python
            .then(|| super::PythonEditor::new(&self.editor, Some(scroll.clone()), window, cx));
        self.editor.update(cx, |e, cx| {
            *e.lsp_mut() = Default::default();
            let language = match self.data["cell_type"].as_str() {
                Some("code") => "python",
                Some("markdown") => "markdown",
                _ => "text",
            };
            e.set_highlighter(language, cx);
            e.set_highlighter_factory(crate::language::highlighter(), cx);
        });
    }
    fn new(
        data: Value,
        scroll: &ListState,
        window: &mut Window,
        cx: &mut Context<Notebook>,
    ) -> Self {
        let size = cx.global::<crate::settings::Settings>().tab_size();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .searchable(false)
                .language("text")
                .line_number(false)
                .folding(false)
                .tab_size(TabSize {
                    tab_size: size,
                    hard_tabs: false,
                })
                .scroll_beyond_last_line(Some(0))
                .soft_wrap(true)
                .scroll_bounce(false)
                .default_value(multiline(&data["source"]).unwrap_or_default())
        });
        cx.subscribe(&editor, |this, editor, event: &InputEvent, cx| {
            let Some(i) = this.cells.iter().position(|cell| cell.editor == editor) else {
                return;
            };
            match event {
                InputEvent::Change => {
                    this.refresh_search(cx);
                    if this.cells[i].code() {
                        this.update_source(Some(i), cx);
                    }
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.cells[i].rendered = false;
                    this.active = i;
                    this.editing = true;
                    cx.notify();
                }
                _ => (),
            }
        })
        .detach();
        let output_count = data["outputs"].as_array().map_or(0, Vec::len);
        let mut cell = Self {
            rendered: data["cell_type"] == "markdown",
            data,
            problem_highlight: editor.update(cx, |e, cx| {
                e.create_range_decorations_collection(Vec::new(), cx)
            }),
            search_outline: editor.update(cx, |e, cx| {
                e.create_range_decorations_collection(Vec::new(), cx)
            }),
            editor,
            collapsed: false,
            display_ids: vec![None; output_count],
            controls: None,
            outputs: None,
        };
        cell.configure(scroll, window, cx);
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
    inserted_in_place: Option<usize>,
    editing: bool,
    focus: FocusHandle,
    pub(super) scroll: ListState,
    kernel: Option<smol::channel::Sender<Value>>,
    listener: Option<gpui::Task<()>>,
    interpreter: Option<PathBuf>,
    version: String,
    running: Option<gpui::EntityId>,
    queue: VecDeque<gpui::EntityId>,
    completions: Rc<execution::Completions>,
    inspecting: bool,
    prompt: Option<(String, Entity<InputState>)>,
    error: Option<String>,
    services: language::Services,
    search: Option<search::Search>,
}

impl Notebook {
    #[cfg(test)]
    pub(in crate::workspace) fn cell_editor(&self, index: usize) -> Entity<EditorState> {
        self.cells[index].editor.clone()
    }

    #[cfg(test)]
    pub(in crate::workspace) fn cell_controls(&self, index: usize) -> Entity<super::PythonEditor> {
        self.cells[index].controls.clone().unwrap()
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
            let focus = cx.focus_handle();
            // Keep the trailing insertion bar as its own list item. Register
            // editor focus so scrolling away never drops keyboard input.
            // GPUI clamps wheel deltas to measured content. Keep several
            // short cells measured ahead even after the Diagnostics pane
            // changes the width and invalidates cached heights.
            let scroll =
                ListState::new(1, gpui::ListAlignment::Top, typography::interface(cx) * 40.);
            let cells: Vec<_> = data
                .into_iter()
                .map(|data| Cell::new(data, &scroll, window, cx))
                .collect();
            scroll.splice_focusable(
                0..0,
                cells.iter().map(|cell| Some(cell.editor.focus_handle(cx))),
            );
            let mut book = Self {
                owner,
                format,
                cells,
                active: 0,
                inserted_in_place: None,
                editing: doc.path.is_none(),
                focus,
                scroll,
                modified: false,
                saved_sources: vec![],
                kernel: None,
                listener: None,
                interpreter: None,
                version: String::new(),
                running: None,
                queue: VecDeque::new(),
                completions,
                inspecting: false,
                prompt: None,
                error: None,
                services: Default::default(),
                search: None,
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
                this.scroll.remeasure();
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

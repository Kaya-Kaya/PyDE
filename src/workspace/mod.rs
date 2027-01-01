//! Window state, editor subscriptions and top-level layout.
mod breakpoints;
mod call_stack;
mod code_actions;
mod completion_popup;
mod dialog;
mod execution_line;
mod explorer;
mod files;
mod hover_popup;
mod live_markdown;
#[cfg(target_os = "macos")]
mod macos;
mod markdown;
mod notebook;
mod outline;
mod output;
mod problems;
mod python_editor;
use python_editor::PythonEditor;
mod runs;
mod scroll;
mod search;
mod signature_popup;
mod snippets;
mod tabs;
mod terminal;
pub(crate) use tabs::Projects;
pub(crate) use tabs::Tabs;
pub(crate) use terminal::Shells;
#[cfg(test)]
mod tests;
pub(crate) mod typography;
mod variables;

use crate::{
    document::Document,
    editor::Direction,
    language::{Completions, IdentifierHover, Ty},
};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Pixels, Render, ScrollHandle, SharedString, Styled, Task, Window, div, px,
};
use gpui_component::highlighter::DiagnosticSet;
use gpui_component::input::{
    Editor, EditorState, Escape, GoToDefinition, GutterDecorationCollection, InputEvent,
    InputState, RangeDecorationCollection, ShowCompletions, TextDecorationCollection,
};
use gpui_component::resizable::{
    ResizablePanelGroup, ResizableState, h_resizable, resizable_panel, v_resizable,
};
use gpui_component::{ActiveTheme, RopeExt};
use std::rc::Rc;

gpui::actions!(
    pyde,
    [
        Save,
        OpenFiles,
        FuzzyFind,
        Grep,
        GrepSubmit,
        GrepBack,
        ActionPalette,
        OpenFolder,
        NewTab,
        CloseTab,
        CloseProject,
        ToggleComment,
        ToggleBold,
        ToggleItalic,
        MoveLinesUp,
        MoveLinesDown
    ]
);

pub(crate) struct Workspace {
    welcome: bool,
    notebook: Option<Entity<notebook::Notebook>>,
    terminal: Option<Entity<terminal::Terminal>>,
    tabs: Option<gpui::WeakEntity<Tabs>>,
    edge_inset: Pixels,
    editor: Entity<EditorState>,
    markdown: Option<live_markdown::Preview>,
    python_editor: Option<Entity<PythonEditor>>,
    search: search::SearchBar,
    breakpoints: GutterDecorationCollection,
    execution_row: Option<usize>,
    document: Document,
    folder: Option<std::path::PathBuf>,
    environment: Option<crate::project::Project>,
    ty_python: Option<std::path::PathBuf>,
    untitled_number: usize,
    client: Option<Rc<Ty>>,
    save_error: Option<String>,
    choosing_path: bool,
    format_task: Option<Task<()>>,
    output: SharedString,
    stdin_field: Entity<InputState>,
    stdin: Option<smol::channel::Sender<String>>,
    run_status: String,
    profiles: Option<Entity<crate::project::runs::Profiles>>,
    run_task: Option<Task<()>>,
    debug_commands: Option<smol::channel::Sender<crate::python::DebugCommand>>,
    debug_tab: call_stack::DebugTab,
    stack: crate::python::CallStack,
    variables: Option<crate::python::Variables>,
    inspector: variables::Inspector,
    variables_split: Entity<ResizableState>,
    output_scroll: ScrollHandle,
    variables_scroll: ScrollHandle,
    stack_scroll: ScrollHandle,
    scroll_gesture: scroll::Gesture,
    sidebar_split: Entity<ResizableState>,
    problems_scroll: gpui::ListState,
    problem_rows: Rc<[(usize, gpui_component::highlighter::DiagnosticEntry)]>,
    last_problems: Option<DiagnosticSet>,
    expanded_details: std::collections::BTreeSet<usize>,
    hovered_problem: Option<usize>,
    preview_row: Option<usize>,
    problem_highlight: RangeDecorationCollection,
    hint_fades: TextDecorationCollection,
    status: crate::language::DiagnosticStatus,
    diagnostics_task: Task<()>,
}

impl Workspace {
    fn with_document(document: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_view(Some(document), window, cx)
    }

    fn new_view(document: Option<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tab_size = cx.default_global::<crate::settings::Settings>().tab_size();
        Self::track_filters(cx);
        let welcome = document.is_none();
        let document = document.unwrap_or_default();
        let python = !welcome && document.is_python();
        let notebook = notebook::Notebook::open(&document, window, cx);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(if welcome {
                    "text"
                } else {
                    document.editor_language()
                })
                .folding(python)
                .tab_size(gpui_component::input::TabSize {
                    tab_size,
                    hard_tabs: false,
                })
                .line_number(true)
                .scroll_beyond_last_line(Some(0))
                .gutter_decorations_width(breakpoints::WIDTH + code_actions::GUTTER_WIDTH)
                .default_value(if notebook.is_some() {
                    String::new()
                } else {
                    document.saved.to_string()
                })
        });
        let python_editor = python.then(|| PythonEditor::new(&editor, None, window, cx));
        let markdown = (document.editor_language() == "markdown")
            .then(|| live_markdown::Preview::attach(&editor, window, cx));
        let (problem_highlight, hint_fades, breakpoints) = editor.update(cx, |editor, cx| {
            if markdown.is_none() {
                editor.set_highlighter_factory(crate::language::highlighter(), cx);
            }
            if let Some(controls) = &python_editor {
                editor.lsp_mut().completion_menu.max_width = typography::completion_width(cx);
                editor.lsp_mut().completion_provider = Some(Rc::new(Completions {
                    client: None,
                    tab: editor.indent_tab_size(),
                    method_name: controls.read(cx).method_name.clone(),
                }));
            }
            if !welcome && notebook.is_none() {
                editor.focus(window, cx);
            }
            (
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_decorations_collection(Vec::new(), cx),
                editor.create_gutter_decorations_collection(Vec::new(), cx),
            )
        });
        cx.observe_global::<crate::settings::Settings>(|this, cx| {
            let width = cx.global::<crate::settings::Settings>().tab_size();
            let menu_width = typography::completion_width(cx);
            if this.document.is_python()
                && this.editor.read(cx).lsp().completion_menu.max_width != menu_width
            {
                this.editor.update(cx, |editor, cx| {
                    editor.lsp_mut().completion_menu.max_width = menu_width;
                    cx.notify();
                });
            }
            if this.editor.read(cx).indent_tab_size().tab_size != width {
                this.editor.update(cx, |editor, cx| {
                    let tab = gpui_component::input::TabSize {
                        tab_size: width,
                        hard_tabs: false,
                    };
                    editor.set_tab_size(tab, cx);
                    let Some(controls) = &this.python_editor else {
                        return;
                    };
                    editor.lsp_mut().completion_provider = Some(Rc::new(Completions {
                        client: this.client.as_deref().cloned(),
                        tab,
                        method_name: controls.read(cx).method_name.clone(),
                    }));
                });
            }
            cx.notify();
        })
        .detach();
        let search = search::SearchBar::new(&editor, window, cx);
        Self {
            welcome,
            notebook,
            terminal: None,
            tabs: None,
            edge_inset: Pixels::ZERO,
            editor,
            markdown,
            python_editor,
            search,
            breakpoints,
            execution_row: None,
            document,
            folder: None,
            environment: None,
            ty_python: None,
            untitled_number: 1,
            client: None,
            save_error: None,
            choosing_path: false,
            format_task: None,
            output: SharedString::default(),
            stdin_field: Self::new_stdin_field(window, cx),
            stdin: None,
            run_status: String::new(),
            profiles: None,
            run_task: None,
            debug_commands: None,
            debug_tab: call_stack::DebugTab::Variables,
            stack: Default::default(),
            variables: None,
            inspector: variables::Inspector::new(window, cx),
            variables_split: cx.new(|_| ResizableState::default()),
            output_scroll: ScrollHandle::new(),
            variables_scroll: ScrollHandle::new(),
            stack_scroll: ScrollHandle::new(),
            scroll_gesture: Default::default(),
            sidebar_split: cx.new(|_| ResizableState::default()),
            problems_scroll: gpui::ListState::new(
                0,
                gpui::ListAlignment::Top,
                typography::interface(cx) * 8.,
            ),
            problem_rows: Rc::default(),
            last_problems: None,
            expanded_details: Default::default(),
            hovered_problem: None,
            preview_row: None,
            problem_highlight,
            hint_fades,
            status: crate::language::DiagnosticStatus {
                message: if python {
                    "Starting ty and Ruff…".into()
                } else {
                    String::new()
                },
                ..Default::default()
            },
            diagnostics_task: Task::ready(()),
        }
    }

    fn refresh_interpreter(&mut self, cx: &mut Context<Self>) {
        if !self.welcome
            && self.ty_python.is_none()
            && self
                .environment
                .as_ref()
                .is_some_and(|p| p.interpreter().is_some())
        {
            self.connect(cx);
        }
    }

    // First save can turn an untitled buffer into Markdown or plain text. Keep
    // the editor itself so selections and undo history survive the switch.
    fn disable_python(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.client = None;
        self.ty_python = None;
        self.diagnostics_task = Task::ready(());
        self.python_editor = None;
        self.run_task = None;
        self.debug_commands = None;
        self.stdin = None;
        self.clear_pause(cx);
        self.status = Default::default();
        self.set_problems(Vec::new(), cx);
        self.breakpoints.set(Vec::new(), cx);
        self.editor.update(cx, |editor, cx| {
            editor.dismiss_completion_overlay(cx);
            editor.dismiss_code_action_overlay(cx);
            editor.dismiss_hover_popover(cx);
            *editor.lsp_mut() = Default::default();
            editor.set_folding(false, window, cx);
            editor.set_highlighter(self.document.editor_language(), cx);
        });
        if self.document.editor_language() == "markdown" && self.markdown.is_none() {
            self.markdown = Some(live_markdown::Preview::attach(&self.editor, window, cx));
        } else if self.document.editor_language() != "markdown" && self.markdown.take().is_some() {
            self.editor.update(cx, |editor, cx| {
                editor.set_spacer_provider(None, cx);
                editor.set_highlighter_factory(crate::language::highlighter(), cx);
            });
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if let Some(book) = &self.notebook {
            self.ty_python = self.environment.as_ref().and_then(|p| p.interpreter());
            let path = self.document.path.clone();
            let root = self.folder.clone();
            let python = self.ty_python.clone();
            book.update(cx, |book, cx| book.connect(path, root, python, cx));
            return;
        }
        if !self.document.is_python() {
            return;
        }
        self.ty_python = self.environment.as_ref().and_then(|p| p.interpreter());
        let Ok(client) = Ty::start(
            self.document.path.as_deref(),
            self.folder
                .as_deref()
                .or_else(|| self.environment.as_ref().map(|p| p.root.as_path())),
            self.ty_python.clone(),
            cx,
        ) else {
            self.client = None;
            self.check(cx);
            return;
        };
        let client = Rc::new(client);
        let Some(controls) = &self.python_editor else {
            return;
        };
        controls.update(cx, |controls, _| {
            controls.client = Some(client.as_ref().clone())
        });
        self.editor.update(cx, |editor, cx| {
            let tab = editor.indent_tab_size();
            let lsp = editor.lsp_mut();
            lsp.completion_provider = Some(Rc::new(Completions {
                client: Some(client.as_ref().clone()),
                tab,
                method_name: controls.read(cx).method_name.clone(),
            }));
            lsp.hover_provider = Some(Rc::new(IdentifierHover {
                client: client.as_ref().clone(),
                editor: cx.weak_entity(),
            }));
            lsp.definition_provider = Some(client.clone());
        });
        self.client = Some(client);
        self.check(cx);
    }

    fn start_services(&mut self, cx: &mut Context<Self>) {
        self.connect(cx);
        if self.notebook.is_some() {
            return;
        }
        let editor = &self.editor;
        cx.subscribe(editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.format_task = None;
                cx.notify();
                if this.document.is_python() {
                    this.check(cx);
                }
            }
        })
        .detach();
    }
}

fn blue_divider(group: ResizablePanelGroup) -> ResizablePanelGroup {
    group.with_handle_appearance(Rc::new(|handle, _, cx| {
        if handle.state() == Default::default() {
            return None; // Use the standard hairline while idle.
        }
        let line = div().flex_none().bg(cx.theme().drag_border);
        let line = match handle.axis() {
            gpui::Axis::Horizontal => line.w(px(3.)).h_full().ml(-px(1.)),
            gpui::Axis::Vertical => line.h(px(3.)).w_full().mt(-px(1.)),
        };
        Some(line.into_any_element())
    }))
}

impl Workspace {
    fn editor_pane(&self, window: &mut Window, cx: &Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Search, window, cx| {
                    cx.stop_propagation();
                    this.open_search(false, window, cx);
                }),
            )
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Replace, window, cx| {
                    cx.stop_propagation();
                    this.open_search(true, window, cx);
                }),
            )
            .child(if let Some(book) = &self.notebook {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(book.clone())
                    .child(self.problem_tracker(cx))
                    .into_any_element()
            } else {
                self.editor_surface(cx).into_any_element()
            })
            .children(self.search_bar(window, cx))
    }

    fn editor_surface(&self, cx: &Context<Self>) -> impl IntoElement {
        let surface = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .pl(self.edge_inset)
            .relative()
            .on_action(cx.listener(|this, _: &MoveLinesUp, window, cx| {
                this.move_lines(Direction::Up, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveLinesDown, window, cx| {
                this.move_lines(Direction::Down, window, cx)
            }));
        let Some(controls) = &self.python_editor else {
            // Match Python's 6px text gap plus GPUI's 18px fold-icon column.
            let input = Editor::new(&self.editor)
                .text_size(typography::editor(cx))
                .h_full()
                .appearance(false)
                .gutter_style(gpui_component::input::GutterStyle::default().with_gap(px(24.)));
            let surface = if self.markdown.is_some() {
                markdown_actions(surface.key_context("MarkdownEditor"), &self.editor)
            } else {
                surface
            };
            return surface.pr(self.edge_inset).child(input).children(
                self.markdown
                    .as_ref()
                    .map(|preview| preview.layer(&self.editor, self.edge_inset)),
            );
        };
        surface
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this
                    .python_editor
                    .as_ref()
                    .is_some_and(|controls| controls.update(cx, PythonEditor::escape))
                {
                    cx.stop_propagation();
                } else {
                    this.close_search(cx);
                }
            }))
            .child(controls.clone())
            .children(self.execution_highlight(cx))
            .children(self.exception_message())
            .child(self.problem_tracker(cx))
            .child(self.breakpoint_gutter(cx))
    }

    fn panes(
        &self,
        output_width: Pixels,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        if self.notebook.is_none()
            && self.markdown.is_none()
            && self.folder.is_none()
            && !self.document.is_python()
        {
            return self.editor_pane(window, cx).into_any_element();
        }
        let split = self
            .tabs
            .as_ref()
            .and_then(|tabs| tabs.upgrade())
            .and_then(|tabs| tabs.read(cx).split_state(cx));
        Self::split_panes(
            self.editor_pane(window, cx),
            self.right_panel(cx),
            output_width,
            split,
        )
        .into_any_element()
    }

    fn right_panel(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let outline = self
            .markdown
            .as_ref()
            .map(|preview| self.outline_pane(preview, cx));
        if self.folder.is_none()
            && let Some(outline) = outline
        {
            return outline;
        }
        let debugging = self.debug_commands.is_some();
        let output = if self.notebook.is_some() {
            self.debugger_pane(cx).into_any_element()
        } else if debugging {
            blue_divider(v_resizable("debug-split"))
                .with_state(&self.variables_split)
                .child(
                    resizable_panel()
                        .size_range(px(120.)..Pixels::MAX)
                        .child(self.output_pane(cx)),
                )
                .child(
                    resizable_panel()
                        .size(px(230.))
                        .size_range(px(90.)..Pixels::MAX)
                        .child(self.debugger_pane(cx)),
                )
                .into_any_element()
        } else {
            self.output_pane(cx).into_any_element()
        };
        if let Some(outline) = outline {
            // Project tabs retain their run controls and output below the outline.
            blue_divider(v_resizable("outline-split"))
                .with_state(&self.sidebar_split)
                .child(
                    resizable_panel()
                        .size_range(px(90.)..Pixels::MAX)
                        .child(outline),
                )
                .child(
                    resizable_panel()
                        .size(px(220.))
                        .size_range(px(if debugging { 210. } else { 120. })..Pixels::MAX)
                        .child(output),
                )
                .into_any_element()
        } else if let Some(problems) = self.problems_pane(cx) {
            blue_divider(v_resizable("sidebar-split"))
                .with_state(&self.sidebar_split)
                .child(
                    resizable_panel()
                        .size_range(px(if debugging { 210. } else { 120. })..Pixels::MAX)
                        .child(output),
                )
                .child(
                    resizable_panel()
                        .size(px(220.))
                        .size_range(px(90.)..Pixels::MAX)
                        .child(problems),
                )
                .into_any_element()
        } else {
            output
        }
    }

    fn split_panes(
        left: impl IntoElement,
        right: impl IntoElement,
        output_width: Pixels,
        state: Option<Entity<ResizableState>>,
    ) -> impl IntoElement {
        let split = blue_divider(h_resizable("workspace-split"));
        let split = if let Some(state) = state {
            split.with_state(&state)
        } else {
            split
        };
        split
            .child(
                resizable_panel()
                    .size_range(px(220.)..Pixels::MAX)
                    .child(left),
            )
            .child(
                resizable_panel()
                    .size(output_width)
                    .size_range(px(200.)..Pixels::MAX)
                    .child(right),
            )
    }

    fn output_width(window: &Window, sidebar: Pixels) -> Pixels {
        if sidebar > Pixels::ZERO {
            ((window.viewport_size().width - sidebar) * 0.36).clamp(px(200.), px(346.))
        } else {
            px(346.)
        }
    }
}

impl Workspace {
    pub(crate) fn window_inset(window: &Window) -> Pixels {
        // macOS overlays a one-point rim on the sides and bottom. Inset only
        // content, keeping panel backgrounds and separators edge-to-edge.
        if cfg!(target_os = "macos") && !window.is_fullscreen() {
            px(1.)
        } else {
            Pixels::ZERO
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn title_bar(title: impl IntoElement, cx: &App) -> gpui_component::TitleBar {
    gpui_component::TitleBar::new()
        .px_0()
        .bg(crate::theme::panel_background(cx, cx.theme().muted))
        .border_color(cx.theme().border)
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(typography::interface(cx))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn window_frame(cx: &App) -> gpui::Div {
    div()
        .size_full()
        .text_size(typography::interface(cx))
        .flex()
        .flex_col()
}

fn status_button_height(cx: &App) -> Pixels {
    typography::interface(cx) * 1.5 + cx.theme().font_size * 0.25
}

fn status_button(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let hover = cx.theme().secondary;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .h(status_button_height(cx))
        .rounded_sm()
        .px_1()
        .py_0p5()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

fn status_height(cx: &App, inset: Pixels) -> Pixels {
    status_button_height(cx) + inset + px(2.) // top border and bottom padding
}

fn status_bar(cx: &App) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px_2()
        .pb_px()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_size(typography::interface(cx))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.edge_inset = Self::window_inset(window);
        if self.welcome {
            return self.right_panel(cx);
        }
        if !self.document.is_python() {
            // GPUI reserves three digits. Let additional digits use the unused
            // breakpoint and lightbulb space before widening the gutter.
            let lines = self.editor.read(cx).text().lines_len();
            let extra = (lines.max(1).ilog10() + 1).clamp(3, 9) - 3;
            let mut width = breakpoints::WIDTH + code_actions::GUTTER_WIDTH;
            if extra > 0 {
                let fonts = window.text_system();
                let font = fonts.resolve_font(&gpui::font(cx.theme().mono_font_family.clone()));
                let digit = ('0'..='9')
                    .map(|ch| fonts.layout_width(font, typography::editor(cx), ch))
                    .fold(Pixels::ZERO, Pixels::max);
                width = (width - digit * extra as f32).max(Pixels::ZERO);
            }
            self.editor.update(cx, |editor, cx| {
                editor.set_gutter_decorations_width(width, cx)
            });
        }
        let sidebar = self
            .tabs
            .as_ref()
            .and_then(|tabs| tabs.upgrade())
            .map_or(Pixels::ZERO, |tabs| {
                tabs.read(cx).reserved_width(window, cx)
            });
        // With docked tabs, base the initial split on the remaining workspace.
        let output_width = Self::output_width(window, sidebar);
        window_frame(cx)
            .on_action(cx.listener(Self::save))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pl(sidebar)
                    .child(self.panes(output_width, window, cx)),
            )
            .child(self.scroll_guard(cx))
            .child(
                status_bar(cx).child(
                    div()
                        .flex()
                        .px(self.edge_inset)
                        .pb(self.edge_inset)
                        .items_center()
                        .gap_2()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .children(self.tabs.clone().map(|tabs| explorer::button(tabs, cx)))
                                .child(self.file_status(cx)),
                        )
                        .children(self.tabs.clone().map(|tabs| Tabs::finder_button(tabs, cx)))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_right()
                                        .child(self.status.message.clone()),
                                )
                                .children(
                                    self.tabs
                                        .clone()
                                        .filter(|_| {
                                            self.document.is_python() && self.folder.is_some()
                                        })
                                        .and_then(|tabs| {
                                            let label = if self.run_status == "Setting Up…" {
                                                "Setting Up…".into()
                                            } else {
                                                tabs.upgrade()?.read(cx).environment_label()
                                            };
                                            Some(Tabs::environment_button(tabs, label, cx))
                                        }),
                                )
                                .child(problems::counters(&self.status, cx)),
                        ),
                ),
            )
            .into_any_element()
    }
}

fn markdown_actions(surface: gpui::Div, editor: &Entity<EditorState>) -> gpui::Div {
    let toggle = |width| {
        let editor = editor.clone();
        move |window: &mut Window, cx: &mut App| {
            editor.update(cx, |e, cx| {
                crate::editor::toggle_emphasis(e, width, window, cx)
            })
        }
    };
    let bold = toggle(2);
    let italic = toggle(1);
    surface
        .on_action(move |_: &ToggleBold, w, cx| bold(w, cx))
        .on_action(move |_: &ToggleItalic, w, cx| italic(w, cx))
}

pub(crate) fn bind_keys(cx: &mut App) {
    notebook::bind_keys(cx);
    tabs::bind_pin_keys(cx);
    cx.bind_keys([
        // Let the terminal's key handler send these to the PTY instead of moving focus.
        KeyBinding::new("tab", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("cmd-n", NewTab, Some("PydeTabs")),
        KeyBinding::new("ctrl-n", NewTab, Some("PydeTabs")),
        KeyBinding::new("cmd-w", CloseTab, Some("PydeTabs")),
        KeyBinding::new("ctrl-w", CloseTab, Some("PydeTabs")),
        KeyBinding::new("cmd-shift-w", CloseProject, Some("PydeTabs")),
        KeyBinding::new("ctrl-shift-w", CloseProject, Some("PydeTabs")),
        KeyBinding::new("cmd-o", OpenFiles, Some("PydeTabs")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-p"
            } else {
                "ctrl-shift-p"
            },
            ActionPalette,
            Some("PydeTabs"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-p"
            } else {
                "ctrl-p"
            },
            FuzzyFind,
            Some("PydeTabs"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-g"
            } else {
                "ctrl-shift-g"
            },
            Grep,
            Some("PydeTabs"),
        ),
        KeyBinding::new("cmd-shift-o", OpenFolder, Some("PydeTabs")),
        KeyBinding::new("tab", GrepSubmit, Some("GrepQuery > Input")),
        KeyBinding::new("backspace", GrepBack, Some("GrepEmptyFilter > Input")),
        KeyBinding::new("ctrl-shift-o", OpenFolder, Some("PydeTabs")),
        KeyBinding::new("ctrl-o", OpenFiles, Some("PydeTabs")),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("alt-up", MoveLinesUp, Some("Input")),
        KeyBinding::new("alt-down", MoveLinesDown, Some("Input")),
        KeyBinding::new("cmd-/", ToggleComment, Some("Input")),
        KeyBinding::new("ctrl-/", ToggleComment, Some("Input")),
        KeyBinding::new("ctrl-b", ToggleBold, Some("MarkdownEditor > Input")),
        KeyBinding::new("ctrl-i", ToggleItalic, Some("MarkdownEditor > Input")),
        KeyBinding::new("ctrl-space", ShowCompletions, Some("Input")),
        KeyBinding::new("f12", GoToDefinition, Some("Input")),
        KeyBinding::new("enter", search::NextMatch, Some("SearchPanel > Input")),
        KeyBinding::new(
            "shift-enter",
            search::PreviousMatch,
            Some("SearchPanel > Input"),
        ),
    ]);
}

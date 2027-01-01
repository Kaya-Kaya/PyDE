//! New Tab actions and recent documents. A project is a directory on disk.
use super::{OpenFiles, Tab, Tabs, typography};
use crate::workspace::terminal::{Exited, Renamed, Shell, Terminal};
use crate::{
    document::{Document, FileKind},
    icons::Icon,
};
use gpui::{
    App, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, PromptLevel,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, StyledExt, tooltip::Tooltip};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const NEW_ITEMS_PER_ROW: u16 = 5;

fn new_button_style<T: Styled>(button: T) -> T {
    // Keep the intrinsic icon + label width. With gaps, one more than the
    // row limit cannot fit even when all labels are short.
    button
        .flex_grow(1.)
        .flex_shrink_0()
        .min_w(gpui::relative(1. / f32::from(NEW_ITEMS_PER_ROW + 1)))
        .px_0p5()
        .py_2()
        .whitespace_nowrap()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct History {
    files: Vec<PathBuf>,
    projects: Vec<PathBuf>,
    pub(super) last_project_location: Option<PathBuf>,
    #[serde(skip)]
    storage: Option<PathBuf>,
}

impl History {
    pub(super) fn load() -> Self {
        let storage = dirs::config_dir()
            .filter(|_| !cfg!(test))
            .map(|dir| dir.join("pyde/recents.json"));
        let mut history: Self = storage
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        history.storage = storage;
        history
    }

    pub(super) fn opened(&mut self, path: &Path) {
        Self::remember(&mut self.projects, path);
        self.save();
    }

    fn remember(list: &mut Vec<PathBuf>, path: &Path) {
        list.retain(|p| p != path);
        list.insert(0, path.to_owned());
        list.truncate(10);
    }

    pub(super) fn files(&mut self, documents: &[Document]) {
        let mut changed = false;
        for path in documents.iter().rev().filter_map(|doc| doc.path.as_deref()) {
            Self::remember(&mut self.files, path);
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.storage else {
            return;
        };
        let write = || -> anyhow::Result<()> {
            let parent = path.parent().unwrap();
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer_pretty(&mut file, self)?;
            writeln!(file)?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(err) = write() {
            eprintln!("Cannot save recent items: {err}");
        }
    }
}

#[test]
fn recents_keep_files_and_projects_separate() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let main = project.join("main.py");
    fs::write(&main, "print(42)")?;
    let doc = Document::open(&main)?;
    let storage = dir.path().join("recents.json");
    let mut history = History {
        storage: Some(storage.clone()),
        ..History::default()
    };
    History::remember(&mut history.projects, &project);
    history.files(std::slice::from_ref(&doc));
    history.files(&[doc]);
    let saved: History = serde_json::from_slice(&fs::read(storage)?)?;
    assert_eq!(saved.files, [main.canonicalize()?]);
    assert_eq!(saved.projects, [project]);
    Ok(())
}

// Soft wrapping can change the visible buffer range after a tab's first
// layout. Correct the scroll using the measured row rather than a line count.
fn reveal_match(
    editor: gpui::Entity<gpui_component::input::EditorState>,
    row: usize,
    attempts: u8,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        let done = editor.update(cx, |editor, cx| {
            let Some(height) = editor.line_height() else {
                return false;
            };
            let viewport = editor.input_bounds();
            let delta = if let Some(bounds) = editor.row_bounds(row) {
                viewport.center().y - bounds.top()
            } else if let Some(visible) = editor.visible_row_range() {
                let map = editor.display_map();
                let current = map.buffer_line_to_display_row(visible.start);
                let target = map.buffer_line_to_display_row(row);
                viewport.size.height / 2. + height * (current as f32 - target as f32)
            } else {
                return false;
            };
            let mut offset = editor.scroll_offset();
            offset.y = (offset.y + delta).min(gpui::px(0.));
            editor.set_scroll_offset(offset, cx);
            editor.row_bounds(row).is_some()
        });
        if !done && attempts > 1 {
            reveal_match(editor, row, attempts - 1, window);
        }
    });
}

impl Tabs {
    fn open_terminal(&mut self, shell: &Shell, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.active_page(cx);
        let Some(directory) = self.project.as_ref().or(self.home.as_ref()) else {
            return;
        };
        let terminal = match Terminal::open(shell, directory, cx) {
            Ok(terminal) => terminal,
            Err(error) => return Self::welcome_error(error, window, cx),
        };
        cx.subscribe(&terminal, |_, _, _: &Renamed, cx| cx.notify())
            .detach();
        cx.subscribe_in(
            &terminal,
            window,
            |tabs, terminal, exit: &Exited, window, cx| {
                if let Some(index) = tabs
                    .files
                    .iter()
                    .position(|tab| tab.workspace.read(cx).terminal.as_ref() == Some(&terminal))
                {
                    // A shell can exit while a different project owns keyboard focus.
                    tabs.remove_tab(index, tabs.is_foreground(cx), window, cx);
                    exit.warn_if_needed(window, cx);
                }
            },
        )
        .detach();
        let workspace = self.page_panel(window, cx);
        workspace.update(cx, |workspace, _| workspace.terminal = Some(terminal));
        let previous = self.files.len();
        self.files.push(Tab {
            workspace,
            started: false,
        });
        self.place_new_tabs(previous, page, window, cx);
    }

    pub(in crate::workspace) fn record_save(&mut self, document: &Document) {
        self.history
            .borrow_mut()
            .files(std::slice::from_ref(document));
    }

    pub(super) fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.active_page(cx);
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = prompt
                .await
                .map_err(anyhow::Error::from)
                .flatten()
                .map(|paths| paths.and_then(|mut paths| paths.pop()));
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Some(path)) => this.open_project(path, page, window, cx),
                Ok(None) => (),
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    fn welcome_error(err: anyhow::Error, window: &mut Window, cx: &mut App) {
        let _ = window.prompt(
            PromptLevel::Critical,
            "Could not open item",
            Some(&format!("{err:#}")),
            &["OK"],
            cx,
        );
    }

    pub(super) fn created_project(
        &mut self,
        project: crate::project::Project,
        doc: Document,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = crate::project::session::Session::open(&project.root)
            .and_then(|mut session| session.trust_runs())
        {
            eprintln!("Cannot save trust for the new project: {err}");
        }
        self.history.borrow_mut().last_project_location = project.root.parent().map(Path::to_owned);
        self.switch_folder(project.root, Some(doc), page, window, cx);
    }

    fn open_project(
        &mut self,
        path: PathBuf,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let path = path.canonicalize()?;
                    fs::read_dir(&path)?;
                    Ok::<_, anyhow::Error>(path)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(path) => {
                    this.switch_folder(path, None, page, window, cx);
                }
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    pub(super) fn open_file_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_at(path, None, window, cx);
    }

    pub(super) fn open_file_at(
        &mut self,
        path: PathBuf,
        location: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_component::RopeExt;
        let page = self.active_page(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Document::open(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(doc) => {
                    this.open_from_page(page, vec![doc], window, cx);
                    if let Some((row, column)) = location
                        && this.files[this.active]
                            .workspace
                            .read(cx)
                            .notebook
                            .is_none()
                    {
                        let editor = this.files[this.active].workspace.read(cx).editor.clone();
                        let row = editor.update(cx, |editor, cx| {
                            let text = editor.text();
                            let row = row.min(text.lines_len().saturating_sub(1));
                            let line = text.slice_line(row).to_string();
                            let offset =
                                text.line_start_offset(row) + line.floor_char_boundary(column);
                            let position = text.offset_to_position(offset);
                            editor.unfold_at(position, cx);
                            editor.set_cursor_position(position, window, cx);
                            row
                        });
                        reveal_match(editor, row, 4, window);
                    }
                }
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    fn recent_list(&self, projects: bool, cx: &Context<Self>) -> impl IntoElement {
        let history = self.history.borrow();
        let limit = cx
            .global::<crate::settings::Settings>()
            .new_tab
            .recent_limit;
        let (title, items, empty) = if projects {
            ("Recent Projects", &history.projects, "No recent projects")
        } else {
            ("Recent Files", &history.files, "No recent files")
        };
        let items = &items[..items.len().min(limit)];
        let colors = cx.theme();
        let hover = colors.accent;
        div()
            .id(title)
            .min_w_0()
            .w_full()
            .child(div().px_2().pb_2().font_semibold().child(title))
            .when(items.is_empty(), |list| {
                list.child(
                    div()
                        .p_2()
                        .text_size(typography::secondary(cx))
                        .text_color(colors.muted_foreground)
                        .child(empty),
                )
            })
            .children(items.iter().enumerate().map(|(index, path)| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let full = path.display().to_string();
                let location = self.home_relative_path(path);
                let icon = if projects {
                    Icon::Folder.normal().text_color(colors.primary)
                } else {
                    Icon::for_file(Some(path), cx)
                };
                let path = path.clone();
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |r| r.bg(hover))
                    .aria_label(full.clone())
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(name))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(typography::secondary(cx))
                                    .text_color(colors.muted_foreground)
                                    .child(location),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if projects {
                            this.open_project(path.clone(), this.active_page(cx), window, cx);
                        } else {
                            this.open_file_path(path.clone(), window, cx);
                        }
                    }))
            }))
    }

    pub(super) fn page_layout(
        &self,
        active: Option<&Tab>,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let sidebar = self.reserved_width(window, cx);
        let room = window.viewport_size().width - sidebar;
        let body = div().flex_1().min_h_0().pl(sidebar);
        let page = |width| {
            if let Some(terminal) = active.and_then(|tab| tab.workspace.read(cx).terminal.clone()) {
                terminal.into_any_element()
            } else if active.is_some() {
                self.welcome(width, cx).into_any_element()
            } else {
                div()
                    .id("empty-workspace")
                    .debug_selector(|| "empty-workspace".into())
                    .size_full()
                    .into_any_element()
            }
        };
        if self.project.is_some()
            && let Some(panel) = active
                .map(|tab| &tab.workspace)
                .or(self.welcome_panel.as_ref())
        {
            let width = super::Workspace::output_width(window, sidebar);
            body.child(super::Workspace::split_panes(
                page(room - width),
                panel.clone(),
                width,
                self.split_state(cx),
            ))
        } else {
            body.flex().flex_col().child(page(room))
        }
    }

    fn welcome(&self, room: gpui::Pixels, cx: &Context<Self>) -> impl IntoElement {
        let font = typography::interface(cx);
        let colors = cx.theme();
        let hover = colors.accent;
        let button_background = crate::theme::panel_background(cx, colors.muted);
        let available = (room - colors.font_size * 2.).min(font * 48.);
        let visibility = &cx.global::<crate::settings::Settings>().new_tab;
        let mut files = [
            ("python", "Python", Icon::Python, Some(FileKind::Python)),
            (
                "notebook",
                "Jupyter",
                Icon::Notebook,
                Some(FileKind::Notebook),
            ),
            (
                "markdown",
                "Markdown",
                Icon::Markdown,
                Some(FileKind::Markdown),
            ),
        ]
        .into_iter()
        .filter(|(key, ..)| visibility.shows(key))
        .collect::<Vec<_>>();
        let mut shells = crate::workspace::Shells::available(cx)
            .iter()
            .enumerate()
            .filter(|(index, shell)| visibility.shell(&shell.key, *index))
            .map(|(_, shell)| shell.clone())
            .collect::<Vec<_>>();
        let mut actions = [
            ("open_file", "Open File", Icon::OpenFolder, None),
            ("open_folder", "Open Folder", Icon::Folder, None),
            ("new_project", "New Project", Icon::Code, None),
        ]
        .into_iter()
        .filter(|(key, ..)| visibility.shows(key))
        .collect::<Vec<_>>();
        files.sort_by_key(|(key, ..)| visibility.rank("files", key));
        shells.sort_by_key(|shell| visibility.rank("shells", &shell.key));
        actions.sort_by_key(|(key, ..)| visibility.rank("actions", key));
        let buttons = |items: Vec<(&'static str, &'static str, Icon, Option<FileKind>)>,
                       creating: bool| {
            items.into_iter().map(move |(key, label, icon, kind)| {
                div()
                    .id(label)
                    .debug_selector(move || label.into())
                    .aria_label(label)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .when(!creating, |d| d.py_3())
                    .when(creating, new_button_style)
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border)
                    .bg(button_background)
                    .hover(move |b| b.bg(hover))
                    .when(creating, |d| {
                        d.tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                    })
                    .child(icon.medium().text_color(colors.primary))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| match kind {
                        Some(kind) => this.open_from_page(
                            this.active_page(cx),
                            vec![Document::untitled(kind)],
                            window,
                            cx,
                        ),
                        None if key == "open_file" => this.open(&OpenFiles, window, cx),
                        None if key == "new_project" => this.new_project(window, cx),
                        None => this.choose_folder(window, cx),
                    }))
            })
        };
        let mut sections = Vec::new();
        if visibility.shows("logo") {
            sections.push((
                "logo",
                div().flex().justify_center().child(
                    div()
                        .id("new-tab-logo")
                        .debug_selector(|| "new-tab-logo".into())
                        .aria_label(crate::APP_TITLE)
                        .child(Icon::logo(cx)),
                ),
            ));
        }
        let heading = |label: &'static str| div().px_2().pb_2().font_semibold().child(label);
        if !files.is_empty() || !shells.is_empty() {
            let file_buttons = buttons(files, true);
            let shell_buttons = shells.into_iter().enumerate().map(|(index, shell)| {
                let path = shell.path.display().to_string();
                new_button_style(div())
                    .id(("shell", index))
                    .debug_selector(move || format!("shell-{index}"))
                    .aria_label(format!("Open {} terminal", shell.name))
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border)
                    .bg(button_background)
                    .hover(move |b| b.bg(hover))
                    .child(shell.icon().medium().text_color(colors.primary))
                    .child(shell.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_terminal(&shell, window, cx)
                    }))
            });
            let grid = div()
                .id("new-items")
                .flex()
                .flex_wrap()
                .w_full()
                .gap_1()
                .overflow_x_scroll();
            let grid = if visibility.rank("new", "shells") < visibility.rank("new", "files") {
                grid.children(shell_buttons).children(file_buttons)
            } else {
                grid.children(file_buttons).children(shell_buttons)
            };
            sections.push(("new", div().child(heading("New…")).child(grid)));
        }
        if !actions.is_empty() {
            let count = actions.len() as u16;
            let grid = div()
                .id("open-items")
                .grid()
                .grid_cols(if available > font * (10. * f32::from(count)) {
                    count
                } else {
                    1
                })
                .gap_2()
                .children(buttons(actions, false));
            sections.push(("actions", div().child(heading("Actions")).child(grid)));
        }
        let mut recents = ["recent_files", "recent_projects"];
        recents.sort_by_key(|key| visibility.rank("recents", key));
        let mut visible = recents
            .into_iter()
            .filter(|key| visibility.shows(key))
            .peekable();
        if visible.peek().is_some() {
            let columns = if recents.iter().all(|key| visibility.shows(key)) && room > font * 32. {
                2
            } else {
                1
            };
            sections.push((
                "recents",
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap_4()
                    .children(visible.map(|key| self.recent_list(key == "recent_projects", cx))),
            ));
        }
        sections.sort_by_key(|(key, _)| visibility.rank("sections", key));
        let sections = div()
            .debug_selector(|| "new-tab-sections".into())
            .flex_shrink_0()
            .w_full()
            .max_w(font * 48.)
            .flex()
            .flex_col()
            .gap_6()
            .children(sections.into_iter().map(|(_, section)| section));
        div()
            .id("new-tab-page")
            .debug_selector(|| "new-tab-page".into())
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h(gpui::relative(1.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(sections),
            )
    }
}

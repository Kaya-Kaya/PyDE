//! Window-level document ownership. Each tab retains its editor and undo stack.
mod environment;
mod finder;
mod new_project;
mod palette;
mod pins;
mod projects;
pub(crate) use projects::Projects;
mod session;
mod welcome;
use super::{CloseTab, NewTab, OpenFiles, Workspace, typography};
use crate::{document::Document, icons::Icon};
use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Pixels, PromptLevel, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable, StyledExt,
    input::{Escape, Input, InputEvent, InputState},
    tooltip::Tooltip,
};
pub(super) use pins::bind_keys as bind_pin_keys;
use std::{path::PathBuf, time::Instant};

const LEFT_BUFFER: Pixels = px(48.);
const PANEL_MARGIN: Pixels = px(8.);

#[derive(Clone)]
struct TabDrag {
    file: Entity<Workspace>,
    name: String,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .shadow_md()
            .px_2()
            .py_1()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_size(typography::interface(cx))
            .child(self.file.read(cx).file_icon(cx))
            .child(self.name.clone())
    }
}

fn drop_slot(scroll: &ScrollHandle, count: usize, y: Pixels) -> usize {
    let y = y - scroll.offset().y;
    (0..count)
        .find(|&i| scroll.bounds_for_item(i).is_some_and(|b| y < b.center().y))
        .unwrap_or(count)
}

fn insertion_line(scroll: ScrollHandle, count: usize) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            let list = scroll.bounds();
            let pointer = window.mouse_position();
            if !cx.has_active_drag() || !list.contains(&pointer) {
                return;
            }
            let slot = drop_slot(&scroll, count, pointer.y);
            let previous = slot.checked_sub(1).and_then(|i| scroll.bounds_for_item(i));
            let next = scroll.bounds_for_item(slot);
            let y = match (previous, next) {
                (Some(a), Some(b)) => (a.bottom() + b.top()) / 2.,
                (None, Some(b)) => b.top() - px(2.),
                (Some(a), None) => a.bottom() + px(2.),
                _ => return,
            } + scroll.offset().y;
            if y >= list.top() - px(2.) && y <= list.bottom() + px(2.) {
                let line = gpui::Bounds::new(
                    gpui::point(list.left(), y - px(1.)),
                    gpui::size(list.size.width, px(2.)),
                );
                window.paint_quad(gpui::fill(line, cx.theme().primary));
            }
        },
    )
    .absolute()
    .size_full()
}

struct Tab {
    workspace: Entity<Workspace>,
    started: bool,
}

impl Tab {
    fn dirty(&self, cx: &App) -> bool {
        let file = self.workspace.read(cx);
        file.is_dirty(cx)
    }

    fn name(&self, cx: &App) -> String {
        let workspace = self.workspace.read(cx);
        if let Some(terminal) = &workspace.terminal {
            terminal.read(cx).name.clone()
        } else if workspace.welcome {
            "New Tab".into()
        } else {
            workspace.file_name()
        }
    }
}

#[derive(Default)]
pub(crate) struct Tabs {
    projects: Option<gpui::WeakEntity<Projects>>,
    project_motion: Option<projects::ProjectMotion>,
    history: std::rc::Rc<std::cell::RefCell<welcome::History>>,
    session: Option<crate::project::session::SharedSession>,
    environment: Option<crate::project::Project>,
    detection: crate::project::environment::Detection,
    project_window: Option<gpui::AnyWindowHandle>,
    opening_project: bool,
    pub(super) project: Option<PathBuf>,
    profiles: Option<Entity<crate::project::runs::Profiles>>,
    home: Option<PathBuf>,
    files: Vec<Tab>,
    // Pinned files occupy a contiguous prefix, in shortcut order.
    pin_count: usize,
    untitled_count: usize,
    active: usize,
    empty_focus: Option<gpui::FocusHandle>,
    welcome_panel: Option<Entity<Workspace>>,
    pending_last_close: bool,
    pub(super) explorer: Option<Entity<super::explorer::Explorer>>,
    finder: Option<Entity<finder::Finder>>,
    scroll: ScrollHandle,
    pinned_scroll: ScrollHandle,
    visible: bool,
    pinned: bool,
    filter: Option<Entity<InputState>>,
    slide: f32,
    last_frame: Option<Instant>,
    #[cfg(target_os = "macos")]
    outside: Option<gpui::Task<()>>,
}

impl Tabs {
    pub(super) fn split_state(&self, cx: &App) -> Option<Entity<super::ResizableState>> {
        Some(self.projects.as_ref()?.upgrade()?.read(cx).split.clone())
    }

    #[cfg(test)]
    pub(super) fn without_services(
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut tabs = Self::default();
        for doc in documents {
            let index = tabs.add(doc, window, cx);
            tabs.files[index].started = true;
        }
        tabs.activate(0, window, cx);
        tabs
    }

    #[cfg(test)]
    pub(super) fn active_editor(&self, cx: &App) -> Entity<super::EditorState> {
        self.files[self.active].workspace.read(cx).editor.clone()
    }

    #[cfg(test)]
    pub(super) fn finish_slide(&mut self, cx: &mut Context<Self>) {
        if let Some(start) = &mut self.last_frame {
            *start -= std::time::Duration::from_millis(200);
            cx.notify();
        }
    }

    pub(super) fn contains_path(&self, path: &std::path::Path, cx: &Context<Workspace>) -> bool {
        self.files.iter().any(|tab| {
            tab.workspace != cx.entity()
                && tab.workspace.read(cx).document.path.as_deref() == Some(path)
        })
    }

    fn new(
        projects: gpui::WeakEntity<Projects>,
        history: std::rc::Rc<std::cell::RefCell<welcome::History>>,
        folder: Option<PathBuf>,
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.default_global::<super::problems::Filters>();
        cx.observe_global::<super::problems::Filters>(|_, cx| cx.notify())
            .detach();
        let pinned = cx.global::<crate::settings::Settings>().sidebar_always_open;
        let mut tabs = Self {
            projects: Some(projects),
            pinned,
            visible: pinned,
            slide: if pinned { 1. } else { 0. },
            history,
            project: folder,
            home: dirs::home_dir(),
            ..Self::default()
        };
        cx.observe_global::<crate::settings::Settings>(|this, cx| {
            let pinned = cx.global::<crate::settings::Settings>().sidebar_always_open;
            if pinned != this.pinned {
                this.pinned = pinned;
                this.visible = pinned;
                this.slide = if pinned { 1. } else { 0. };
                this.last_frame = None;
                cx.notify();
            }
        })
        .detach();
        tabs.restore_folder(window, cx);
        tabs.history.borrow_mut().files(&documents);
        let mut first = None;
        for document in documents {
            first.get_or_insert(tabs.add(document, window, cx));
        }
        if tabs.files.is_empty() {
            let settings = cx.global::<crate::settings::Settings>();
            if tabs.project.is_none()
                || settings.new_tab_on_last_close
                || settings.new_tab_on_project_open
            {
                tabs.new_tab(&NewTab, window, cx);
            } else {
                tabs.focus_empty(window, cx);
            }
        } else {
            tabs.activate(first.unwrap_or(0), window, cx);
        }
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.show(false, window, cx);
            }
        })
        .detach();
        tabs
    }

    fn load_profiles(&mut self, cx: &mut Context<Self>) {
        self.profiles = self.project.as_deref().and_then(|root| {
            match crate::project::runs::Profiles::load_for_session(root, self.session.clone()) {
                Ok(profiles) => Some(cx.new(|_| profiles)),
                Err(err) => {
                    eprintln!("{err:#}");
                    None
                }
            }
        });
    }

    fn add(&mut self, document: Document, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if document.path.is_none() {
            self.untitled_count += 1;
        } else if let Some(i) = self
            .files
            .iter()
            .position(|tab| tab.workspace.read(cx).document.path == document.path)
        {
            return i;
        }
        let tabs = cx.weak_entity();
        let environment = self.environment.clone();
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::with_document(document, window, cx);
            workspace.environment = environment;
            workspace.folder = self.project.clone();
            workspace.load_breakpoints(cx);
            workspace.profiles = self.profiles.clone();
            if let Some(profiles) = &workspace.profiles {
                cx.observe(profiles, |_, _, cx| cx.notify()).detach();
            }
            if workspace.document.path.is_none() {
                workspace.untitled_number = self.untitled_count;
            }
            workspace.tabs = Some(tabs);
            workspace
        });
        cx.observe(&workspace, |this, _, cx| {
            if this.visible {
                cx.notify();
            }
        })
        .detach();
        self.files.push(Tab {
            workspace,
            started: false,
        });
        self.files.len() - 1
    }

    pub(super) fn launch_script(
        &mut self,
        mut config: crate::project::runs::Launch,
        debug: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let path = config.script.as_ref().unwrap().canonicalize()?;
        let doc = Document::open(&path)?;
        anyhow::ensure!(doc.is_python(), "Expected a Python script");
        self.open_tabs(vec![doc], window, cx);
        config.script = Some(path);
        let workspace = self.files[self.active].workspace.downgrade();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |w, cx| {
                if w.run_task.is_none() {
                    w.start_run(debug, config, window, cx);
                }
            });
        });
        Ok(())
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = None;
        self.active = index;
        if self.files[index].workspace.read(cx).welcome {
            self.focus_active(window, cx);
            self.reveal_tab(index, cx);
            cx.notify();
            return;
        }
        let tab = &mut self.files[index];
        tab.workspace.update(cx, |workspace, cx| {
            if !tab.started {
                workspace.start_services(cx);
                tab.started = true;
            } else if workspace.environment.as_ref().and_then(|p| p.interpreter())
                != workspace.ty_python
            {
                workspace.connect(cx);
            }
            workspace.document_focus(cx).focus(window, cx);
            cx.notify();
        });
        self.reveal_tab(index, cx);
        cx.notify();
    }

    pub(super) fn active_page(&self, cx: &App) -> Option<gpui::EntityId> {
        let tab = self.files.get(self.active)?;
        let workspace = tab.workspace.read(cx);
        (workspace.welcome && workspace.terminal.is_none()).then(|| tab.workspace.entity_id())
    }

    fn dismiss_page(
        &mut self,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = page
            && let Some(index) = self
                .files
                .iter()
                .position(|tab| tab.workspace.entity_id() == page)
            && self.files[index].workspace.read(cx).run_task.is_none()
        {
            self.remove(index, window, cx);
        }
    }

    pub(super) fn open_from_page(
        &mut self,
        page: Option<gpui::EntityId>,
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if documents.is_empty() {
            return;
        }
        self.explorer = None;
        self.history.borrow_mut().files(&documents);
        let previous = self.files.len();
        let mut first = None;
        for doc in documents {
            first.get_or_insert(self.add(doc, window, cx));
        }
        if self.files.len() > previous {
            self.place_new_tabs(previous, page, window, cx);
        } else if let Some(index) = first {
            // Reuse an already open editor, including its unsaved changes.
            self.activate(index, window, cx);
            self.dismiss_page(page, window, cx);
        }
    }

    fn place_new_tabs(
        &mut self,
        previous: usize,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut target = self.pin_count;
        let mut insertion = self.pin_count;
        if let Some(page) = page
            && let Some(index) = self.files[..previous]
                .iter()
                .position(|tab| tab.workspace.entity_id() == page)
            && self.files[index].workspace.read(cx).run_task.is_none()
        {
            self.files[index] = self.files.remove(previous);
            target = index;
            insertion = self.pin_count.max(index + 1);
            if index < self.pin_count {
                self.save_pins(cx);
            }
        }
        if previous < self.files.len() {
            self.files[insertion..].rotate_left(previous - insertion);
        }
        self.activate(target, window, cx);
    }

    pub(super) fn open_tabs(
        &mut self,
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_from_page(None, documents, window, cx);
    }

    pub(super) fn environment_for(
        &self,
        _path: &std::path::Path,
    ) -> Option<crate::project::Project> {
        self.environment.clone()
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer = None;
        let workspace = self.page_panel(window, cx);
        self.files.insert(
            self.pin_count,
            Tab {
                workspace,
                started: false,
            },
        );
        self.activate(self.pin_count, window, cx);
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files.is_empty() {
            self.close(self.active, window, cx);
        }
    }

    fn open(&mut self, _: &OpenFiles, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.active_page(cx);
        self.explorer = None;
        cx.notify();
        self.close_filter(window, cx);
        self.show(false, window, cx);
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = prompt.await else {
                return;
            };
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let paths = result?.unwrap_or_default();
                    paths
                        .into_iter()
                        .map(|path: PathBuf| {
                            Document::open(&path)
                                .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
                        })
                        .collect::<anyhow::Result<Vec<_>>>()
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match loaded {
                Ok(documents) => this.open_from_page(page, documents, window, cx),
                Err(err) => {
                    let _ = window.prompt(
                        PromptLevel::Critical,
                        "Could not open files",
                        Some(&err.to_string()),
                        &["OK"],
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.files[index];
        if tab.dirty(cx) || tab.workspace.read(cx).running(cx) {
            let target = tab.workspace.clone();
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("Close {}?", tab.name(cx)),
                Some("Unsaved changes will be discarded and any running script will stop."),
                &["Cancel", "Close"],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                if matches!(answer.await, Ok(1)) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(i) = this.files.iter().position(|tab| tab.workspace == target) {
                            this.remove(i, window, cx);
                        }
                    });
                }
            })
            .detach();
        } else {
            self.remove(index, window, cx);
        }
    }

    fn page_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Workspace> {
        let tabs = cx.weak_entity();
        cx.new(|cx| {
            let mut panel = Workspace::new_view(None, window, cx);
            panel.tabs = Some(tabs);
            panel.folder = self.project.clone();
            panel.environment = self.environment.clone();
            panel.profiles = self.profiles.clone();
            if let Some(profiles) = &panel.profiles {
                cx.observe(profiles, |_, _, cx| cx.notify()).detach();
            }
            panel
        })
    }

    fn focus_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() && self.welcome_panel.is_none() {
            self.welcome_panel = Some(self.page_panel(window, cx));
        }
        self.focus_page(window, cx);
    }

    fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty_focus
            .get_or_insert_with(|| cx.focus_handle())
            .focus(window, cx);
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.remove_tab(index, true, window, cx);
    }

    fn remove_tab(
        &mut self,
        index: usize,
        foreground: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pinned = index < self.pin_count;
        if pinned {
            self.pin_count -= 1;
        }
        self.files.remove(index);
        if pinned {
            self.save_pins(cx);
        }
        if self.files.is_empty() {
            self.untitled_count = 0;
            self.active = 0;
            self.pending_last_close = !foreground;
            if foreground {
                self.after_last_close(window, cx);
            }
        } else if self.active == index {
            self.active = index.min(self.files.len() - 1);
            if foreground {
                self.activate(self.active, window, cx);
            }
        } else {
            if index < self.active {
                self.active -= 1;
            }
        }
        cx.notify();
    }

    fn after_last_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_last_close = false;
        if cx
            .global::<crate::settings::Settings>()
            .new_tab_on_last_close
        {
            self.new_tab(&NewTab, window, cx);
        } else {
            self.focus_empty(window, cx);
        }
    }

    pub(super) fn status_path(&self, path: &std::path::Path) -> String {
        if let Some(root) = &self.project
            && let Ok(relative) = path.strip_prefix(root)
        {
            return relative.display().to_string();
        }
        self.home_relative_path(path)
    }

    fn home_relative_path(&self, path: &std::path::Path) -> String {
        if let Some(home) = &self.home
            && let Ok(relative) = path.strip_prefix(home)
        {
            return PathBuf::from("~").join(relative).display().to_string();
        }
        path.display().to_string()
    }

    pub(super) fn toggle_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(explorer) = self.explorer.take() {
            explorer.update(cx, |explorer, cx| explorer.restore_focus(window, cx));
        } else {
            self.show(false, window, cx);
            let directory = self
                .files
                .get(self.active)
                .and_then(|tab| tab.workspace.read(cx).document.path.as_deref()?.parent())
                .map(|path| path.to_owned())
                .or_else(|| self.project.clone())
                .or_else(|| std::env::current_dir().ok())
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            let tabs = cx.weak_entity();
            self.explorer =
                Some(cx.new(|cx| super::explorer::Explorer::new(directory, tabs, window, cx)));
        }
        cx.notify();
    }

    fn show(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pinned {
            return;
        }
        if !visible {
            self.close_filter(window, cx);
        }
        #[cfg(target_os = "macos")]
        if !visible {
            self.outside = None;
        }
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.last_frame = Some(Instant::now());
        if visible && !self.files.is_empty() {
            self.reveal_tab(self.active, cx);
        }
        cx.notify();
    }

    #[cfg(target_os = "macos")]
    fn follow_exit(
        &mut self,
        window: &mut Window,
        top: Pixels,
        width: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.show(true, window, cx);
        self.outside = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(32))
                    .await;
                let keep_tracking = this.update_in(cx, |tabs, window, cx| {
                    let Some(pos) = super::macos::pointer(window) else {
                        return false;
                    };
                    let near = pos.x >= -LEFT_BUFFER
                        && pos.x <= width
                        && pos.y >= top
                        && pos.y < window.viewport_size().height;
                    if !near {
                        tabs.show(false, window, cx);
                    }
                    near && pos.x < px(0.)
                });
                if !matches!(keep_tracking, Ok(true)) {
                    break;
                }
            }
        }));
    }

    // Listen in capture so the editor and its overlays don't mask the edge.
    // No invisible hitbox: clicks and drag selections still reach the gutter.
    fn edge(&self, width: Pixels, top: Pixels, cx: &Context<Self>) -> impl IntoElement {
        let handle = cx.weak_entity();
        let visible = self.visible;
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let exit = handle.clone();
                window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture || e.pressed_button.is_some() {
                        return;
                    }
                    let open = e.position.y >= top
                        && e.position.y < window.viewport_size().height
                        && e.position.x >= -LEFT_BUFFER
                        && e.position.x <= if visible { width } else { px(2.) };
                    if open != visible {
                        let _ = handle.update(cx, |tabs, cx| tabs.show(open, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &gpui::MouseExitEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = exit.update(cx, |tabs, cx| {
                            #[cfg(target_os = "macos")]
                            if event.pressed_button.is_none()
                                && event.position.x >= -LEFT_BUFFER
                                && event.position.x <= px(2.)
                                && event.position.y >= top
                                && event.position.y < window.viewport_size().height
                            {
                                tabs.follow_exit(window, top, width, cx);
                                return;
                            }
                            tabs.show(false, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    fn reveal_tab(&self, index: usize, cx: &App) {
        let pinned = index < self.pin_count;
        let scroll = if pinned {
            &self.pinned_scroll
        } else {
            &self.scroll
        };
        if let Some(row) = self
            .matching_tabs(cx)
            .into_iter()
            .filter(|&i| (i < self.pin_count) == pinned)
            .position(|i| i == index)
        {
            scroll.scroll_to_item(row);
        }
    }

    fn drop_tab(
        &mut self,
        pinned: bool,
        drag: &TabDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.files.iter().position(|tab| tab.workspace == drag.file) else {
            return;
        };
        if (from < self.pin_count) != pinned {
            return;
        }
        let scroll = if pinned {
            &self.pinned_scroll
        } else {
            &self.scroll
        };
        let matches: Vec<_> = self
            .matching_tabs(cx)
            .into_iter()
            .filter(|&i| (i < self.pin_count) == pinned)
            .collect();
        let target = drop_slot(scroll, matches.len(), window.mouse_position().y);
        let Some(&last) = matches.last() else {
            return;
        };
        let slot = matches.get(target).copied().unwrap_or(last + 1);
        self.move_tab(from, slot - usize::from(from < slot), cx);
    }

    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let active = self.files[self.active].workspace.clone();
        let file = self.files.remove(from);
        self.files.insert(to, file);
        self.active = self
            .files
            .iter()
            .position(|tab| tab.workspace == active)
            .unwrap();
        self.reveal_tab(to, cx);
        if from < self.pin_count || to < self.pin_count {
            self.save_pins(cx);
        }
        cx.notify();
    }

    fn matching_tabs(&self, cx: &App) -> Vec<usize> {
        let query = self
            .filter
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        self.files
            .iter()
            .enumerate()
            .filter_map(|(i, tab)| {
                (query.is_empty() || tab.name(cx).to_lowercase().contains(&query)).then_some(i)
            })
            .collect()
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.filter.take() else {
            return;
        };
        if input.focus_handle(cx).is_focused(window) {
            self.focus_active(window, cx);
        }
        self.reveal_tab(self.active, cx);
        cx.notify();
    }

    fn toggle_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.is_some() {
            self.close_filter(window, cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search tabs"));
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.scroll.scroll_to_top_of_item(0);
                    this.pinned_scroll.scroll_to_top_of_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(&index) = this.matching_tabs(cx).first() {
                        this.activate(index, window, cx);
                    }
                }
                _ => (),
            },
        )
        .detach();
        input.focus_handle(cx).focus(window, cx);
        self.filter = Some(input);
        cx.notify();
    }

    fn width(&self, window: &Window, cx: &App) -> Pixels {
        let available = window.viewport_size().width - PANEL_MARGIN * 2.;
        let limit = (available * 0.3).max(px(100.)).min(available);
        (typography::interface(cx) * 17.).min(limit)
    }

    pub(super) fn reserved_width(&self, window: &Window, cx: &App) -> Pixels {
        if self.pinned {
            self.width(window, cx) + PANEL_MARGIN * 2.
        } else {
            Pixels::ZERO
        }
    }

    fn project_page(&self, cx: &Context<Self>) -> gpui::Div {
        let colors = cx.theme();
        let hover = colors.accent;
        let matches = self.matching_tabs(cx);
        let pinned = matches.partition_point(|&i| i < self.pin_count);
        let row = |&i: &usize| {
            let tab = &self.files[i];
            let name = tab.name(cx);
            let path = tab
                .workspace
                .read(cx)
                .document
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| name.clone());
            let active = i == self.active;
            let dirty = tab.dirty(cx);
            div()
                .id(("file-tab", i))
                .group("file-tab")
                .debug_selector(|| format!("file-tab-{i}"))
                .aria_label(path.clone())
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .pl_2()
                .pr_1()
                .py_1()
                .mb_1()
                .rounded_md()
                .when(active, |row| {
                    row.bg(hover)
                        .text_color(colors.accent_foreground)
                        .font_semibold()
                })
                .hover(move |s| s.bg(hover))
                .on_drag(
                    TabDrag {
                        file: tab.workspace.clone(),
                        name: name.clone(),
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(i, window, cx)))
                .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                .child(tab.workspace.read(cx).file_icon(cx))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(self.pin_button(i, &name, cx))
                .child(
                    div()
                        .id("close")
                        .group("tab-close")
                        .debug_selector(|| format!("close-tab-{i}"))
                        .aria_label(if dirty {
                            format!("Close {name}, unsaved changes")
                        } else {
                            format!("Close {name}")
                        })
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(22.))
                        .rounded_sm()
                        .hover(|s| s.bg(colors.foreground.opacity(0.12)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(i, window, cx);
                        }))
                        .when(dirty, |button| {
                            button.child(
                                Icon::Circle
                                    .dot()
                                    .absolute()
                                    .group_hover("tab-close", |s| s.invisible()),
                            )
                        })
                        .child(Icon::Close.small().when(dirty, |icon| {
                            icon.invisible().group_hover("tab-close", |s| s.visible())
                        })),
                )
        };
        self.page_contents(&matches, pinned, row, cx)
    }

    fn panel(
        &self,
        width: Pixels,
        top: Pixels,
        bottom: Pixels,
        pages: gpui::Div,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme();
        let hover = colors.accent;
        // Docked tabs share the window tint. Floating tabs need their own
        // surface over the editor, including during live transparency previews.
        let background = if self.pinned {
            crate::theme::panel_background(cx, colors.popover)
        } else {
            let opacity = colors
                .tokens
                .background
                .background
                .as_solid()
                .map_or(1., |c| c.a);
            colors.popover.opacity(opacity)
        };
        let toggle_label = if self.pinned {
            "Show sidebar on hover"
        } else {
            "Keep sidebar open"
        };
        let offset = (width + px(16.)) * (self.slide * self.slide * (3. - 2. * self.slide) - 1.);
        let button = |id: &'static str, label: &'static str, icon: Icon, active: bool| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .h_8()
                .w_8()
                .min_w_0()
                .when(active, |b| b.bg(hover).text_color(colors.primary))
                .hover(move |s| s.bg(hover))
                .child(icon.medium())
        };
        gpui::deferred(
            div()
                .id("file-tabs")
                .on_scroll(cx.listener(Self::swipe_project))
                .debug_selector(|| "file-tabs".into())
                .absolute()
                .left(offset + PANEL_MARGIN)
                .top(top + PANEL_MARGIN)
                .bottom(bottom + PANEL_MARGIN)
                .w(width)
                .occlude()
                .rounded_lg()
                .shadow_lg()
                .bg(background)
                .text_color(colors.popover_foreground)
                .border_1()
                .border_color(colors.border)
                .flex()
                .flex_col()
                .text_size(typography::interface(cx))
                .p_2()
                .child(
                    div()
                        .flex()
                        .mb_1()
                        .flex_shrink_0()
                        .child(
                            button("open-files", "Open File", Icon::OpenFolder, false).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open(&OpenFiles, window, cx)
                                }),
                            ),
                        )
                        .child(
                            button("open-project", "Open Project", Icon::Folder, false).on_click(
                                cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                            ),
                        )
                        .child(
                            button(
                                "search-tabs",
                                "Search Tabs",
                                Icon::Search,
                                self.filter.is_some(),
                            )
                            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_filter(window, cx)),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            button("sidebar-mode", toggle_label, Icon::Sidebar, self.pinned)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pinned = !this.pinned;
                                    if let Err(err) =
                                        crate::settings::Settings::set_sidebar_mode(this.pinned, cx)
                                    {
                                        eprintln!("Could not save sidebar mode: {err}");
                                    }
                                    this.visible = true;
                                    this.slide = 1.;
                                    this.last_frame = None;
                                    #[cfg(target_os = "macos")]
                                    {
                                        this.outside = None;
                                    }
                                    if let Some(tab) = this.files.get(this.active) {
                                        tab.workspace.update(cx, |_, cx| cx.notify());
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(pages),
        )
        .with_priority(100)
    }

    fn page_contents<E: IntoElement>(
        &self,
        matches: &[usize],
        pinned: usize,
        row: impl Fn(&usize) -> E + Copy,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let count = matches.len();
        let colors = cx.theme();
        let hover = colors.accent;
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(self.project_label(cx))
            .when_some(self.filter.as_ref(), |panel, input| {
                panel.child(
                    div()
                        .mb_1()
                        .flex_shrink_0()
                        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                            cx.stop_propagation();
                            this.close_filter(window, cx);
                        }))
                        .child(Input::new(input).small().w_full().aria_label("Search tabs")),
                )
            })
            .when(pinned > 0, |panel| {
                panel
                    .child(
                        div()
                            .id("pinned-files")
                            .restrict_scroll_to_axis()
                            .max_h(gpui::relative(0.45))
                            .overflow_y_scroll()
                            .track_scroll(&self.pinned_scroll)
                            .on_drop(cx.listener(|this, drag, window, cx| {
                                this.drop_tab(true, drag, window, cx)
                            }))
                            .children(matches[..pinned].iter().map(row)),
                    )
                    .child(insertion_line(self.pinned_scroll.clone(), pinned))
            })
            .child(
                div()
                    .id("new-tab")
                    .debug_selector(|| "new-tab".into())
                    .aria_label("New Tab")
                    .tooltip(|window, cx| Tooltip::new("New Tab").build(window, cx))
                    .cursor_pointer()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .py_2()
                    .mb_1()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_tab(&NewTab, window, cx);
                    }))
                    .child(Icon::Plus.normal()),
            )
            .child(
                div()
                    .id("file-list")
                    .restrict_scroll_to_axis()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_drop(
                        cx.listener(|this, drag, window, cx| {
                            this.drop_tab(false, drag, window, cx)
                        }),
                    )
                    .children(matches[pinned..].iter().map(row))
                    .when(count == 0 && self.filter.is_some(), |list| {
                        list.child(
                            div()
                                .p_2()
                                .text_size(typography::secondary(cx))
                                .text_color(colors.muted_foreground)
                                .child("No matching tabs"),
                        )
                    }),
            )
            .child(insertion_line(self.scroll.clone(), count - pinned))
    }
}

impl Render for Tabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.width(window, cx);
        let bottom = super::status_height(cx, Workspace::window_inset(window));
        let top = gpui_component::TITLE_BAR_HEIGHT;
        if let Some(previous) = self.last_frame.take() {
            let now = Instant::now();
            let delta = now.duration_since(previous).as_secs_f32() / 0.15;
            self.slide = (self.slide + if self.visible { delta } else { -delta }).clamp(0., 1.);
            if self.slide != if self.visible { 1. } else { 0. } {
                self.last_frame = Some(now);
                window.request_animation_frame();
            }
        }
        let active = self.files.get(self.active);
        let content = if let Some(tab) = active.filter(|tab| !tab.workspace.read(cx).welcome) {
            tab.workspace.clone().into_any_element()
        } else {
            super::window_frame(cx)
                .when_some(self.empty_focus.as_ref(), |frame, focus| {
                    frame.track_focus(focus)
                })
                .child(self.page_layout(active, window, cx))
                .child(
                    super::status_bar(cx).child(
                        div()
                            .flex()
                            .items_center()
                            .px(Workspace::window_inset(window))
                            .pb(Workspace::window_inset(window))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .child(super::explorer::button(cx.weak_entity(), cx))
                                    .children(active.and_then(|tab| {
                                        let workspace = tab.workspace.read(cx);
                                        workspace.terminal.as_ref()?;
                                        Some(
                                            div()
                                                .flex()
                                                .items_center()
                                                .min_w_0()
                                                .ml_2()
                                                .gap_2()
                                                .child(workspace.file_icon(cx))
                                                .child(
                                                    div().min_w_0().truncate().child(tab.name(cx)),
                                                ),
                                        )
                                    })),
                            )
                            .child(Self::finder_button(cx.weak_entity(), cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .justify_end()
                                    .when(self.detection.python_project, |d| {
                                        d.child(Self::environment_button(
                                            cx.weak_entity(),
                                            self.environment_label(),
                                            cx,
                                        ))
                                    })
                                    .child(super::problems::counters(&Default::default(), cx)),
                            ),
                    ),
                )
                .into_any_element()
        };
        let frame = div().relative().size_full().flex().flex_col();
        #[cfg(target_os = "macos")]
        let frame = frame.child(super::title_bar(
            div()
                .id("title-logo")
                .w_full()
                .flex()
                .justify_center()
                .when(self.pin_count == 0, |d| {
                    d.aria_label(crate::APP_TITLE).child(Icon::title_logo(cx))
                }),
            cx,
        ));
        frame
            .when(!cfg!(target_os = "macos"), |d| d.pt(top))
            .key_context("PydeTabs")
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::close_project))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::toggle_finder))
            .on_action(cx.listener(Self::toggle_grep))
            .on_action(cx.listener(Self::toggle_palette))
            .on_action(
                cx.listener(|this, _: &super::OpenFolder, window, cx| {
                    this.choose_folder(window, cx)
                }),
            )
            .on_action(cx.listener(Self::switch_pin))
            .child(div().flex_1().min_h_0().child(content))
            .children(self.environment_notice(cx))
            .when(self.pin_count > 0, |root| {
                root.child(self.numbers(window, cx))
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right(px(6.) + Workspace::window_inset(window))
                    .h(top)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("open-settings")
                            .aria_label("Settings")
                            .tooltip(|window, cx| Tooltip::new("Settings").build(window, cx))
                            .occlude()
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(cx.theme().muted_foreground)
                            .hover(|s| s.bg(cx.theme().accent).text_color(cx.theme().foreground))
                            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(crate::settings::OpenSettings), cx);
                            })
                            .child(Icon::Gear.medium()),
                    ),
            )
            .children(
                self.finder
                    .clone()
                    .map(|picker| gpui::deferred(picker).with_priority(115)),
            )
            .when(
                !self.pinned && self.explorer.is_none() && self.finder.is_none(),
                |root| root.child(self.edge(width + PANEL_MARGIN, top, cx)),
            )
            .children(
                self.explorer
                    .clone()
                    .map(|explorer| gpui::deferred(explorer).with_priority(110)),
            )
            .when(self.slide > 0., |root| {
                let pages = self.project_pages(window, cx);
                root.child(self.panel(width, top, bottom, pages, cx))
            })
    }
}

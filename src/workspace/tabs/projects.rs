//! A window keeps one live tab group per open project. Only the active group renders.
use super::{Document, Tabs, welcome::History};
use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels,
    PromptLevel, Render, ScrollEvent, StatefulInteractiveElement, Styled, TouchPhase, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, StyledExt,
    menu::{ContextMenuExt, PopupMenuItem},
    tooltip::Tooltip,
};
use std::time::{Duration, Instant};
use std::{cell::RefCell, collections::VecDeque, path::PathBuf, rc::Rc};

pub(crate) struct Projects {
    groups: Vec<Entity<Tabs>>,
    pub(super) shells: Vec<crate::workspace::terminal::Shell>,
    pub(super) split: Entity<crate::workspace::ResizableState>,
    active: usize,
    history: Rc<RefCell<History>>,
    swipe: Swipe,
    switcher_scroll: gpui::ScrollHandle,
    project_menu: Option<gpui::WeakEntity<gpui_component::menu::PopupMenu>>,
    dragging: Option<gpui::WeakEntity<ProjectDrag>>,
}

#[derive(Clone)]
struct ProjectDrag {
    target: gpui::EntityId,
    name: String,
}

impl Render for ProjectDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .shadow_md()
            .px_2()
            .py_1()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_size(super::typography::secondary(cx))
            .child(self.name.clone())
    }
}

impl Projects {
    // The active button is wider, so use actual midpoints rather than equal slots.
    fn drop_position(&self, x: Pixels) -> (usize, Pixels) {
        let scroll = &self.switcher_scroll;
        let offset = scroll.offset().x;
        let mut edge = scroll.bounds().left();
        for i in 0..self.groups.len() {
            let Some(button) = scroll.bounds_for_item(i) else {
                continue;
            };
            if x < button.center().x + offset {
                return (i, (edge + button.left() + offset) / 2.);
            }
            edge = button.right() + offset;
        }
        (self.groups.len(), edge)
    }

    fn drop_project(&mut self, drag: &ProjectDrag, x: Pixels, cx: &mut Context<Self>) {
        self.dragging = None;
        let Some(from) = self
            .groups
            .iter()
            .position(|g| g.entity_id() == drag.target)
        else {
            return;
        };
        let (slot, _) = self.drop_position(x);
        let to = slot - usize::from(from < slot);
        if from == to {
            return;
        }
        let active = self.groups[self.active].clone();
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        self.active = self.groups.iter().position(|g| *g == active).unwrap();
        self.swipe = Swipe::default();
        active.update(cx, |tabs, cx| {
            tabs.project_motion = None;
            cx.notify();
        });
        cx.notify();
    }
}

pub(super) struct ProjectMotion {
    neighbor: gpui::WeakEntity<Tabs>,
    offset: f32,
    released: Option<Instant>,
}

#[derive(Default)]
struct Swipe {
    phased: bool,
    offset: f32,
    vertical: Pixels,
    horizontal: bool,
    ignored: bool,
    travel: VecDeque<(Instant, Pixels)>,
    idle: Option<gpui::Task<()>>,
}

impl Swipe {
    const FLICK_WINDOW: Duration = Duration::from_millis(125);

    // Measure net movement just before lift-off. A pause or reversal should
    // cancel the flick even when the beginning of the gesture was fast.
    fn flicked(&self, now: Instant) -> bool {
        let recent = self
            .travel
            .iter()
            .rev()
            .take_while(|(time, _)| now.duration_since(*time) <= Self::FLICK_WINDOW)
            .fold(px(0.), |total, (_, delta)| total + *delta);
        self.phased && self.offset != 0. && recent * self.offset.signum() >= px(21.)
    }
}

impl Projects {
    fn drag(
        &mut self,
        event: &ScrollEvent,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.touch_phase == TouchPhase::Started {
            self.swipe = Swipe {
                phased: true,
                ..Default::default()
            };
        }
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.release(event.touch_phase == TouchPhase::Cancelled, window, cx);
            // macOS reports inertial movement as Moved until the next gesture.
            self.swipe.ignored = true;
            return;
        }
        if !self.swipe.phased {
            // Wheel devices without touch phases use a quiet interval as release.
            self.swipe.idle = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| this.release(false, window, cx));
            }));
        }
        if self.swipe.ignored {
            return;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let swipe = &mut self.swipe;
        let distance = width * swipe.offset + delta.x;
        if !swipe.horizontal {
            swipe.vertical += delta.y.abs();
            if swipe.vertical > px(8.) && swipe.vertical > distance.abs() {
                swipe.ignored = true;
                return;
            }
            swipe.horizontal = distance.abs() > px(2.) && distance.abs() > swipe.vertical * 1.5;
        }
        // Clamp the displacement itself, so reversing after a long drag responds immediately.
        let previous = swipe.offset;
        swipe.offset = (distance / width).clamp(
            if self.active + 1 < self.groups.len() {
                -1.
            } else {
                0.
            },
            if self.active > 0 { 1. } else { 0. },
        );
        if swipe.phased {
            let now = Instant::now();
            // A deliberate reversal cancels the earlier flick, even within the window.
            if delta.x.abs() >= px(3.) && delta.x * previous < px(0.) {
                swipe.travel.clear();
            }
            while swipe
                .travel
                .front()
                .is_some_and(|(time, _)| now.duration_since(*time) > Swipe::FLICK_WINDOW)
            {
                swipe.travel.pop_front();
            }
            swipe
                .travel
                .push_back((now, width * (swipe.offset - previous)));
        }
        if swipe.horizontal {
            let offset = swipe.offset;
            self.show_offset(offset, false, cx);
        }
    }

    fn show_offset(&self, offset: f32, released: bool, cx: &mut Context<Self>) {
        let neighbor = self
            .active
            .saturating_add_signed(if offset > 0. { -1 } else { 1 });
        self.animate_from(neighbor, offset, released, cx);
    }

    fn animate_from(&self, neighbor: usize, offset: f32, released: bool, cx: &mut Context<Self>) {
        let motion = (offset != 0.).then(|| ProjectMotion {
            neighbor: self.groups[neighbor].downgrade(),
            offset,
            released: released.then(Instant::now),
        });
        self.groups[self.active].update(cx, |tabs, cx| {
            tabs.project_motion = motion;
            cx.notify();
        });
    }

    fn release(&mut self, cancelled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let swipe = std::mem::take(&mut self.swipe);
        if !swipe.horizontal {
            return;
        }
        let mut offset = swipe.offset;
        if !cancelled && (offset.abs() > 0.5 || swipe.flicked(Instant::now())) {
            let index = if offset > 0. {
                self.active - 1
            } else {
                self.active + 1
            };
            self.select(index, window, cx);
            offset -= offset.signum();
        }
        self.show_offset(offset, true, cx);
    }
}

impl Projects {
    pub(crate) fn new(
        folder: Option<PathBuf>,
        documents: Vec<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(target_os = "macos")]
        crate::workspace::macos::install_line_shortcuts(window, cx);
        let handle = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(projects) = handle.upgrade() else {
                return true;
            };
            let dirty = projects
                .read(cx)
                .groups
                .iter()
                .flat_map(|group| &group.read(cx).files)
                .filter(|tab| tab.dirty(cx))
                .map(|tab| tab.name(cx))
                .collect::<Vec<_>>();
            if dirty.is_empty() {
                return true;
            }
            let answer = window.prompt(
                PromptLevel::Warning,
                "Discard unsaved changes and close Pyde?",
                Some(&dirty.join("\n")),
                &["Cancel", "Discard"],
                cx,
            );
            window
                .spawn(cx, async move |cx| {
                    if matches!(answer.await, Ok(1)) {
                        let _ = cx.update(|window, _| window.remove_window());
                    }
                })
                .detach();
            false
        });
        let history = Rc::new(RefCell::new(History::load()));
        let owner = cx.weak_entity();
        let first = cx.new(|cx| Tabs::new(owner, history.clone(), folder, documents, window, cx));
        // Shell discovery is window-wide. New projects can render the complete
        // New Tab grid on their first frame instead of adding rows mid-slide.
        cx.spawn(async move |this, cx| {
            let shells = cx
                .background_executor()
                .spawn(async { crate::workspace::terminal::discover() })
                .await;
            let _ = this.update(cx, |projects, cx| {
                projects.shells = shells;
                projects.groups[projects.active].update(cx, |_, cx| cx.notify());
            });
        })
        .detach();
        Self {
            groups: vec![first],
            shells: Vec::new(),
            split: cx.new(|_| Default::default()),
            active: 0,
            history,
            swipe: Swipe::default(),
            switcher_scroll: gpui::ScrollHandle::new(),
            project_menu: None,
            dragging: None,
        }
    }

    fn open(
        &mut self,
        root: PathBuf,
        entry: Option<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self
            .groups
            .iter()
            .position(|group| group.read(cx).project.as_ref() == Some(&root))
        {
            self.history.borrow_mut().opened(&root);
            self.select(index, window, cx);
            if let Some(doc) = entry {
                self.groups[index].update(cx, |tabs, cx| tabs.open_tabs(vec![doc], window, cx));
            }
            return;
        }
        let current = self.groups[self.active].read(cx);
        let empty = current.project.is_none() && current.files.is_empty();
        let visible = current.visible;
        self.deactivate(cx);
        crate::settings::folder(Some(&root), cx);
        let owner = cx.weak_entity();
        let group = cx.new(|cx| {
            Tabs::new(
                owner,
                self.history.clone(),
                Some(root),
                entry.into_iter().collect(),
                window,
                cx,
            )
        });
        if empty {
            self.groups[self.active] = group;
        } else {
            let previous = self.active;
            self.active = self.groups.len();
            self.groups.push(group);
            if visible || self.groups[self.active].read(cx).pinned {
                self.groups[self.active].update(cx, |tabs, _| {
                    tabs.visible = true;
                    tabs.slide = 1.;
                });
                self.animate_from(previous, 1., true, cx);
            }
        }
        cx.notify();
    }

    fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.swipe = Swipe::default();
        self.groups[self.active].update(cx, |tabs, _| {
            tabs.project_motion = None;
            tabs.filter = None;
            tabs.explorer = None;
            tabs.last_frame = None;
            #[cfg(target_os = "macos")]
            {
                tabs.outside = None;
            }
        });
    }

    fn request_close(
        &mut self,
        target: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.groups.iter().find(|g| g.entity_id() == target) else {
            return;
        };
        let tabs = group.read(cx);
        if tabs.project.is_none() {
            return;
        }
        let dirty = tabs
            .files
            .iter()
            .filter(|tab| tab.dirty(cx))
            .map(|tab| tab.name(cx))
            .collect::<Vec<_>>();
        let running = tabs
            .files
            .iter()
            .map(|tab| &tab.workspace)
            .chain(tabs.welcome_panel.iter())
            .any(|w| {
                let w = w.read(cx);
                w.run_task.is_some() || w.terminal.as_ref().is_some_and(|t| t.read(cx).running())
            });
        if dirty.is_empty() && !running {
            return self.remove_project(target, window, cx);
        }
        let confirm = match (dirty.is_empty(), running) {
            (true, _) => "Stop and Close",
            (false, true) => "Discard Changes, Stop and Close",
            (false, false) => "Discard Changes and Close",
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Close {}?", tabs.project_title().0),
            Some(&dirty.join("\n")),
            &["Cancel", confirm],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update_in(cx, |projects, window, cx| {
                    projects.remove_project(target, window, cx)
                });
            }
        })
        .detach();
    }

    fn remove_project(
        &mut self,
        target: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .groups
            .iter()
            .position(|group| group.entity_id() == target)
        else {
            return;
        };
        let closing_active = index == self.active;
        if self.groups.len() == 1 {
            self.deactivate(cx);
            crate::settings::folder(None, cx);
            let owner = cx.weak_entity();
            self.groups[0] =
                cx.new(|cx| Tabs::new(owner, self.history.clone(), None, vec![], window, cx));
        } else {
            if closing_active {
                let adjacent = if index + 1 < self.groups.len() {
                    index + 1
                } else {
                    index - 1
                };
                self.select(adjacent, window, cx);
            } else {
                self.swipe = Swipe::default();
            }
            let removed = self.groups.remove(index);
            if index < self.active {
                self.active -= 1;
            }
            self.groups[self.active].update(cx, |tabs, cx| {
                if !closing_active {
                    tabs.project_motion = None;
                }
                cx.notify();
            });
            if closing_active {
                // Keep the outgoing page alive just for the slide, not its processes.
                removed.update(cx, |tabs, cx| {
                    for workspace in tabs
                        .files
                        .iter()
                        .map(|tab| &tab.workspace)
                        .chain(tabs.welcome_panel.iter())
                    {
                        workspace.update(cx, |w, _| w.run_task = None);
                    }
                });
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(170))
                        .await;
                    drop(removed);
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == self.active || index >= self.groups.len() {
            return;
        }
        let visible = self.groups[self.active].read(cx).visible;
        self.deactivate(cx);
        let previous = self.active;
        self.active = index;
        let root = self.groups[index].read(cx).project.clone();
        crate::settings::folder(root.as_deref(), cx);
        self.groups[index].update(cx, |tabs, cx| {
            tabs.pinned = cx.global::<crate::settings::Settings>().sidebar_always_open;
            tabs.visible = visible || tabs.pinned;
            tabs.slide = if tabs.visible { 1. } else { 0. };
            if tabs.pending_last_close && tabs.files.is_empty() {
                tabs.after_last_close(window, cx);
            } else {
                tabs.focus_active(window, cx);
            }
            cx.notify();
        });
        self.animate_from(previous, if previous < index { 1. } else { -1. }, true, cx);
        cx.notify();
    }
}

impl Render for Projects {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.groups[self.active].clone()
    }
}

#[cfg(test)]
impl Projects {
    pub(in crate::workspace) fn finish_transition(&self, cx: &mut Context<Self>) {
        self.groups[self.active].update(cx, |tabs, cx| {
            tabs.project_motion = None;
            cx.notify();
        });
    }

    pub(in crate::workspace) fn current(&self) -> Entity<Tabs> {
        self.groups[self.active].clone()
    }
}

impl Tabs {
    pub(super) fn is_foreground(&self, cx: &Context<Self>) -> bool {
        self.projects
            .as_ref()
            .and_then(|p| p.upgrade())
            .is_none_or(|owner| {
                let projects = owner.read(cx);
                projects.groups[projects.active].entity_id() == cx.entity_id()
            })
    }

    pub(super) fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(terminal) = self
            .files
            .get(self.active)
            .and_then(|tab| tab.workspace.read(cx).terminal.as_ref())
        {
            terminal.focus_handle(cx).focus(window, cx);
            return;
        }
        match self.files.get(self.active) {
            Some(tab) if !tab.workspace.read(cx).welcome => tab
                .workspace
                .read(cx)
                .editor
                .focus_handle(cx)
                .focus(window, cx),
            Some(_) => self.focus_page(window, cx),
            None => self.focus_empty(window, cx),
        }
    }
    pub(super) fn close_project(
        &mut self,
        _: &crate::workspace::CloseProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.projects.clone() else {
            return;
        };
        let target = cx.entity_id();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |projects, cx| {
                projects.request_close(target, window, cx)
            });
        });
    }

    fn close_project_button(cx: &Context<Self>) -> impl IntoElement {
        let hover = cx.theme().foreground.opacity(0.12);
        div()
            .id("close-project")
            .debug_selector(|| "close-project".into())
            .aria_label("Close Project")
            .tooltip(|window, cx| Tooltip::new("Close Project").build(window, cx))
            .absolute()
            .right(px(2.))
            .size(px(20.))
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .invisible()
            .group_hover("project-title", |s| s.visible())
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_project(&crate::workspace::CloseProject, window, cx);
            }))
            .child(crate::icons::Icon::Close.at(11.))
    }

    pub(super) fn project_pages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut pages = div().relative().flex_1().min_h_0().overflow_hidden();
        let mut offset = 0.;
        if let Some(motion) = &self.project_motion {
            let t = motion
                .released
                .map_or(0., |start| start.elapsed().as_secs_f32() / 0.15);
            if t < 1.
                && let Some(previous) = motion.neighbor.upgrade()
            {
                offset = motion.offset * (1. - t).powi(3);
                let outgoing = previous.update(cx, |tabs, cx| tabs.project_page(cx));
                pages = pages.child(
                    div()
                        .id("outgoing-project")
                        .absolute()
                        .size_full()
                        .left(gpui::relative(offset - motion.offset.signum()))
                        .child(outgoing),
                );
                if motion.released.is_some() {
                    window.request_animation_frame();
                }
            } else {
                self.project_motion = None;
            }
        }
        let pages = pages
            .child(
                self.project_page(cx)
                    .absolute()
                    .left(gpui::relative(offset)),
            )
            .when(offset != 0., |d| {
                d.child(div().absolute().size_full().block_mouse_except_scroll())
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(pages)
            .children(self.project_switcher(offset.abs(), cx))
    }

    fn project_title(&self) -> (String, String) {
        let name = self
            .project
            .as_ref()
            .map(|root| {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "Standalone".into());
        let path = self
            .project
            .as_ref()
            .map_or_else(|| name.clone(), |root| root.display().to_string());
        (name, path)
    }

    pub(super) fn project_label(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.project.as_ref()?;
        let (name, path) = self.project_title();
        Some(
            div()
                .id("current-project")
                .group("project-title")
                .relative()
                .debug_selector(|| "current-project".into())
                .flex()
                .items_center()
                .gap_2()
                .pl_2()
                .pr(px(24.))
                .py_1()
                .mb_1()
                .flex_shrink_0()
                .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_semibold()
                        .child(name),
                )
                .child(Self::close_project_button(cx)),
        )
    }

    fn project_switcher(&self, progress: f32, cx: &Context<Self>) -> Option<impl IntoElement> {
        let owner = self.projects.as_ref()?.upgrade()?;
        let projects = owner.read(cx);
        let count = projects.groups.len();
        if count < 2 {
            return None;
        }
        let active = projects.active;
        let colors = cx.theme();
        let font = super::typography::secondary(cx);
        let compact = font * if count >= 10 { 2.5 } else { 2. };
        let neighbor = self
            .project_motion
            .as_ref()
            .map(|motion| motion.neighbor.entity_id())
            .filter(|id| projects.groups.iter().any(|group| group.entity_id() == *id));
        // A closing page can still slide out after its button has been removed.
        // Give its full share of the row to the new active button immediately.
        let progress = if neighbor.is_some() { progress } else { 0. };
        let buttons = projects.groups.iter().enumerate().map(|(i, group)| {
            let selected = i == active;
            let (name, _) = if selected {
                self.project_title()
            } else {
                group.read(cx).project_title()
            };
            let tooltip = name.clone();
            let weight = if selected {
                1. - progress
            } else if Some(group.entity_id()) == neighbor {
                progress
            } else {
                0.
            };
            let owner = owner.clone();
            let drag_owner = owner.downgrade();
            let menu_owner = owner.downgrade();
            let target = group.entity_id();
            let closable = if selected {
                self.project.is_some()
            } else {
                group.read(cx).project.is_some()
            };
            let number = i + 1;
            let button = div()
                .id(("project-button", number))
                .relative()
                .when(selected, |d| d.group("project-title"))
                .debug_selector(move || format!("project-button-{number}"))
                .aria_label(format!("Project {number}: {name}"))
                .when(
                    projects
                        .project_menu
                        .as_ref()
                        .and_then(|m| m.upgrade())
                        .is_none(),
                    |d| {
                        d.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    },
                )
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .overflow_hidden()
                .flex_basis(compact + font * 3. * weight)
                .flex_shrink_0()
                .flex_grow(weight)
                .h(font * 2.2)
                .px_1()
                .bg(colors.secondary.blend(colors.primary.opacity(weight)))
                .text_color(
                    colors
                        .secondary_foreground
                        .blend(colors.primary_foreground.opacity(weight)),
                )
                .when(!selected, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(colors.accent).text_color(colors.accent_foreground))
                })
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .on_drag(
                    ProjectDrag {
                        target,
                        name: name.clone(),
                    },
                    move |drag, _, _, cx| {
                        let preview = cx.new(|_| drag.clone());
                        let _ = drag_owner.update(cx, |projects, _| {
                            projects.dragging = Some(preview.downgrade())
                        });
                        preview
                    },
                )
                .on_click(move |_, window, cx| {
                    owner.update(cx, |projects, cx| projects.select(i, window, cx))
                })
                .child(
                    div()
                        .min_w_0()
                        .when(selected && closable, |d| d.mx(px(18.)))
                        .truncate()
                        .text_center()
                        .font_semibold()
                        .opacity((2. * weight - 1.).abs())
                        .child(if weight > 0.5 {
                            name
                        } else {
                            number.to_string()
                        }),
                )
                .when(selected && closable && weight > 0.5, |d| {
                    d.child(Self::close_project_button(cx))
                });
            if !closable {
                return button.into_any_element();
            }
            button
                .context_menu(move |menu, _, cx| {
                    let handle = cx.weak_entity();
                    let _ = menu_owner.update(cx, |projects, cx| {
                        projects.project_menu = Some(handle);
                        cx.notify();
                    });
                    let dismissed = menu_owner.clone();
                    cx.on_release(move |_, cx| {
                        let _ = dismissed.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                    let owner = menu_owner.clone();
                    menu.item(
                        PopupMenuItem::element(|_, cx| {
                            div()
                                .text_size(super::typography::interface(cx))
                                .child("Close Project")
                        })
                        .accessibility_label("Close Project")
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |projects, cx| {
                                projects.request_close(target, window, cx)
                            });
                        }),
                    )
                })
                .into_any_element()
        });
        projects.switcher_scroll.scroll_to_item(active);
        let marker_owner = owner.downgrade();
        let marker = gpui::canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                let Some(owner) = marker_owner.upgrade() else {
                    return;
                };
                let projects = owner.read(cx);
                let bounds = projects.switcher_scroll.bounds();
                let pointer = window.mouse_position();
                if !bounds.contains(&pointer)
                    || projects
                        .dragging
                        .as_ref()
                        .and_then(|d| d.upgrade())
                        .is_none()
                {
                    return;
                }
                let (_, x) = projects.drop_position(pointer.x);
                let line = gpui::Bounds::new(
                    gpui::point(x - px(1.), bounds.top()),
                    gpui::size(px(2.), bounds.size.height),
                );
                window.paint_quad(gpui::fill(line, cx.theme().primary));
            },
        )
        .absolute()
        .size_full();
        let drop_owner = owner.clone();
        Some(
            div()
                .id("project-switcher")
                .debug_selector(|| "project-switcher".into())
                .flex()
                .flex_shrink_0()
                .w_full()
                .mt_2()
                .gap_1()
                .text_size(font)
                .overflow_x_scroll()
                .track_scroll(&projects.switcher_scroll)
                .on_drop(move |drag: &ProjectDrag, window, cx| {
                    drop_owner.update(cx, |projects, cx| {
                        projects.drop_project(drag, window.mouse_position().x, cx)
                    });
                })
                .children(buttons)
                .child(marker),
        )
    }

    pub(super) fn swipe_project(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.projects.as_ref().and_then(|owner| owner.upgrade()) else {
            return;
        };
        if cx.has_active_drag() || owner.read(cx).groups.len() < 2 {
            return;
        }
        let width = self.scroll.bounds().size.width.max(px(1.));
        let event = event.clone();
        let source = cx.entity();
        window.defer(cx, move |window, cx| {
            owner.update(cx, |projects, cx| {
                if projects.groups[projects.active] == source {
                    projects.drag(&event, width, window, cx);
                }
            })
        });
    }

    pub(super) fn switch_folder(
        &mut self,
        root: PathBuf,
        entry: Option<Document>,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.projects.clone() else {
            return;
        };
        // Leave other standalone pages intact, but don't spawn a replacement
        // just before handing the empty standalone group to the new project.
        if self.project.is_none()
            && self.files.len() == 1
            && page.is_some()
            && self.active_page(cx) == page
        {
            self.files.clear();
            self.pin_count = 0;
        } else {
            self.dismiss_page(page, window, cx);
        }
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |projects, cx| projects.open(root, entry, window, cx));
        });
    }
}

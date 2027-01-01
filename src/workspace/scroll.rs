//! Keep a scroll already in progress on its original pane when a floating
//! surface moves under the pointer. Leave ordinary scrolling to GPUI.
use super::{Workspace, call_stack::DebugTab};
use gpui::{
    Context, DispatchPhase, HitboxBehavior, IntoElement, ScrollEvent, ScrollHandle, Styled,
    TouchPhase, canvas, point, px,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Editor,
    Notebook,
    Outline,
    Output,
    Diagnostics,
    Variables,
    Stack,
}

#[derive(Clone, Copy)]
struct ScrollOwner {
    pane: Pane,
    position: gpui::Point<gpui::Pixels>,
    last: Instant,
}

#[derive(Default, Clone)]
pub(super) struct Gesture(Rc<Cell<Option<ScrollOwner>>>);

impl Gesture {
    fn redirect(&self, event: &ScrollEvent, under_pointer: Option<Pane>) -> Option<Pane> {
        // Wheel mice only emit Moved. macOS also sends momentum as Moved
        // immediately after Ended, so keep the owner briefly for that tail.
        let now = Instant::now();
        let previous = self.0.take().filter(|owner| {
            // A popup can flip under a stationary pointer between trackpad
            // strokes. Only moving onto it or clicking should give it control.
            (under_pointer.is_none() && owner.position == event.position)
                || (event.touch_phase != TouchPhase::Started
                    && now.duration_since(owner.last) < Duration::from_millis(150))
        });
        let pane = previous.map(|owner| owner.pane).or(under_pointer)?;
        let redirected = Some(pane) != under_pointer;
        if event.touch_phase != TouchPhase::Cancelled {
            // Redirected events over a popup aren't fresh hits on the pane.
            let position = previous
                .filter(|_| redirected)
                .map_or(event.position, |owner| owner.position);
            self.0.set(Some(ScrollOwner {
                pane,
                position,
                last: now,
            }));
        }
        redirected.then_some(pane)
    }
}

pub(super) fn reveal(scroll: &gpui::ListState, index: usize) {
    if scroll.bounds_for_item(index).is_some() {
        scroll.scroll_to_reveal_item(index);
    } else {
        scroll.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
    }
}

impl Workspace {
    pub(super) fn scroll_guard(&self, cx: &Context<Self>) -> impl IntoElement {
        let editor = self.editor.clone();
        let gesture = self.scroll_gesture.clone();
        let notebook = self
            .notebook
            .clone()
            .filter(|_| !self.problem_rows.is_empty());
        let view = cx.entity().entity_id();
        let mut lists = Vec::new();
        let mut panes = Vec::new();
        if let Some(book) = &self.notebook {
            lists.push((
                Pane::Notebook,
                book.read(cx).scroll.clone(),
                book.entity_id(),
            ));
            panes.push((Pane::Variables, self.variables_scroll.clone()));
        } else {
            panes.push((Pane::Output, self.output_scroll.clone()));
        }
        if !self.problem_rows.is_empty() {
            lists.push((Pane::Diagnostics, self.problems_scroll.clone(), view));
        }
        if let Some(preview) = &self.markdown {
            panes.push((
                Pane::Outline,
                preview.outline_scroll.0.borrow().base_handle.clone(),
            ));
        }
        if self.debug_commands.is_some() {
            panes.push(match self.debug_tab {
                DebugTab::Variables => (Pane::Variables, self.variables_scroll.clone()),
                DebugTab::CallStack => (Pane::Stack, self.stack_scroll.clone()),
            });
        }
        // This hitbox sits above the panes but below deferred popups. A new
        // gesture on a popup therefore never acquires a background pane.
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let reset = gesture.clone();
                window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        reset.0.set(None);
                    }
                });
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let target = if !hitbox.should_handle_scroll(window) {
                        None
                    } else if editor.read(cx).input_bounds().contains(&event.position) {
                        Some(Pane::Editor)
                    } else if let Some((pane, _, _)) = lists
                        .iter()
                        .find(|(_, list, _)| list.viewport_bounds().contains(&event.position))
                    {
                        Some(*pane)
                    } else {
                        panes
                            .iter()
                            .find(|(_, handle)| handle.bounds().contains(&event.position))
                            .map(|(pane, _)| *pane)
                    };
                    let redirect = gesture.redirect(event, target);
                    if redirect.or(target) == Some(Pane::Notebook)
                        && let Some(book) = &notebook
                    {
                        book.update(cx, |book, cx| book.pause_diagnostic_hover(cx));
                    }
                    let Some(owner) = redirect else {
                        return;
                    };
                    if owner == Pane::Editor {
                        editor.update(cx, |state, cx| {
                            let delta = event
                                .delta
                                .pixel_delta(state.line_height().unwrap_or(window.line_height()));
                            if delta.x == px(0.) {
                                state.scroll_by_y_f64(f64::from(f32::from(delta.y)), cx);
                            } else {
                                state.set_scroll_offset(state.scroll_offset() + delta, cx);
                            }
                        });
                    } else if let Some((_, list, entity)) =
                        lists.iter().find(|(pane, _, _)| *pane == owner)
                    {
                        let delta = event.delta.pixel_delta(window.line_height());
                        list.scroll_by(-if delta.y == px(0.) { delta.x } else { delta.y });
                        cx.notify(*entity);
                    } else if let Some((_, handle)) = panes.iter().find(|(pane, _)| *pane == owner)
                    {
                        scroll_list(handle, event, window.line_height(), owner == Pane::Output);
                        cx.notify(view);
                    }
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

fn scroll_list(
    handle: &ScrollHandle,
    event: &ScrollEvent,
    line_height: gpui::Pixels,
    horizontal: bool,
) {
    let mut delta = event.delta.pixel_delta(line_height);
    if !horizontal {
        delta = point(px(0.), if delta.y == px(0.) { delta.x } else { delta.y });
    }
    handle.set_offset(handle.offset() + delta);
}

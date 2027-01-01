use super::{PythonEditor, typography};
use crate::icons::Icon;
use gpui::{
    AvailableSpace, Context, Entity, InteractiveElement, IntoElement, ParentElement, Pixels,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, canvas, deferred, div, point, px,
    size,
};
use gpui_component::{
    ActiveTheme, ThemeStyled,
    input::{CodeActionItem, EditorState, InputEvent, RopeExt, ToggleCodeActions},
    tooltip::Tooltip,
};

const WIDTH: Pixels = px(12.);
pub(super) const GUTTER_WIDTH: Pixels = px(16.);

pub(super) struct Menu {
    items: Vec<CodeActionItem>,
    pub(super) selected: usize,
    scroll: ScrollHandle,
    selection: std::ops::Range<usize>,
}

impl Menu {
    pub(super) fn popup(
        &self,
        editor: Entity<EditorState>,
        cx: &Context<PythonEditor>,
    ) -> impl IntoElement {
        let font = typography::secondary(cx);
        let accent = cx.theme().accent;
        let mut menu = div()
            .id("action-menu")
            .debug_selector(|| "action-menu".into())
            .occlude()
            .popover_style(cx)
            .p_1()
            .text_size(font)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_actions(cx)));
        for (index, item) in self.items.iter().enumerate() {
            let mut row = div()
                .id(index)
                .relative()
                .px_2()
                .py_1()
                .rounded(cx.theme().radius / 2.)
                .hover(move |row| row.bg(accent))
                .child(super::problems::diagnostic_message(
                    ("action", index),
                    &item.action.title,
                    cx,
                ))
                // Keep the Markdown view from taking focus or swallowing clicks.
                .child(
                    div()
                        .id("choose-action")
                        .absolute()
                        .inset_0()
                        .aria_label(item.action.title.clone())
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_action(index, window, cx)
                        })),
                );
            if index == self.selected {
                row = row.bg(accent).text_color(cx.theme().accent_foreground);
            }
            menu = menu.child(row);
        }
        let controls = cx.entity();
        deferred(
            canvas(
                move |_, window, cx| {
                    let geometry = editor.read(cx).prepaint_caret_geometry()?;
                    let caret = geometry.cursor_bounds().origin;
                    let top = caret.y + geometry.scroll_offset().y;
                    let below = top + geometry.line_height() + px(4.);
                    let room = window.bounds().size;
                    let area = controls.read(cx).overlay_area(
                        geometry.input_bounds(),
                        top,
                        top + geometry.line_height(),
                    )?;
                    let above = top - area.top() - px(8.);
                    let remaining = area.bottom() - below - px(4.);
                    let mut popup = menu
                        .max_w((room.width - px(8.)).min(font * 44.))
                        .max_h(above.max(remaining).min(font * 22.))
                        .into_any_element();
                    let extent = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let x = caret.x.min(room.width - extent.width - px(4.)).max(px(4.));
                    let y = if extent.height > remaining && above > remaining {
                        top - extent.height - px(4.)
                    } else {
                        below
                    };
                    popup.prepaint_at(point(x, y), window, cx);
                    Some(popup)
                },
                |_, popup, window, cx| {
                    if let Some(mut popup) = popup {
                        popup.paint(window, cx);
                    }
                },
            )
            .absolute(),
        )
    }
}

impl PythonEditor {
    pub(super) fn track_actions(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        // Use the editor's provider and trigger, replacing only its plain-text overlay.
        cx.observe(editor, |this, editor, cx| {
            let state = editor.read(cx);
            let menu = state.code_action_menu_state();
            if menu.open && !menu.items.is_empty() {
                this.completion = None;
                this.action_menu = Some(Menu {
                    items: menu.items.clone(),
                    selected: 0,
                    scroll: ScrollHandle::new(),
                    selection: state.selected_range(),
                });
                editor.update(cx, |state, cx| state.dismiss_code_action_overlay(cx));
                this.dismiss_hover(cx);
                cx.notify();
            } else if this
                .action_menu
                .as_ref()
                .is_some_and(|m| m.selection != state.selected_range())
            {
                this.close_actions(cx);
            }
        })
        .detach();
        cx.subscribe(editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::Change) {
                this.close_actions(cx);
            }
        })
        .detach();
    }

    fn close_actions(&mut self, cx: &mut Context<Self>) {
        if self.action_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn move_action(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.action_menu {
            cx.stop_propagation();
            let n = menu.items.len();
            menu.selected = (menu.selected + if down { 1 } else { n - 1 }) % n;
            menu.scroll.scroll_to_item(menu.selected);
            cx.notify();
        }
    }

    pub(super) fn choose_action(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.action_menu.take() {
            self.editor.update(cx, |editor, cx| {
                editor.perform_code_action(&menu.items[index], window, cx)
            });
            cx.notify();
        }
    }

    pub(super) fn code_action_button(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let editor = self.editor.clone();
        let state = editor.read(cx);
        if !self.actions.available(state) {
            return None;
        }
        let row = state.text().offset_to_point(state.cursor()).row;
        // Cells have no line-number gutter. Their editor wrapper reserves
        // this space just outside the text input instead.
        let inset = if self.cell.is_some() {
            GUTTER_WIDTH
        } else {
            Pixels::ZERO
        };
        let controls = cx.entity();
        Some(deferred(
            canvas(
                move |_, window, cx| {
                    let state = editor.read(cx);
                    let line = state.row_bounds(row)?;
                    let height = state.line_height()?;
                    let origin = point(line.left() - inset, line.top());
                    controls.read(cx).overlay_area(
                        state.input_bounds(),
                        origin.y,
                        origin.y + height,
                    )?;
                    let target = editor.clone();
                    let mut button = div()
                        .id("code-actions")
                        .debug_selector(|| "code-actions".into())
                        .aria_label("Code Actions")
                        .occlude()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(WIDTH)
                        .h(height)
                        .text_color(cx.theme().yellow)
                        .child(Icon::Lightbulb.normal().w(WIDTH))
                        .tooltip(|window, cx| Tooltip::new("Code Actions").build(window, cx))
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(move |_, window, cx| {
                            target.update(cx, |editor, cx| editor.focus(window, cx));
                            window.dispatch_action(Box::new(ToggleCodeActions), cx);
                        })
                        .into_any_element();
                    button.layout_as_root(
                        size(
                            AvailableSpace::Definite(WIDTH),
                            AvailableSpace::Definite(height),
                        ),
                        window,
                        cx,
                    );
                    button.prepaint_at(origin, window, cx);
                    Some(button)
                },
                |_, button, window, cx| {
                    if let Some(mut button) = button {
                        button.paint(window, cx);
                    }
                },
            )
            .absolute(),
        ))
    }
}

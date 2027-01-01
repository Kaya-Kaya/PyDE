use super::{Workspace, typography};
use crate::{icons::Icon, language::Heading};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, uniform_list,
};
use gpui_component::{ActiveTheme, RopeExt, StyledExt};
use lsp_types::Position;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct Branches {
    collapsed: Rc<BTreeMap<usize, String>>,
    visible: Rc<Vec<usize>>,
}

impl Branches {
    pub(super) fn refresh(&mut self, headings: &[Heading]) {
        // Heading indices survive edits to the prose above a section. Don't
        // transfer a collapsed state to a different heading at the same index.
        Rc::make_mut(&mut self.collapsed).retain(|&index, title| {
            headings
                .get(index)
                .is_some_and(|h| h.title == *title && has_children(headings, index))
        });
        let mut hidden_below = None;
        let mut visible = Vec::new();
        for (index, heading) in headings.iter().enumerate() {
            if hidden_below.is_some_and(|depth| heading.depth > depth) {
                continue;
            }
            visible.push(index);
            hidden_below = self.collapsed.contains_key(&index).then_some(heading.depth);
        }
        self.visible = Rc::new(visible);
    }

    fn toggle(&mut self, headings: &[Heading], index: usize) {
        let collapsed = Rc::make_mut(&mut self.collapsed);
        if collapsed.remove(&index).is_none() {
            collapsed.insert(index, headings[index].title.clone());
        }
        self.refresh(headings);
    }
}

fn has_children(headings: &[Heading], index: usize) -> bool {
    headings
        .get(index + 1)
        .is_some_and(|next| next.depth > headings[index].depth)
}

impl Workspace {
    fn toggle_branch(&mut self, index: usize, row: usize, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.markdown else {
            return;
        };
        let headings = preview.headings.read(cx);
        if headings.get(index).is_some_and(|h| h.row == row) {
            preview.branches.toggle(headings, index);
            cx.notify();
        }
    }

    pub(super) fn outline_pane(
        &self,
        preview: &super::live_markdown::Preview,
        cx: &Context<Self>,
    ) -> AnyElement {
        let headings = preview.headings.read(cx).clone();
        let editor = self.editor.clone();
        let caret = editor.read(cx).cursor_position().line as usize;
        let branches = preview.branches.clone();
        let current = branches
            .visible
            .partition_point(|&i| headings[i].row <= caret)
            .checked_sub(1);
        let workspace = cx.weak_entity();
        let size = typography::interface(cx);
        let padding = cx.theme().font_size * 0.5;
        let right = padding + self.edge_inset;
        let list = uniform_list(
            "markdown-outline",
            branches.visible.len(),
            move |range, _, cx| {
                let hover = cx.theme().secondary;
                range
                    .map(|position| {
                        let index = branches.visible[position];
                        let heading = &headings[index];
                        let row = heading.row;
                        let editor = editor.clone();
                        let arrow = div()
                            .flex_none()
                            .w(size * 1.25)
                            .flex()
                            .items_center()
                            .justify_center();
                        let arrow = if has_children(&headings, index) {
                            let open = !branches.collapsed.contains_key(&index);
                            let workspace = workspace.clone();
                            arrow
                                .id(("outline-toggle", row))
                                .debug_selector(move || format!("outline-toggle-{row}"))
                                .aria_label(if open {
                                    "Collapse section"
                                } else {
                                    "Expand section"
                                })
                                .child(Icon::disclosure(open).small())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = workspace
                                        .update(cx, |this, cx| this.toggle_branch(index, row, cx));
                                })
                                .into_any_element()
                        } else {
                            arrow.into_any_element()
                        };
                        div()
                            .id(("markdown-heading", row))
                            .debug_selector(move || format!("markdown-heading-{row}"))
                            .cursor_pointer()
                            .w_full()
                            .pl(padding + size * heading.depth as f32)
                            .pr(right)
                            .py_1()
                            .flex()
                            .items_center()
                            .when(Some(position) == current, |item| {
                                item.bg(cx.theme().blue.opacity(0.16))
                            })
                            .when(Some(position) != current, |item| {
                                item.hover(move |style| style.bg(hover))
                            })
                            .child(arrow)
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(heading.title.clone()),
                            )
                            .on_click(move |_, window, cx| {
                                editor.update(cx, |editor, cx| {
                                    let position = Position::new(row as u32, 0);
                                    if row >= editor.text().lines_len() {
                                        return;
                                    }
                                    editor.set_cursor_position(position, window, cx);
                                    editor.focus(window, cx);
                                });
                            })
                    })
                    .collect()
            },
        );
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(size)
            .child(
                div()
                    .flex_shrink_0()
                    .p_2()
                    .pr(right)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_semibold()
                    .child("Outline"),
            )
            .child(
                list.track_scroll(&preview.outline_scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full(),
            )
            .into_any_element()
    }
}

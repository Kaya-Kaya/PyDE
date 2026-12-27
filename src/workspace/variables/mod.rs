//! The Python inspector owns expansion state; rows are valid for one snapshot.
mod actions;
pub(super) use actions::Inspector;

use super::Workspace;
use crate::python::{DebugCommand, Variable};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder, px, relative,
};
use gpui_component::{ActiveTheme, StyledExt, menu::ContextMenuExt, tooltip::Tooltip};

fn cell(value: impl Into<gpui::SharedString>, width: f32) -> gpui::Div {
    div()
        .w(relative(width))
        .min_w_0()
        .px_1()
        .truncate()
        .child(value.into())
}

impl Workspace {
    fn variable_row(&self, row: usize, var: &Variable, cx: &Context<Self>) -> gpui::AnyElement {
        let indent = px(5. + 10. * var.depth.min(6) as f32);
        let arrow = match var.expanded {
            Some(true) => "▾ ",
            Some(false) => "▸ ",
            None => "",
        };
        let hover = cx.theme().secondary;
        let editing = self.editing_value(row);
        let line = div()
            .id(("variable", row))
            .flex()
            .w_full()
            .py_0p5()
            .items_center()
            .hover(move |style| style.bg(hover))
            .when(!editing && (var.expanded.is_some() || var.group), |line| {
                line.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inspect(DebugCommand::Toggle { row }, cx);
                    }))
            });
        if var.group {
            let count = var.count.map(|n| format!(" ({n})")).unwrap_or_default();
            return line
                .debug_selector(|| var.name.clone())
                .pl(indent)
                .when(var.depth == 0, |line| {
                    line.bg(cx.theme().secondary.opacity(0.55)).font_semibold()
                })
                .child(format!("{arrow}{}{count}", var.name))
                .into_any_element();
        }
        let line = line
            .font_family(cx.theme().mono_font_family.clone())
            .child(cell(format!("{arrow}{}", var.name), 0.42).pl(indent))
            .child(cell(var.type_name.clone(), 0.22).text_color(cx.theme().muted_foreground));
        if editing {
            return line.child(self.value_editor(cx)).into_any_element();
        }
        let detail = format!("{}: {} = {}", var.name, var.type_name, var.value);
        let line = line
            .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
            .child(
                cell(var.value.clone(), 0.36)
                    .when(var.changed, |cell| cell.bg(cx.theme().yellow.opacity(0.25)))
                    .when(var.error, |cell| cell.text_color(cx.theme().red))
                    .id(("value", row))
                    .debug_selector(|| format!("value-{row}"))
                    .when(var.editable, |cell| {
                        cell.cursor_text().on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, _, cx| {
                                // The first click must not expand the row underneath the cell.
                                cx.stop_propagation();
                                if event.click_count() == 2 {
                                    this.inspect(DebugCommand::BeginEdit { row }, cx);
                                }
                            },
                        ))
                    }),
            );
        line.context_menu(self.variable_menu(row, var, cx))
            .into_any_element()
    }

    pub(super) fn variables_pane(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("variables-list")
            .debug_selector(|| "variables-list".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(vars) = &self.variables {
            list = list.children(
                vars.rows
                    .iter()
                    .enumerate()
                    .map(|(row, var)| self.variable_row(row, var, cx)),
            );
        } else {
            list = list.child(
                div()
                    .p_2()
                    .text_color(cx.theme().muted_foreground)
                    .child("Waiting for a pause…"),
            );
        }
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_xs()
            .children(self.frame_selector(cx))
            .children(
                self.variables
                    .as_ref()
                    .and_then(|v| v.error.clone())
                    .map(|e| div().px_2().text_color(cx.theme().red).child(e)),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .py_1()
                    .bg(cx.theme().secondary)
                    .child(cell("Name", 0.42))
                    .child(cell("Type", 0.22))
                    .child(cell("Value", 0.36)),
            )
            .child(list)
    }
}

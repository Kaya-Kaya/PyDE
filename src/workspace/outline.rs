use super::{Workspace, typography};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, uniform_list,
};
use gpui_component::{ActiveTheme, RopeExt, StyledExt};
use lsp_types::Position;

impl Workspace {
    pub(super) fn outline_pane(
        &self,
        preview: &super::live_markdown::Preview,
        cx: &Context<Self>,
    ) -> AnyElement {
        let headings = preview.headings.read(cx).clone();
        let editor = self.editor.clone();
        let caret = editor.read(cx).cursor_position().line as usize;
        let current = headings.partition_point(|h| h.row <= caret).checked_sub(1);
        let size = typography::interface(cx);
        let padding = cx.theme().font_size * 0.5;
        let right = padding + self.edge_inset;
        let list = uniform_list("markdown-outline", headings.len(), move |range, _, cx| {
            let hover = cx.theme().secondary;
            range
                .map(|index| {
                    let heading = &headings[index];
                    let row = heading.row;
                    let editor = editor.clone();
                    div()
                        .id(("markdown-heading", row))
                        .debug_selector(move || format!("markdown-heading-{row}"))
                        .cursor_pointer()
                        .w_full()
                        .pl(padding + size * heading.depth as f32)
                        .pr(right)
                        .py_1()
                        .truncate()
                        .when(Some(index) == current, |item| {
                            item.bg(cx.theme().blue.opacity(0.16))
                        })
                        .when(Some(index) != current, |item| {
                            item.hover(move |style| style.bg(hover))
                        })
                        .child(heading.title.clone())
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
        });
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

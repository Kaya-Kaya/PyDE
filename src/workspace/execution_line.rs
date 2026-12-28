use super::Workspace;
use gpui::{
    App, AvailableSpace, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, canvas, deferred, div, fill, point, px, size,
};
use gpui_component::{
    ActiveTheme,
    input::{RopeExt, Spacer, SpacerProvider},
    tooltip::Tooltip,
};
use std::{ops::Range, rc::Rc};

struct ExceptionSpace(usize);

impl SpacerProvider for ExceptionSpace {
    fn spacers(&self, lines: Range<usize>, _: &App) -> Vec<Spacer> {
        if lines.contains(&self.0) {
            vec![Spacer::below(self.0, 2)]
        } else {
            vec![]
        }
    }
}

impl Workspace {
    pub(super) fn execution_highlight(&self, cx: &App) -> Option<impl IntoElement> {
        let exception = self.exception_row();
        let paused = exception.or_else(|| {
            let frame = self.stack.frames.first()?;
            frame.script.then_some(frame.line)?.checked_sub(1)
        });
        let selected = self.execution_row.filter(|row| Some(*row) != paused);
        if paused.is_none() && selected.is_none() {
            return None;
        }
        let editor = self.editor.clone();
        let mut color = if exception.is_some() {
            cx.theme().red.opacity(0.28)
        } else {
            cx.theme().yellow.opacity(0.31)
        };
        if paused != self.execution_row {
            color.a *= 0.6;
        }
        let highlights = [
            paused.map(|row| (row, color)),
            selected.map(|row| (row, cx.theme().blue.opacity(0.25))),
        ];
        // Native line decorations sit behind the opaque caret row. Paint a
        // translucent band after the editor so it stays visible there too.
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let editor = editor.read(cx);
                    for (row, color) in highlights.into_iter().flatten() {
                        let Some(line) = editor.row_bounds(row) else {
                            continue;
                        };
                        let visible = line.intersect(&bounds).intersect(&editor.input_bounds());
                        if !visible.is_empty() {
                            window.paint_quad(fill(visible, color));
                        }
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    pub(super) fn exception_message(&self) -> Option<impl IntoElement> {
        let message = self.stack.exception.as_ref()?.to_string();
        let row = self.exception_row()?;
        let editor = self.editor.clone();
        Some(deferred(
            canvas(
                move |_, window, cx| {
                    let editor = editor.read(cx);
                    let line = editor.row_bounds(row)?;
                    let height = editor.line_height()? * 2.;
                    let room = editor.input_bounds();
                    let top = line.bottom();
                    if top < room.top() || top + height > room.bottom() {
                        return None;
                    }
                    let color = cx.theme().red;
                    let mut banner = div()
                        .id("exception-message")
                        .debug_selector(|| "exception-message".into())
                        .occlude()
                        .flex()
                        .items_center()
                        .w(room.size.width)
                        .h(height)
                        .bg(color.opacity(0.10))
                        .border_l_2()
                        .border_color(color)
                        .px_2()
                        .text_size(super::typography::interface(cx))
                        .child(div().truncate().child(message.replace(['\n', '\r'], " ")))
                        .tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx))
                        .into_any_element();
                    banner.layout_as_root(
                        size(
                            AvailableSpace::Definite(room.size.width),
                            AvailableSpace::Definite(height),
                        ),
                        window,
                        cx,
                    );
                    banner.prepaint_at(point(room.left(), top), window, cx);
                    Some(banner)
                },
                |_, banner, window, cx| {
                    if let Some(mut banner) = banner {
                        banner.paint(window, cx);
                    }
                },
            )
            .absolute(),
        ))
    }

    fn exception_row(&self) -> Option<usize> {
        self.stack.exception.as_ref()?;
        self.stack
            .frames
            .iter()
            .find(|frame| frame.script)?
            .line
            .checked_sub(1)
    }

    pub(super) fn set_execution_line(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        let row = line
            .and_then(|line| line.checked_sub(1))
            .filter(|&row| row < self.editor.read(cx).text().lines_len());
        self.execution_row = row;
        let exception = self.exception_row();
        self.editor.update(cx, |editor, cx| {
            editor.set_spacer_provider(
                exception.map(|index| Rc::new(ExceptionSpace(index)) as Rc<dyn SpacerProvider>),
                cx,
            );
            let Some(row) = row else { return };
            // Reveal the stopped line without moving the user's caret or selection.
            editor.unfold_at(lsp_types::Position::new(row as u32, 0), cx);
            if let Some(height) = editor.line_height() {
                let display_row = editor.display_map().buffer_line_to_display_row(row);
                let viewport = editor.input_bounds().size.height;
                let mut scroll = editor.scroll_offset();
                let top = height * display_row as f32;
                let needed = if exception == Some(row) {
                    height * 3.
                } else {
                    height
                };
                if top + scroll.y < px(0.) || top + scroll.y + needed > viewport {
                    scroll.y = viewport / 2. - top;
                    editor.set_scroll_offset(scroll, cx);
                }
            }
        });
    }

    pub(super) fn clear_pause(&mut self, cx: &mut Context<Self>) {
        self.variables = None;
        self.stack = Default::default();
        self.inspector.reset();
        self.set_execution_line(None, cx);
    }
}

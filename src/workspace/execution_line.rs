use super::Workspace;
use gpui::{Context, IntoElement, Styled, canvas, fill, px, rgba};
use gpui_component::input::RopeExt;

impl Workspace {
    pub(super) fn execution_highlight(&self) -> Option<impl IntoElement> {
        let row = self.execution_row?;
        let editor = self.editor.clone();
        // Native line decorations sit behind the opaque caret row. Paint a
        // translucent band after the editor so it stays visible there too.
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let editor = editor.read(cx);
                    if let Some(line) = editor.row_bounds(row) {
                        let visible = line.intersect(&bounds).intersect(&editor.input_bounds());
                        if !visible.is_empty() {
                            window.paint_quad(fill(visible, rgba(0xffc10750)));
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

    pub(super) fn set_execution_line(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        let row = line
            .and_then(|line| line.checked_sub(1))
            .filter(|&row| row < self.editor.read(cx).text().lines_len());
        self.execution_row = row;
        let Some(row) = row else { return };
        self.editor.update(cx, |editor, cx| {
            // Reveal the stopped line without moving the user's caret or selection.
            editor.unfold_at(lsp_types::Position::new(row as u32, 0), cx);
            if let Some(height) = editor.line_height() {
                let display_row = editor.display_map().buffer_line_to_display_row(row);
                let viewport = editor.input_bounds().size.height;
                let mut scroll = editor.scroll_offset();
                let top = height * display_row as f32;
                if top + scroll.y < px(0.) || top + scroll.y + height > viewport {
                    scroll.y = viewport / 2. - top;
                    editor.set_scroll_offset(scroll, cx);
                }
            }
        });
    }

    pub(super) fn clear_pause(&mut self, cx: &mut Context<Self>) {
        self.variables = None;
        self.inspector.reset();
        self.set_execution_line(None, cx);
    }
}

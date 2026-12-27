use super::Workspace;
use gpui::{
    App, Bounds, Context, DispatchPhase, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, Styled, canvas, fill, point, px, rgb, rgba, size,
};
use gpui_component::input::{EditorState, GutterColumn, GutterDecoration, InputHitArea, RopeExt};

pub(super) const WIDTH: Pixels = px(8.);
const DOT_SIZE: Pixels = px(10.);

fn gutter_row(editor: &EditorState, position: Point<Pixels>) -> Option<usize> {
    let hit = editor.hit_test(position)?;
    match hit.area {
        InputHitArea::Gutter {
            column: Some(GutterColumn::Decorations),
            ..
        } if !hit.spacer => hit.row,
        _ => None,
    }
}

fn code_range(editor: &EditorState, row: usize) -> Option<std::ops::Range<usize>> {
    let text = editor.text();
    let indent = text
        .slice_line(row)
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .count();
    let start = text.line_start_offset(row) + indent;
    match text.char_at(start) {
        None | Some('\n' | '#') => None,
        _ => Some(start..text.line_end_offset(row)),
    }
}

impl Workspace {
    pub(super) fn breakpoint_lines(&self, cx: &App) -> Vec<usize> {
        let text = self.editor.read(cx).text();
        let mut lines: Vec<_> = self
            .breakpoints
            .get_ranges(cx)
            .into_iter()
            .filter(|range| !range.is_empty())
            .map(|range| text.offset_to_point(range.start).row + 1)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    fn toggle_breakpoint(&mut self, row: usize, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text();
        let mut ranges = self.breakpoints.get_ranges(cx);
        let marked = ranges
            .iter()
            .any(|r| !r.is_empty() && text.offset_to_point(r.start).row == row);
        ranges.retain(|r| !r.is_empty() && text.offset_to_point(r.start).row != row);
        if !marked {
            let Some(range) = code_range(self.editor.read(cx), row) else {
                return;
            };
            ranges.push(range);
        }
        self.set_breakpoint_ranges(ranges, cx);
    }

    pub(super) fn move_lines(
        &mut self,
        direction: crate::editor::Direction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let mut lines = self.breakpoint_lines(cx);
        self.editor.update(cx, |editor, cx| {
            crate::editor::move_lines(editor, direction, &mut lines, window, cx)
        });
        self.restore_breakpoints(lines, cx);
    }

    pub(super) fn restore_breakpoints(&self, lines: Vec<usize>, cx: &mut Context<Self>) {
        if !lines.is_empty() {
            let editor = self.editor.read(cx);
            let ranges = lines
                .into_iter()
                .filter_map(|line| code_range(editor, line - 1))
                .collect();
            self.set_breakpoint_ranges(ranges, cx);
        }
    }

    fn set_breakpoint_ranges(&self, ranges: Vec<std::ops::Range<usize>>, cx: &mut Context<Self>) {
        // Let GPUI track the ranges across edits, but paint dots instead of bars.
        self.breakpoints.set(
            ranges
                .into_iter()
                .map(|range| GutterDecoration::new(range).with_color(gpui::transparent_black()))
                .collect(),
            cx,
        );
        cx.notify();
    }

    pub(super) fn breakpoint_gutter(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let editor = self.editor.clone();
        let lines = self.breakpoint_lines(cx);
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                let state = editor.read(cx);
                let hovered = hitbox
                    .is_hovered(window)
                    .then(|| gutter_row(state, window.mouse_position()))
                    .flatten();
                let preview = hovered
                    .filter(|row| !lines.contains(&(row + 1)) && code_range(state, *row).is_some());
                if let Some(height) = state.line_height() {
                    for index in lines.into_iter().map(|line| line - 1).chain(preview) {
                        let Some(row) = state.row_bounds(index) else {
                            continue;
                        };
                        let radius = DOT_SIZE / 2.;
                        let center = point(row.left() + radius, row.top() + height / 2.);
                        if bounds.contains(&center) {
                            let dot = Bounds::new(
                                center - point(radius, radius),
                                size(DOT_SIZE, DOT_SIZE),
                            );
                            let color = if Some(index) == preview {
                                rgba(0xe5484d66)
                            } else {
                                rgb(0xe5484d)
                            };
                            window.paint_quad(fill(dot, color).corner_radii(radius));
                        }
                    }
                }
                let hover_editor = editor.clone();
                let id = hitbox.id;
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let row = if id.is_hovered(window) {
                            gutter_row(hover_editor.read(cx), event.position)
                        } else {
                            None
                        };
                        if row != hovered {
                            window.refresh();
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    if let Some(row) = gutter_row(editor.read(cx), event.position) {
                        window.prevent_default();
                        cx.stop_propagation();
                        let _ = workspace
                            .update(cx, |workspace, cx| workspace.toggle_breakpoint(row, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

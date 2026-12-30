use super::{Workspace, code_actions};
use gpui::{
    App, Context, DispatchPhase, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, Styled, canvas, point, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{EditorState, GutterColumn, GutterDecoration, InputHitArea, RopeExt};

const DOT_SIZE: Pixels = px(10.);
pub(super) const WIDTH: Pixels = DOT_SIZE;

#[derive(Clone, Copy, PartialEq)]
struct GutterHover {
    row: usize,
    over_dot: bool,
}

fn gutter_hover(editor: &EditorState, position: Point<Pixels>) -> Option<GutterHover> {
    let hit = editor.hit_test(position)?;
    let InputHitArea::Gutter {
        column: Some(GutterColumn::Decorations | GutterColumn::LineNumbers),
        ..
    } = hit.area
    else {
        return None;
    };
    if hit.spacer {
        return None;
    }
    let row = hit.row?;
    let left = editor.row_bounds(row)?.left() + code_actions::GUTTER_WIDTH;
    Some(GutterHover {
        row,
        over_dot: (left..left + WIDTH).contains(&position.x),
    })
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
    pub(super) fn load_breakpoints(&self, cx: &mut Context<Self>) {
        if !self.document.is_python() {
            return;
        }
        if let (Some(root), Some(path)) = (&self.folder, &self.document.path)
            && let Ok(state) = crate::project::metadata::workspace(root)
            && let Some(lines) = state
                .get("breakpoints")
                .and_then(|v| v.get(crate::project::session::key(root, path)))
            && let Ok(lines) = serde_json::from_value(lines.clone())
        {
            self.restore_breakpoints(lines, cx);
        }
    }
    pub(super) fn store_breakpoints(&self, cx: &App) {
        let (Some(root), Some(path)) = (&self.folder, &self.document.path) else {
            return;
        };
        let key = crate::project::session::key(root, path);
        let lines = self.breakpoint_lines(cx);
        if lines.is_empty() && !root.join(".pyde/workspace.json").exists() {
            return;
        }
        if let Err(err) = crate::project::metadata::update_workspace(root, |state| {
            if let Some(map) = state
                .entry("breakpoints")
                .or_insert_with(|| serde_json::json!({}))
                .as_object_mut()
            {
                if lines.is_empty() {
                    map.remove(&key);
                } else {
                    map.insert(key, serde_json::json!(lines));
                }
            }
        }) {
            eprintln!("Could not save breakpoints: {err}");
        }
    }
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
        self.store_breakpoints(cx);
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
                .filter(|line| *line > 0 && *line <= editor.text().lines_len())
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
                    .then(|| gutter_hover(state, window.mouse_position()))
                    .flatten();
                let preview = hovered
                    .map(|hit| hit.row)
                    .filter(|row| !lines.contains(&(row + 1)) && code_range(state, *row).is_some());
                if let Some(height) = state.line_height() {
                    for index in lines.into_iter().map(|line| line - 1).chain(preview) {
                        let Some(row) = editor.read(cx).row_bounds(index) else {
                            continue;
                        };
                        let radius = DOT_SIZE / 2.;
                        let center = point(
                            row.left() + code_actions::GUTTER_WIDTH + radius,
                            row.top() + height / 2.,
                        );
                        if bounds.contains(&center) {
                            let color = if Some(index) != preview {
                                cx.theme().red
                            } else if hovered.is_some_and(|hit| hit.over_dot) {
                                cx.theme().red.opacity(0.4)
                            } else {
                                cx.theme().muted_foreground
                            };
                            crate::icons::Icon::Circle.paint(center, DOT_SIZE, color, window, cx);
                        }
                    }
                }
                let hover_editor = editor.clone();
                let id = hitbox.id;
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let row = if id.is_hovered(window) {
                            gutter_hover(hover_editor.read(cx), event.position)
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
                    if let Some(GutterHover {
                        row,
                        over_dot: true,
                    }) = gutter_hover(editor.read(cx), event.position)
                    {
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

//! Render inactive Markdown rows over the native editor. Source, caret movement,
//! selection, undo and scrolling all stay in the same EditorState.
use super::{markdown, typography};
use crate::language;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Entity, InteractiveElement, IntoElement,
    ParentElement, Pixels, Styled, Window, canvas, div, fill, point, px, size,
};
use gpui_component::{
    ActiveTheme,
    highlighter::SyntaxHighlighter,
    input::{EditorState, RopeExt, Spacer, SpacerProvider},
};
use std::{cell::RefCell, collections::BTreeMap, ops::Range, rc::Rc};

#[derive(Default)]
struct ExtraRows(RefCell<BTreeMap<usize, usize>>);

impl SpacerProvider for ExtraRows {
    fn spacers(&self, lines: Range<usize>, _: &App) -> Vec<Spacer> {
        self.0
            .borrow()
            .range(lines)
            .map(|(&row, &n)| Spacer::below(row, n))
            .collect()
    }
}

#[derive(Clone)]
pub(super) struct Preview {
    syntax: Rc<RefCell<SyntaxHighlighter>>,
    extra: Rc<ExtraRows>,
}

struct Block {
    bounds: Bounds<Pixels>,
    element: AnyElement,
}

impl Preview {
    pub(super) fn attach(editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) -> Self {
        let syntax = Rc::new(RefCell::new(SyntaxHighlighter::new("markdown")));
        let extra = Rc::new(ExtraRows::default());
        editor.update(cx, |state, cx| {
            state.set_soft_wrap(true, window, cx);
            state.set_highlighter_factory(language::markdown_highlighter(syntax.clone()), cx);
            state.set_spacer_provider(Some(extra.clone()), cx);
        });
        Self { syntax, extra }
    }

    pub(super) fn layer(&self, editor: &Entity<EditorState>) -> impl IntoElement + use<> {
        let preview = self.clone();
        let editor = editor.clone();
        canvas(
            move |bounds, window, cx| {
                preview
                    .layout(&editor, bounds, window, cx)
                    .unwrap_or_default()
            },
            |_, blocks, window, cx| {
                let background = cx
                    .theme()
                    .highlight_theme
                    .style
                    .editor_background
                    .unwrap_or(cx.theme().background);
                for mut block in blocks {
                    window.paint_quad(fill(block.bounds, background));
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: block.bounds,
                        }),
                        |window| {
                            block.element.paint(window, cx);
                        },
                    );
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn layout(
        &self,
        editor: &Entity<EditorState>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<Block>> {
        let state = editor.read(cx);
        let visible = state.visible_row_range()?;
        let height = state.line_height()?;
        let room = state.input_bounds().intersect(&bounds);
        let left = state.text_bounds()?.left() + state.text_origin_offset()?;
        let width = room.right() - left;
        if visible.is_empty() || width <= px(0.) || height <= px(0.) {
            return None;
        }
        let text = state.text().clone();
        let mut active: Vec<_> = state
            .selections()
            .into_iter()
            .map(|(r, _)| text.offset_to_point(r.start).row..=text.offset_to_point(r.end).row)
            .collect();
        let search = state.search_session();
        if search.is_active() {
            let matches = search.matcher.matched_ranges();
            let start = text.line_start_offset(visible.start);
            let end = text.line_end_offset(visible.end - 1);
            let first = matches.partition_point(|m| m.end <= start);
            for m in matches[first..].iter().take_while(|m| m.start <= end) {
                active.push(text.offset_to_point(m.start).row..=text.offset_to_point(m.end).row);
            }
        }
        let syntax = self.syntax.borrow();
        let ranges = language::preview_blocks(syntax.tree()?, &text, visible.clone(), &active);
        let map = state.display_map();
        let anchor = state.row_bounds(visible.start)?.top();
        let first = map.buffer_line_to_display_row(visible.start);
        let mut rows = Vec::new();
        for range in ranges {
            let last = range.end - 1;
            let start = map.buffer_line_to_display_row(range.start);
            let end = map.buffer_line_to_display_row_range(last)?.end;
            let top = anchor + height * (start as isize - first as isize) as f32;
            let extra = self.extra.0.borrow().get(&last).copied().unwrap_or(0);
            let area = Bounds::new(
                point(left, top),
                size(width, height * (end - start + extra) as f32),
            );
            let bytes = text.line_start_offset(range.start)..text.line_end_offset(last);
            if bytes.len() <= 128 * 1024 && !area.intersect(&room).is_empty() {
                let count: usize = range
                    .clone()
                    .map(|i| map.visible_wrap_row_count_for_buffer_line(i))
                    .sum();
                rows.push((range, count, area, text.slice(bytes).to_string()));
            }
        }
        drop(syntax);

        let mut blocks = Vec::new();
        let mut extra = self.extra.0.borrow_mut();
        let mut measured = BTreeMap::new();
        for (range, count, area, source) in rows {
            let row = range.start;
            let mut element = div()
                .id(("markdown-row", row))
                .debug_selector(move || format!("markdown-preview-{row}"))
                .w(width)
                .text_size(typography::editor(cx))
                .line_height(height)
                .text_color(cx.theme().foreground)
                .child(markdown::preview(source.into(), cx))
                .into_any_element();
            let measured_size = element.layout_as_root(
                size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
                window,
                cx,
            );
            let needed = (measured_size.height / height).ceil() as usize;
            if needed > count {
                measured.insert(range.end - 1, needed - count);
            }
            let bounds = area.intersect(&room);
            // The preview is paint-only. Clip its hitboxes so presses and drags
            // reach the editor, including over links and code blocks.
            window.with_content_mask(
                Some(ContentMask {
                    bounds: Bounds::default(),
                }),
                |window| {
                    element.prepaint_at(area.origin, window, cx);
                },
            );
            blocks.push(Block { bounds, element });
        }
        // Only replace measurements in the viewport. Retaining earlier heights
        // keeps scrolling stable when an expanded heading goes off screen.
        let changed = extra
            .range(visible.clone())
            .ne(measured.range(visible.clone()));
        if changed || measured.iter().any(|(k, v)| extra.get(k) != Some(v)) {
            extra.retain(|row, _| !visible.contains(row) && *row < text.lines_len());
            extra.extend(measured);
            drop(extra);
            let editor = editor.downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = editor.update(cx, |state, cx| state.refresh_spacers(cx));
            });
        }
        Some(blocks)
    }
}

//! Render inactive Markdown rows over the native editor. Source, caret movement,
//! selection, undo and scrolling all stay in the same EditorState.
use super::{markdown, typography};
use crate::language;
use gpui::{
    AnyElement, App, AppContext, AvailableSpace, Bounds, ContentMask, Entity, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Styled, StyledText,
    TextLayout, Window, canvas, div, fill, point, px, size,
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
    pub(super) headings: Entity<Rc<Vec<language::Heading>>>,
    pub(super) outline_scroll: gpui::UniformListScrollHandle,
    pub(super) branches: super::outline::Branches,
    extra: Rc<ExtraRows>,
}

struct Block {
    bounds: Bounds<Pixels>,
    element: AnyElement,
    caret: Option<(TextLayout, usize, Pixels)>,
}

impl Preview {
    pub(super) fn attach(
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut gpui::Context<super::Workspace>,
    ) -> Self {
        let syntax = Rc::new(RefCell::new(SyntaxHighlighter::new("markdown")));
        let headings = cx.new(|_| Rc::new(Vec::new()));
        cx.observe(&headings, |this, headings, cx| {
            if let Some(preview) = &mut this.markdown {
                preview.branches.refresh(headings.read(cx));
                cx.notify();
            }
        })
        .detach();
        let mut line = editor.read(cx).cursor_position().line;
        cx.observe(editor, move |this, editor, cx| {
            let next = editor.read(cx).cursor_position().line;
            if this.markdown.is_some() && next != line {
                line = next;
                cx.notify();
            }
        })
        .detach();
        let extra = Rc::new(ExtraRows::default());
        editor.update(cx, |state, cx| {
            state.set_soft_wrap(true, window, cx);
            state.set_highlighter_factory(
                language::markdown_highlighter(syntax.clone(), headings.clone()),
                cx,
            );
            state.set_spacer_provider(Some(extra.clone()), cx);
        });
        Self {
            syntax,
            extra,
            headings,
            outline_scroll: Default::default(),
            branches: Default::default(),
        }
    }

    pub(super) fn layer(
        &self,
        editor: &Entity<EditorState>,
        edge_inset: Pixels,
    ) -> impl IntoElement + use<> {
        let preview = self.clone();
        let focus = editor.clone();
        let editor = editor.clone();
        canvas(
            move |bounds, window, cx| {
                preview
                    .layout(&editor, bounds, window, cx)
                    .unwrap_or_default()
            },
            move |surface, blocks, window, cx| {
                let background = cx
                    .theme()
                    .highlight_theme
                    .style
                    .editor_background
                    .unwrap_or(cx.theme().background);
                for mut block in blocks {
                    window.paint_quad(fill(block.bounds, background));
                    if block.caret.is_some()
                        && let Some(color) = cx.theme().highlight_theme.style.editor_active_line
                    {
                        window.paint_quad(fill(block.bounds, color));
                        // GPUI highlights the numbered row but excludes the
                        // spacer rows reserved for a taller heading.
                        let state = focus.read(cx);
                        if let Some(row) = state.row_bounds(state.cursor_position().line as usize) {
                            let top = row.bottom().max(block.bounds.top());
                            if top < block.bounds.bottom() {
                                let gutter = Bounds::from_corners(
                                    point(surface.left() + edge_inset, top),
                                    point(block.bounds.left(), block.bounds.bottom()),
                                );
                                window.paint_quad(fill(gutter, color));
                            }
                        }
                    }
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: block.bounds,
                        }),
                        |window| {
                            block.element.paint(window, cx);
                            if let Some((layout, index, height)) = block.caret
                                && focus.focus_handle(cx).is_focused(window)
                                && let Some(origin) = layout.position_for_index(index)
                            {
                                window.paint_quad(fill(
                                    Bounds::new(origin, size(px(1.5), height)),
                                    cx.theme().caret,
                                ));
                            }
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
        let left = state.text_bounds()?.left() + state.text_origin_offset()?;
        // GPUI paints partially scrolled lines into the vertical padding.
        // Cover that whole surface while preserving the gutter and scrollbar.
        let right = state.input_bounds().right().min(bounds.right());
        let room = Bounds::from_corners(point(left, bounds.top()), point(right, bounds.bottom()));
        let width = right - left;
        if visible.is_empty() || width <= px(0.) || height <= px(0.) {
            return None;
        }
        let text = state.text().clone();
        let selections = state.selections();
        let mut active: Vec<_> = selections
            .iter()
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
        let temporary;
        let tree = if let Some(tree) = syntax
            .tree()
            .filter(|tree| tree.root_node().named_child_count() > 0)
        {
            tree
        } else {
            temporary = language::viewport_tree(&text, visible.clone())?;
            &temporary
        };
        let mut previews = language::preview_blocks(tree, &text, visible.clone(), &active);
        let cursor = state.cursor();
        let current = text.offset_to_point(cursor).row;
        let heading = if visible.contains(&current)
            && !state.is_composing()
            && matches!(selections.as_slice(), [(r,_)] if r.is_empty())
            && !active[1..].iter().any(|rows| rows.contains(&current))
        {
            let bytes = text.line_start_offset(current)..text.line_end_offset(current);
            language::heading_level(tree, current, bytes)
        } else {
            None
        };
        if heading.is_some() {
            previews.replace.push(current..current + 1);
        }
        let map = state.display_map();
        let anchor = state.row_bounds(visible.start)?.top();
        let first = map.buffer_line_to_display_row(visible.start);
        let mut rows = Vec::new();
        for range in previews.replace {
            let last = range.end - 1;
            let start = map.buffer_line_to_display_row(range.start);
            let Some(display) = map.buffer_line_to_display_row_range(last) else {
                continue;
            };
            let end = display.end;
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
                rows.push((
                    range,
                    count,
                    area,
                    language::preview_source(tree, &text, bytes.clone()),
                    bytes,
                ));
            }
        }
        // The equation occupies only the spacers after the closing delimiter.
        // Measure it even before those spacers have been installed.
        for range in previews.equations_below {
            let last = range.end - 1;
            let Some(line) = state.row_bounds(last) else {
                continue;
            };
            let bytes = text.line_start_offset(range.start)..text.line_end_offset(last);
            if bytes.len() > 128 * 1024 {
                continue;
            }
            let extra = self.extra.0.borrow().get(&last).copied().unwrap_or(0);
            let area = Bounds::new(
                point(left, line.bottom()),
                size(width, height * extra as f32),
            );
            rows.push((range, 0, area, text.slice(bytes.clone()).to_string(), bytes));
        }
        let mut blocks = Vec::new();
        let mut extra = self.extra.0.borrow_mut();
        let mut measured = BTreeMap::new();
        for (range, count, area, source, bytes) in rows {
            let row = range.start;
            // A blank line splits the delimiters into separate paragraphs.
            // Keep empty blocks and lone delimiters in the native editor.
            if let Some(rest) = source.trim().strip_prefix("$$")
                && matches!(rest.trim(), "" | "$$")
            {
                continue;
            }
            let center_equation = count > 0
                && range.len() >= 3
                && source.lines().next().is_some_and(|s| s.trim() == "$$")
                && source.lines().next_back().is_some_and(|s| s.trim() == "$$");
            let mut caret = None;
            let mut element = if count == 0 {
                let Some(equation) =
                    markdown::editing_equation(row, &source, area.size.height, window, cx)
                else {
                    continue;
                };
                div()
                    .id(("editing-equation", row))
                    .debug_selector(move || format!("editing-equation-{row}"))
                    .w(width)
                    .child(equation)
                    .into_any_element()
            } else if let Some(level) = heading.filter(|_| row == current) {
                let font_size = markdown::heading_size(level, typography::editor(cx));
                let line_height = font_size * if level == 1 { 1.25 } else { 1.35 };
                let start = bytes.start;
                let styles = syntax.styles(&bytes, &*cx.theme().highlight_theme);
                let title = StyledText::new(source).with_highlights(styles.into_iter().filter_map(
                    |(r, s)| {
                        let clipped = r.start.max(start)..r.end.min(bytes.end);
                        (!clipped.is_empty())
                            .then(|| (clipped.start - start..clipped.end - start, s))
                    },
                ));
                let layout = title.layout().clone();
                caret = Some((layout.clone(), cursor - start, line_height));
                let target = editor.clone();
                div()
                    .id(("markdown-source", row))
                    .debug_selector(move || format!("markdown-source-{row}"))
                    .w(width)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(cx.theme().foreground)
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        if event.click_count == 1 && event.modifiers == Default::default() {
                            let offset = start
                                + layout
                                    .index_for_position(event.position)
                                    .unwrap_or_else(|i| i);
                            let target = target.clone();
                            cx.defer(move |cx| {
                                target.update(cx, |state, cx| {
                                    state.set_selected_range(offset..offset, cx)
                                })
                            });
                        }
                    })
                    .child(title)
                    .into_any_element()
            } else {
                div()
                    .id(("markdown-row", row))
                    .debug_selector(move || format!("markdown-preview-{row}"))
                    .w(width)
                    .text_size(typography::editor(cx))
                    .line_height(height)
                    .text_color(cx.theme().foreground)
                    .child(markdown::preview(source.into(), cx))
                    .into_any_element()
            };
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
            if bounds.is_empty() {
                continue;
            }
            // Keep both delimiter rows covered, and center the formula in
            // the full block even when part of it is scrolled out of view.
            let mut origin = area.origin;
            if center_equation {
                origin.y += (area.size.height - measured_size.height).max(px(0.)) / 2.;
            }
            // The preview is paint-only. Clip its hitboxes so presses and drags
            // reach the editor, including over links and code blocks.
            window.with_content_mask(
                Some(ContentMask {
                    bounds: if caret.is_some() {
                        bounds
                    } else {
                        Bounds::default()
                    },
                }),
                |window| {
                    element.prepaint_at(origin, window, cx);
                },
            );
            blocks.push(Block {
                bounds,
                element,
                caret,
            });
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
            cx.defer(move |cx| {
                let _ = editor.update(cx, |state, cx| state.refresh_spacers(cx));
            });
        }
        Some(blocks)
    }
}

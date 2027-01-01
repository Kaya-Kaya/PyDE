//! GPUI's stock completion overlay truncates stacked documentation to one line.
//! Keep its completion results and insertion logic, but lay out both panes here.
use super::{PythonEditor, hover_popup::markdown_view, typography};
use gpui::{
    AvailableSpace, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle,
    Window, canvas, deferred, div, point, prelude::FluentBuilder, px, size, uniform_list,
};
use gpui_component::{
    ActiveTheme, ThemeStyled,
    input::{EditorState, InputEvent, RopeExt},
};
use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit};

// Modify the completion itself so the name, parentheses and any auto-import
// remain one undoable edit.
fn add_call(item: &mut CompletionItem, editor: &EditorState) -> Option<crate::snippets::Snippet> {
    if !matches!(
        item.kind,
        Some(CompletionItemKind::FUNCTION | CompletionItemKind::METHOD)
    ) {
        return None;
    }
    let text = editor.text();
    let cursor = editor.cursor();
    let line = text.line_start_offset(text.offset_to_point(cursor).row);
    let prefix = text.slice(line..cursor).to_string();
    let statement = prefix.rsplit(';').next().unwrap_or_default().trim_start();
    if matches!(
        statement.split_whitespace().next(),
        Some("from" | "import" | "def")
    ) {
        return None;
    }
    let (name, end) = match &mut item.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => {
            (&mut edit.new_text, text.position_to_offset(&edit.range.end))
        }
        Some(CompletionTextEdit::InsertAndReplace(edit)) => (
            &mut edit.new_text,
            text.position_to_offset(&edit.replace.end),
        ),
        None => (item.insert_text.as_mut().unwrap_or(&mut item.label), cursor),
    };
    if name.contains(['(', '\n'])
        || text.chars_at(end).find(|c| !matches!(c, ' ' | '\t')) == Some('(')
    {
        return None;
    }
    let args = item
        .detail
        .as_deref()
        .and_then(crate::language::call_arguments)
        .unwrap_or_else(|| crate::snippets::Snippet::expand("($0)"));
    name.push_str(&args.text);
    Some(args)
}

pub(super) struct Menu {
    revision: u64,
    cursor: usize,
    pub(super) selected: usize,
    scroll: UniformListScrollHandle,
    docs: Option<SharedString>,
    lookup: Option<gpui::Task<()>>,
}

impl PythonEditor {
    pub(super) fn track_completions(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        cx.observe(editor, |this, editor, cx| {
            let state = editor.read(cx);
            let results = state.completion_menu_state();
            if results.open && !results.items.is_empty() {
                this.completion = Some(Menu {
                    revision: results.revision(),
                    cursor: state.cursor(),
                    selected: 0,
                    scroll: UniformListScrollHandle::default(),
                    docs: None,
                    lookup: None,
                });
                editor.update(cx, |state, cx| state.dismiss_completion_overlay(cx));
                this.action_menu = None;
                this.dismiss_hover(cx);
                this.select_completion(0, cx);
            } else if this
                .completion
                .as_ref()
                .is_some_and(|m| m.cursor != state.cursor() || m.revision != results.revision())
            {
                this.close_completion(cx);
            }
        })
        .detach();
        cx.subscribe(editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::Change) {
                this.close_completion(cx);
            }
        })
        .detach();
    }

    fn close_completion(&mut self, cx: &mut Context<Self>) {
        if self.completion.take().is_some() {
            cx.notify();
        }
    }

    fn select_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.completion else {
            return;
        };
        let results = self.editor.read(cx).completion_menu_state();
        let Some(item) = results.items.get(index) else {
            return;
        };
        menu.selected = index;
        menu.lookup = None;
        menu.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        menu.docs = item
            .documentation
            .as_ref()
            .and_then(crate::language::documentation_markdown)
            .map(Into::into);
        if menu.docs.is_none()
            && let Some(client) = self.client.clone()
            && matches!(
                item.kind,
                Some(
                    lsp_types::CompletionItemKind::FUNCTION
                        | lsp_types::CompletionItemKind::CLASS
                        | lsp_types::CompletionItemKind::METHOD
                )
            )
        {
            let name = item.label.clone();
            let revision = menu.revision;
            let (snapshot, cursor) = Self::source(self.editor.read(cx), self.cell.as_deref());
            menu.lookup = Some(cx.spawn(async move |this, cx| {
                smol::Timer::after(std::time::Duration::from_millis(140)).await;
                if let Some(body) = client.completion_docs(snapshot, cursor, name).await {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(menu) = &mut this.completion
                            && menu.revision == revision
                            && menu.selected == index
                        {
                            menu.docs = Some(body.into());
                            cx.notify();
                        }
                    });
                }
            }));
        }
        cx.notify();
    }

    pub(super) fn move_completion(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &self.completion else {
            return false;
        };
        let count = self.editor.read(cx).completion_menu_state().items.len();
        if count == 0 {
            return false;
        }
        cx.stop_propagation();
        self.select_completion(
            (menu.selected + if down { 1 } else { count - 1 }) % count,
            cx,
        );
        true
    }

    pub(super) fn choose_completion(
        &mut self,
        index: usize,
        tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.completion.take() else {
            return;
        };
        let owner = cx.weak_entity();
        self.editor.update(cx, |editor, cx| {
            let results = editor.completion_menu_state();
            if !editor.is_editable()
                || menu.revision != results.revision()
                || menu.cursor != editor.cursor()
            {
                return;
            }
            let Some(mut item) = results.items.get(index).cloned() else {
                return;
            };
            let start = results.trigger_start_offset.unwrap_or(menu.cursor);
            let call = if tab {
                add_call(&mut item, editor)
            } else {
                None
            };
            editor.insert_completion(&item, start..menu.cursor, window, cx);
            if let Some(args) = call
                && let Some(offset) = editor.cursor().checked_sub(args.text.len())
            {
                let end = editor.cursor();
                // Start tracking after the insertion's own edit event. The final
                // cursor accounts for imports inserted above the call.
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |this, cx| {
                        let editor = this.editor.read(cx);
                        if editor.cursor() == end
                            && editor.text().slice(offset..end) == args.text.as_str()
                        {
                            this.method_name.set(None);
                            this.snippet = crate::snippets::Session::new(args.stops, offset);
                            this.select_stop(cx);
                        }
                    });
                });
            }
        });
        cx.notify();
    }
}

impl Menu {
    pub(super) fn popup(
        &self,
        editor: Entity<EditorState>,
        cx: &Context<PythonEditor>,
    ) -> impl IntoElement {
        let selected = self.selected;
        let docs = self.docs.clone();
        let revision = self.revision;
        let font = typography::interface(cx);
        let row_height = font * 2.;
        let view = cx.weak_entity();
        let source = editor.clone();
        let count = editor.read(cx).completion_menu_state().items.len();
        let list = uniform_list("completion-rows", count, move |range, _, cx| {
            let results = source.read(cx).completion_menu_state();
            let theme = cx.theme();
            let accent = theme.accent;
            range
                .filter_map(|index| {
                    let item = results.items.get(index)?;
                    let handle = view.clone();
                    let label = &item.label;
                    let matches = label
                        .strip_prefix(&results.query)
                        .filter(|_| !results.query.is_empty())
                        .map(|_| {
                            (
                                0..results.query.len(),
                                gpui::HighlightStyle {
                                    color: Some(theme.blue),
                                    ..Default::default()
                                },
                            )
                        });
                    Some(
                        div()
                            .id(index)
                            .debug_selector(|| format!("completion-row-{index}"))
                            .aria_label(label.clone())
                            .cursor_pointer()
                            .flex()
                            .w_full()
                            .items_center()
                            .gap_3()
                            .px_2()
                            .h(row_height)
                            .rounded(theme.radius / 2.)
                            .hover(move |s| s.bg(accent))
                            .when(index == selected, |row| {
                                row.bg(accent).text_color(theme.accent_foreground)
                            })
                            .when(item.deprecated.unwrap_or(false), |row| row.line_through())
                            .child(div().min_w_0().truncate().child(
                                gpui::StyledText::new(label.clone()).with_highlights(matches),
                            ))
                            .children(item.detail.as_ref().map(|detail| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .italic()
                                    .text_color(theme.muted_foreground)
                                    .child(detail.clone())
                            }))
                            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(move |_, window, cx| {
                                let _ = handle.update(cx, |this, cx| {
                                    if this
                                        .completion
                                        .as_ref()
                                        .is_some_and(|m| m.revision == revision)
                                    {
                                        this.choose_completion(index, false, window, cx);
                                    }
                                });
                            }),
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .w_full();
        let outside = cx.listener(|this, _, _, cx| this.close_completion(cx));
        let controls = cx.entity();
        deferred(
            canvas(
                move |_, window, cx| {
                    let state = editor.read(cx);
                    let geometry = state.prepaint_caret_geometry()?;
                    let caret = geometry.cursor_bounds().origin;
                    let top = caret.y + geometry.scroll_offset().y;
                    let gap = px(4.);
                    let below = top + geometry.line_height() + gap;
                    let room = window.bounds().size;
                    let area = controls.read(cx).overlay_area(
                        geometry.input_bounds(),
                        top,
                        top + geometry.line_height(),
                    )?;
                    let above = top - area.top() - gap * 2.;
                    let remaining = area.bottom() - below - gap;
                    let height = above.max(remaining).max(row_height);
                    let width = state
                        .lsp()
                        .completion_menu
                        .max_width
                        .min(room.width - gap * 2.);
                    let stacked = docs.is_some() && room.width < width * 2. + gap * 3.;
                    let max_list = if stacked { height * 0.5 } else { height };
                    let list_height = (row_height * count.min(9) as f32)
                        .min((max_list - window.rem_size() * 0.5 - px(2.)).max(row_height));
                    let mut popup = div()
                        .id(("completion-popup", revision as usize))
                        .flex()
                        .gap(gap)
                        .items_start()
                        .when(stacked, |d| d.flex_col())
                        .text_size(font)
                        .on_mouse_down_out(outside)
                        .child(
                            div()
                                .id("suggestions")
                                .occlude()
                                .popover_style(cx)
                                .p_1()
                                .w(width)
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(list.h(list_height)),
                        )
                        .children(docs.map(|text| {
                            let max_docs = if stacked {
                                height - max_list - gap
                            } else {
                                height
                            };
                            div()
                                .id(("completion-docs", selected))
                                .debug_selector(|| "completion-docs".into())
                                .occlude()
                                .popover_style(cx)
                                .p_2()
                                .w(width)
                                .max_h(max_docs.min(font * 22.))
                                .overflow_y_scroll()
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .child(markdown_view("suggestion-docstring", text, cx))
                        }))
                        .into_any_element();
                    let extent = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let x = (caret.x - gap)
                        .min(room.width - extent.width - gap)
                        .max(gap);
                    let y = if extent.height > remaining && above > remaining {
                        top - gap - extent.height
                    } else {
                        below
                    };
                    if y < area.top() || y + extent.height > area.bottom() {
                        return None;
                    }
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

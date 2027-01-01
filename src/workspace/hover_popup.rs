use super::{PythonEditor, typography};
use crate::editor::character_at;
use gpui::{
    AvailableSpace, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, div, point, px, size,
};
use gpui_component::{
    ActiveTheme, ThemeStyled,
    input::EditorState,
    text::{TextView, TextViewStyle},
};
use lsp_types::{HoverContents, MarkupKind};
use std::ops::Range;

pub(super) struct HoverPopup {
    range: Range<usize>,
    markdown: SharedString,
}

pub(super) fn documentation(markdown: SharedString, cx: &gpui::App) -> impl IntoElement {
    div()
        .mt_1()
        .pt_1()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(markdown_view("docstring", markdown, cx))
}

pub(super) fn markdown_view(id: &'static str, markdown: SharedString, cx: &gpui::App) -> TextView {
    let style = TextViewStyle::default()
        .paragraph_gap(gpui::rems(0.5))
        .code_block(
            StyleRefinement::default()
                .bg(cx.theme().transparent)
                .p_0()
                .border_0()
                .rounded_none()
                .text_size(typography::editor(cx)),
        );
    TextView::markdown(id, markdown)
        .style(style)
        .code_block_actions(|_, _, _| gpui::Empty)
        .selectable(true)
        .on_link_click(|url, _, _, cx| {
            if url.starts_with("https://") || url.starts_with("http://") {
                cx.open_url(url);
            }
        })
}

impl PythonEditor {
    // The native popover fixes fenced code at 0.75rem. Keep the editor's
    // debounced provider and take over presentation for Markdown responses.
    pub(super) fn track_hover(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let mut cursor = editor.read(cx).cursor();
        cx.observe(editor, move |this, editor, cx| {
            let state = editor.read(cx);
            let moved = cursor != state.cursor();
            cursor = state.cursor();
            if let Some(hover) = state.hover_popover()
                && let HoverContents::Markup(markup) = &hover.hover.contents
                && markup.kind == MarkupKind::Markdown
            {
                if this.completion.is_none() && this.action_menu.is_none() {
                    this.hover = Some(HoverPopup {
                        range: hover.symbol_range.clone(),
                        markdown: markup.value.clone().into(),
                    });
                }
                editor.update(cx, |state, cx| state.dismiss_hover_popover(cx));
                cx.notify();
            } else if moved {
                this.dismiss_hover(cx);
            }
        })
        .detach();
    }

    pub(super) fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            cx.notify();
        }
    }
}

impl HoverPopup {
    pub(super) fn popup(
        &self,
        editor: Entity<EditorState>,
        cx: &Context<PythonEditor>,
    ) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let controls = cx.entity();
        let close = workspace.clone();
        let range = self.range.clone();
        let markdown = self.markdown.clone();
        gpui::deferred(
            gpui::canvas(
                move |_, window, cx| {
                    let state = editor.read(cx);
                    let anchor = state.range_to_bounds(&range)?;
                    let room = window.bounds().size;
                    let area = controls.read(cx).overlay_area(
                        state.input_bounds(),
                        anchor.top(),
                        anchor.bottom(),
                    )?;
                    let above = anchor.top() - area.top();
                    let below = area.bottom() - anchor.bottom();
                    let max_height =
                        (above.max(below) - px(8.)).clamp(px(0.), window.rem_size() * 20.);
                    let (header, docs) = match markdown.split_once("\n```\n---\n") {
                        Some((label, docs)) => (format!("{label}\n```").into(), Some(docs)),
                        None => (markdown.clone(), None),
                    };
                    let close = close.clone();
                    let mut popup = div()
                        .id("identifier-hover")
                        .debug_selector(|| "identifier-hover".into())
                        .occlude()
                        .popover_style(cx)
                        .text_size(typography::interface(cx))
                        .p_2()
                        .max_w((room.width - px(16.)).min(window.rem_size() * 32.))
                        .max_h(max_height)
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down_out(move |_, _, cx| {
                            let _ = close.update(cx, |w, cx| w.dismiss_hover(cx));
                        })
                        .child(markdown_view("hover-markdown", header, cx))
                        .children(docs.map(|docs| documentation(docs.to_owned().into(), cx)))
                        .into_any_element();
                    let extent = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let x = anchor
                        .left()
                        .min(room.width - extent.width - px(8.))
                        .max(px(0.));
                    let y = if extent.height <= above || above > below {
                        anchor.top() - extent.height
                    } else {
                        anchor.bottom()
                    };
                    let origin = point(x, y);
                    popup.prepaint_at(origin, window, cx);
                    Some((popup, gpui::Bounds::new(origin, extent)))
                },
                move |_, popup, window, cx| {
                    if let Some((mut popup, bounds)) = popup {
                        popup.paint(window, cx);
                        let exit = workspace.clone();
                        window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                let _ = exit.update(cx, |w, cx| w.dismiss_hover(cx));
                            }
                        });
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && !bounds.contains(&event.position)
                            {
                                let _ = workspace.update(cx, |w, cx| {
                                    if !character_at(w.editor.read(cx), event.position).is_some_and(
                                        |offset| {
                                            w.hover
                                                .as_ref()
                                                .is_some_and(|h| h.range.contains(&offset))
                                        },
                                    ) {
                                        w.dismiss_hover(cx);
                                    }
                                });
                            }
                        });
                    }
                },
            )
            .absolute(),
        )
    }
}

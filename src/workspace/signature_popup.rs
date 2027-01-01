use super::PythonEditor;
use crate::language::{Signature, Ty};
use gpui::{
    AvailableSpace, Context, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, size,
};
use gpui_component::{ActiveTheme, ThemeStyled};
use std::time::Duration;

impl PythonEditor {
    pub(super) fn signature_popup(&self, cx: &Context<Self>) -> impl IntoElement {
        let editor = self.editor.clone();
        let help = &self.signature;
        let controls = cx.entity();
        let docs = help.documentation.clone();
        let signature = gpui::StyledText::new(help.label.clone()).with_highlights(
            help.active.clone().map(|range| {
                (
                    range,
                    gpui::HighlightStyle {
                        font_weight: Some(gpui::FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            }),
        );
        // Resolve the caret after the editor lays out this frame, including scroll changes.
        gpui::deferred(
            gpui::canvas(
                move |_, window, cx| {
                    let editor = editor.read(cx);
                    if !editor.focus_handle(cx).is_focused(window)
                        || editor.completion_menu_state().open
                    {
                        return None;
                    }
                    let geometry = editor.prepaint_caret_geometry()?;
                    let caret = geometry.cursor_bounds().origin;
                    let top = caret.y + geometry.scroll_offset().y;
                    let room = controls.read(cx).overlay_area(
                        geometry.input_bounds(),
                        top,
                        top + geometry.line_height(),
                    )?;
                    let below = top + geometry.line_height() + px(4.);
                    if !room.contains(&gpui::point(caret.x, top + geometry.line_height() / 2.)) {
                        return None;
                    }
                    let mut popup = div()
                        .id("signature-help")
                        .occlude()
                        .popover_style(cx)
                        .text_size(super::typography::interface(cx))
                        .px_2()
                        .py_1()
                        .max_w(room.size.width.min(px(480.)))
                        .max_h(
                            (room.size.height / 2.)
                                .min(px(240.))
                                .min((top - room.top() - px(4.)).max(room.bottom() - below)),
                        )
                        .overflow_y_scroll()
                        .child(
                            div()
                                .text_size(super::typography::editor(cx))
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(signature),
                        )
                        .children(
                            docs.map(|docs| super::hover_popup::documentation(docs.into(), cx)),
                        )
                        .into_any_element();
                    let size = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        window,
                        cx,
                    );
                    let x = (caret.x - px(4.))
                        .min(room.right() - size.width)
                        .max(room.left());
                    let y = if below + size.height > room.bottom()
                        && top - room.top() > room.bottom() - below
                    {
                        top - size.height - px(4.)
                    } else {
                        below
                    };
                    popup.prepaint_at(gpui::point(x, y), window, cx);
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

    pub(super) fn signature_help(&mut self, client: &Ty, cx: &mut Context<Self>) {
        let client = client.clone();
        let (text, cursor) = Self::source(self.editor.read(cx), self.cell.as_deref());
        self.signature_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(90)).await;
            let signature = Signature::for_call(&client, text, cursor)
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.signature != signature {
                    this.signature = signature;
                    cx.notify();
                }
            });
        });
    }
}

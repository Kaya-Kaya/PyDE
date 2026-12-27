use super::{DiagnosticSet, Workspace};
use crate::{editor::character_at, language::collect_diagnostics};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder,
};
use gpui_component::{
    ActiveTheme,
    highlighter::DiagnosticSeverity as Severity,
    input::{EditorState, RangeDecoration, RangeDecorationStyle, RopeExt, TextDecoration},
};
use std::{collections::BTreeSet, time::Duration};

fn priority(severity: Severity) -> u8 {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
        Severity::Hint => 3,
    }
}

// GPUI uses the last underline at each byte. Give it non-overlapping spans
// in source order, keeping the full original ranges for the Diagnostics panel.
fn editor_diagnostics(report: &DiagnosticSet, editor: &mut DiagnosticSet) {
    let entries: Vec<_> = report.iter().collect();
    let mut events = Vec::with_capacity(entries.len() * 2);
    for (index, entry) in entries.iter().enumerate() {
        if !entry.range.is_empty() {
            let key = (priority(entry.severity), index);
            events.push((entry.diagnostic.range.start, true, key));
            events.push((entry.diagnostic.range.end, false, key));
        }
    }
    events.sort_unstable();
    let mut active = BTreeSet::new();
    let mut visible: Option<(usize, lsp_types::Position)> = None;
    for (position, starts, key) in events {
        if starts {
            active.insert(key);
        } else {
            active.remove(&key);
        }
        let next = active.first().map(|&(_, index)| index);
        if let Some((index, start)) = visible {
            if next == Some(index) {
                continue;
            }
            if start < position {
                let mut diagnostic = entries[index].diagnostic.clone();
                diagnostic.range = start..position;
                editor.push(diagnostic);
            }
        }
        visible = next.map(|style| (style, position));
    }
}

impl Workspace {
    fn problem_at(
        editor: &EditorState,
        report: Option<&DiagnosticSet>,
        position: gpui::Point<gpui::Pixels>,
    ) -> Option<usize> {
        if editor.diagnostics()?.is_empty() {
            return None;
        }
        let offset = character_at(editor, position)?;
        report?
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.range.contains(&offset))
            .min_by_key(|(_, entry)| priority(entry.severity))
            .map(|(index, _)| index)
    }

    fn hover_problem(&mut self, next: Option<usize>, cx: &mut Context<Self>) {
        if next != self.hovered_problem {
            self.hovered_problem = next;
            if let Some(index) = next {
                self.problems_scroll.scroll_to_item(index);
            }
            cx.notify();
        }
    }

    pub(super) fn problem_tracker(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let editor = self.editor.clone();
        let hovered = self.hovered_problem;
        let report = self.last_problems.clone();
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, hitbox, window, cx| {
                // Global mouse listeners bypass popup occlusion unless we check
                // the editor's hitbox before resolving the underlying text.
                // Recheck after layout, even if diagnostics or scrolling changed
                // underneath a stationary pointer.
                let next = if hitbox.is_hovered(window) {
                    Self::problem_at(editor.read(cx), report.as_ref(), window.mouse_position())
                } else {
                    None
                };
                if next != hovered {
                    let workspace = workspace.clone();
                    cx.defer(move |cx| {
                        let _ = workspace.update(cx, |this, cx| this.hover_problem(next, cx));
                    });
                }
                // Capture before the editor or its overlays handle the event.
                let exit = workspace.clone();
                window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = exit.update(cx, |this, cx| {
                            this.dismiss_hover(cx);
                            this.hover_problem(None, cx);
                        });
                    }
                });
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let next = if hitbox.is_hovered(window) {
                            Self::problem_at(editor.read(cx), report.as_ref(), event.position)
                        } else {
                            None
                        };
                        let _ = workspace.update(cx, |this, cx| this.hover_problem(next, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn preview_problem(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let entry = index.and_then(|i| {
            if self.editor.read(cx).diagnostics()?.is_empty() {
                return None;
            }
            self.last_problems.as_ref()?.iter().nth(i)
        });
        let Some(entry) = entry else {
            self.preview_row = None;
            self.problem_highlight.clear(cx);
            return;
        };
        let color = match entry.diagnostic.severity {
            Severity::Error => cx.theme().red,
            Severity::Warning => cx.theme().yellow,
            _ => cx.theme().muted_foreground,
        };
        let highlight = RangeDecoration::new(entry.range.clone())
            .with_style(RangeDecorationStyle::Fill)
            .with_color(color.opacity(0.25));
        self.preview_row = index;
        self.problem_highlight.set(vec![highlight], cx);
    }

    pub(super) fn problems_pane(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        // GPUI clears the editor's diagnostics on each keystroke. Keep the
        // last completed report visible while a replacement is pending.
        let diagnostics = self.last_problems.as_ref()?;
        let rows = diagnostics.iter().enumerate().map(|(index, entry)| {
            let diagnostic = &entry.diagnostic;
            let start = diagnostic.range.start;
            let (label, color) = match diagnostic.severity {
                Severity::Error => ("Error", cx.theme().red),
                Severity::Warning => ("Warning", cx.theme().yellow),
                Severity::Info => ("Info", cx.theme().muted_foreground),
                Severity::Hint => ("Hint", cx.theme().muted_foreground),
            };
            let hover = cx.theme().secondary;
            div()
                .id(("problem", index))
                .cursor_pointer()
                .px_3()
                .py_2()
                .when(self.hovered_problem == Some(index), |row| {
                    row.bg(color.opacity(0.14)).border_l_2().border_color(color)
                })
                .hover(move |style| style.bg(hover))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.preview_problem(Some(index), cx);
                    } else if this.preview_row == Some(index) {
                        this.preview_problem(None, cx);
                    }
                }))
                .child(
                    div()
                        .text_size(super::typography::SECONDARY)
                        .text_color(color)
                        .child(format!(
                            "{label} · Ln {}, Col {}",
                            start.line + 1,
                            start.character + 1
                        )),
                )
                .child(diagnostic.message.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(start, window, cx);
                        editor.focus(window, cx);
                    });
                }))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .min_w_0()
                .text_size(super::typography::INTERFACE)
                .child(div().flex_shrink_0().p_2().child("Diagnostics"))
                .child(
                    div()
                        .id("problems")
                        .track_scroll(&self.problems_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows),
                ),
        )
    }
}

impl Workspace {
    pub(super) fn check(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let path = self.document.path.clone();
        let text = self.editor.read(cx).text().clone();
        self.diagnostics_task = cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(180)).await;
            let (items, status) =
                collect_diagnostics(client.as_deref(), path.as_deref(), &text).await;
            let _ = this.update(cx, |this, cx| {
                if this.editor.read(cx).text() != &text {
                    return;
                }
                this.status = status;
                this.set_problems(items, cx);
            });
        });
    }

    pub(super) fn set_problems(
        &mut self,
        items: Vec<lsp_types::Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        let text = self.editor.read(cx).text().clone();
        let mut report = DiagnosticSet::new(&text);
        let mut fades: Vec<TextDecoration> = Vec::new();
        for item in items {
            if item.severity != Some(lsp_types::DiagnosticSeverity::HINT) {
                report.push(item);
            } else if item
                .tags
                .as_deref()
                .unwrap_or_default()
                .contains(&lsp_types::DiagnosticTag::UNNECESSARY)
            {
                // Native hint fading is fixed at 50%. Merge sorted ranges so
                // overlapping hints don't compound the lighter fade.
                let range = text.position_to_offset(&item.range.start)
                    ..text.position_to_offset(&item.range.end);
                if let Some(last) = fades.last_mut()
                    && last.range.end >= range.start
                {
                    last.range.end = last.range.end.max(range.end);
                } else {
                    fades.push(TextDecoration::new(
                        range,
                        gpui::HighlightStyle {
                            fade_out: Some(0.3),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        self.hint_fades.set(fades, cx);
        self.last_problems = self.editor.update(cx, |editor, cx| {
            let set = editor.diagnostics_mut()?;
            set.reset(&text);
            editor_diagnostics(&report, set);
            cx.notify();
            (!report.is_empty()).then_some(report)
        });
        if self.preview_row.is_some() {
            self.preview_problem(self.preview_row, cx);
        }
        cx.notify();
    }
}

use super::{DiagnosticSet, Workspace};
use crate::icons::Icon;
use crate::{editor::character_at, language::collect_diagnostics};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder,
};
use gpui_component::{
    ActiveTheme,
    highlighter::DiagnosticSeverity as Severity,
    input::{RangeDecoration, RangeDecorationStyle, RopeExt, TextDecoration},
};
use std::{collections::BTreeSet, time::Duration};

#[derive(Default)]
pub(super) struct Filters(Vec<Severity>);

impl gpui::Global for Filters {}

// ty embeds supplementary notes in the message, including continuation lines.
fn message_parts(message: &str) -> (&str, Vec<String>) {
    let mut parts = message.split("\ninfo: ");
    let summary = parts.next().unwrap_or_default().trim_end();
    let mut details: Vec<String> = Vec::new();
    for part in parts.map(str::trim_end).filter(|part| !part.is_empty()) {
        if part.starts_with([' ', '\t'])
            && let Some(previous) = details.last_mut()
        {
            previous.push('\n');
            previous.push_str(part);
        } else {
            details.push(part.to_owned());
        }
    }
    (summary, details)
}

pub(super) fn diagnostic_message(
    id: impl Into<gpui::ElementId>,
    message: &str,
    cx: &gpui::App,
) -> impl IntoElement {
    // Only backtick pairs are markup. Escape punctuation in ty/Ruff prose.
    let mut markdown = String::new();
    for (i, line) in message.lines().enumerate() {
        if i > 0 {
            markdown.push_str("  \n");
        }
        let mut rest = line;
        while !rest.is_empty() {
            if let Some((code, after)) = rest.strip_prefix('`').and_then(|s| s.split_once('`'))
                && !code.is_empty()
            {
                if !markdown.is_empty() && !markdown.ends_with(char::is_whitespace) {
                    markdown.push('\u{2009}');
                }
                markdown.push('`');
                markdown.push_str(code);
                markdown.push('`');
                if !after.is_empty() && !after.starts_with(char::is_whitespace) {
                    markdown.push('\u{2009}');
                }
                rest = after;
            } else {
                let ch = rest.chars().next().unwrap();
                if ch.is_ascii_punctuation() {
                    markdown.push('\\');
                }
                markdown.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
    }
    gpui_component::text::TextView::markdown(id, markdown)
        .selectable(false)
        .inline_code_style(
            gpui::StyleRefinement::default()
                .font_family(cx.theme().mono_font_family.clone())
                .bg(cx.theme().foreground.opacity(0.13))
                .rounded(gpui::px(4.))
                .px(gpui::px(4.))
                .py(gpui::px(1.)),
        )
}

fn severity_style(severity: Severity, cx: &gpui::App) -> (&'static str, Icon, gpui::Hsla) {
    match severity {
        Severity::Error => ("Error", Icon::Error, cx.theme().red),
        Severity::Warning => ("Warning", Icon::Warning, cx.theme().yellow),
        Severity::Info => ("Info", Icon::Info, cx.theme().blue),
        Severity::Hint => ("Hint", Icon::Info, cx.theme().muted_foreground),
    }
}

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
pub(super) fn editor_diagnostics(report: &DiagnosticSet, editor: &mut DiagnosticSet) {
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
        offset: usize,
        report: Option<&DiagnosticSet>,
        hidden: &[Severity],
    ) -> Option<usize> {
        report?
            .iter()
            .enumerate()
            .filter(|(_, entry)| !hidden.contains(&entry.severity) && entry.range.contains(&offset))
            .min_by_key(|(_, entry)| priority(entry.severity))
            .map(|(index, _)| index)
    }

    fn hover_problem(&mut self, next: Option<usize>, cx: &mut Context<Self>) {
        if next != self.hovered_problem {
            self.hovered_problem = next;
            if let Some(index) = next
                && let Some(report) = &self.last_problems
            {
                let row = report
                    .iter()
                    .take(index)
                    .filter(|entry| !cx.global::<Filters>().0.contains(&entry.severity))
                    .count();
                self.problems_scroll.scroll_to_item(row);
            }
            cx.notify();
        }
    }

    pub(super) fn problem_tracker(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let editor = self.editor.clone();
        let notebook = self.notebook.clone();
        let hovered = self.hovered_problem;
        let report = self.last_problems.clone();
        let hidden = cx.global::<Filters>().0.clone();
        let resolve = move |position, cx: &gpui::App| {
            let offset = if let Some(book) = &notebook {
                book.read(cx).diagnostic_offset(position, cx)?
            } else {
                let editor = editor.read(cx);
                if editor.diagnostics()?.is_empty() {
                    return None;
                }
                character_at(editor, position)?
            };
            Self::problem_at(offset, report.as_ref(), &hidden)
        };
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, hitbox, window, cx| {
                // Global mouse listeners bypass popup occlusion unless we check
                // the editor's hitbox before resolving the underlying text.
                // Recheck after layout, even if diagnostics or scrolling changed
                // underneath a stationary pointer.
                let next = if hitbox.is_hovered(window) {
                    resolve(window.mouse_position(), cx)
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
                            resolve(event.position, cx)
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

    pub(super) fn preview_problem(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.preview_row = None;
        self.problem_highlight.clear(cx);
        let entry = index.and_then(|i| {
            if self.notebook.is_none() && self.editor.read(cx).diagnostics()?.is_empty() {
                return None;
            }
            self.last_problems
                .as_ref()?
                .iter()
                .nth(i)
                .filter(|e| !cx.global::<Filters>().0.contains(&e.severity))
        });
        let Some(entry) = entry else {
            return;
        };
        let mut range = entry.range.clone();
        if let Some(book) = &self.notebook {
            let Some((target, local)) =
                book.read(cx)
                    .diagnostic_target(entry.diagnostic.range.start, range, cx)
            else {
                return;
            };
            self.problem_highlight = target;
            range = local;
        }
        let (_, _, color) = severity_style(entry.diagnostic.severity, cx);
        let highlight = RangeDecoration::new(range)
            .with_style(RangeDecorationStyle::Fill)
            .with_color(color.opacity(0.25));
        self.preview_row = index;
        self.problem_highlight.set(vec![highlight], cx);
    }

    pub(super) fn track_filters(cx: &mut Context<Self>) {
        cx.default_global::<Filters>();
        cx.observe_global::<Filters>(|this, cx| {
            this.preview_problem(None, cx);
            this.hovered_problem = None;
            cx.notify();
        })
        .detach();
    }
}

pub(super) fn counters(status: &crate::language::DiagnosticStatus, cx: &gpui::App) -> gpui::Div {
    let counts = [
        (Severity::Error, status.errors),
        (Severity::Warning, status.warnings),
        (Severity::Info, status.info),
    ];
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .children(counts.into_iter().map(|(severity, count)| {
            let (label, icon, color) = severity_style(severity, cx);
            let hidden = cx.global::<Filters>().0.contains(&severity);
            let action = if hidden { "Show" } else { "Hide" };
            let tooltip = format!(
                "{action} {}",
                match severity {
                    Severity::Error => "errors",
                    Severity::Warning => "warnings",
                    _ => "information",
                }
            );
            let theme = cx.theme();
            super::status_button(label, cx)
                .debug_selector(move || format!("filter-{label}"))
                .when(hidden, |button| {
                    button.text_color(theme.muted_foreground.opacity(0.75))
                })
                .aria_label(format!("{label} ({count})"))
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
                })
                .on_click(move |_, _, cx| {
                    let hidden = &mut cx.global_mut::<Filters>().0;
                    if hidden.contains(&severity) {
                        hidden.retain(|s| *s != severity);
                    } else {
                        hidden.push(severity);
                    }
                })
                .child(icon.medium().when(!hidden, |icon| icon.text_color(color)))
                .child(count.to_string())
        }))
}

impl Workspace {
    pub(super) fn problems_pane(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        // GPUI clears the editor's diagnostics on each keystroke. Keep the
        // last completed report visible while a replacement is pending.
        let diagnostics = self.last_problems.as_ref()?;
        // Keep the original index for previews and expanded details.
        let mut visible = diagnostics
            .iter()
            .enumerate()
            .filter(|(_, entry)| !cx.global::<Filters>().0.contains(&entry.severity))
            .peekable();
        visible.peek()?;
        let rows = visible.map(|(index, entry)| {
            let diagnostic = &entry.diagnostic;
            let start = diagnostic.range.start;
            let location = self
                .notebook
                .as_ref()
                .and_then(|book| book.read(cx).location(start));
            let local = location.map_or(start, |(_, p)| p);
            let cell = location
                .map(|(i, _)| format!("Cell {} · ", i + 1))
                .unwrap_or_default();
            let (summary, details) = message_parts(&diagnostic.message);
            let expanded = self.expanded_details.contains(&index);
            let (label, icon, color) = severity_style(diagnostic.severity, cx);
            let hover = cx.theme().secondary;
            div()
                .id(("problem", index))
                .debug_selector(|| format!("problem-{index}"))
                .cursor_pointer()
                .px_3()
                .pr(cx.theme().font_size * 0.75 + self.edge_inset)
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
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(super::typography::secondary(cx))
                        .text_color(color)
                        .child(icon.normal())
                        .child(format!(
                            "{label} · {cell}Ln {}, Col {}",
                            local.line + 1,
                            local.character + 1
                        )),
                )
                .child(diagnostic_message("summary", summary, cx))
                .when(!details.is_empty(), |row| {
                    row.child(
                        div()
                            .mt_1()
                            .text_size(super::typography::secondary(cx))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                div()
                                    .id(("diagnostic-details", index))
                                    .debug_selector(|| format!("diagnostic-details-{index}"))
                                    .hover(|style| style.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !this.expanded_details.remove(&index) {
                                            this.expanded_details.insert(index);
                                        }
                                        cx.notify();
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(crate::icons::Icon::disclosure(expanded).small())
                                    .child(format!("Details ({})", details.len())),
                            )
                            .when(expanded, |section| {
                                section.children(details.iter().enumerate().map(|(i, detail)| {
                                    div().mt_1().flex().gap_1().child("•").child(
                                        div().min_w_0().flex_1().child(diagnostic_message(
                                            ("detail", i),
                                            detail,
                                            cx,
                                        )),
                                    )
                                }))
                            }),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(book) = &this.notebook {
                        book.update(cx, |book, cx| book.jump(start, window, cx));
                        return;
                    }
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
                .text_size(super::typography::interface(cx))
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
            let (items, status, fixes) =
                collect_diagnostics(client.as_deref(), path.as_deref(), &text).await;
            let _ = this.update(cx, |this, cx| {
                if this.editor.read(cx).text() != &text {
                    return;
                }
                this.status = status;
                this.actions = std::rc::Rc::new(this.actions.refreshed(text, fixes));
                this.editor.update(cx, |editor, _| {
                    editor.lsp_mut().code_action_providers = vec![this.actions.clone()];
                });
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
                            fade_out: Some(0.4),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        self.hint_fades.set(fades, cx);
        // A refreshed row may now refer to a different diagnostic.
        if let Some(previous) = &self.last_problems {
            self.expanded_details.retain(|&index| {
                previous
                    .iter()
                    .nth(index)
                    .zip(report.iter().nth(index))
                    .is_some_and(|(old, new)| old.diagnostic == new.diagnostic)
            });
        }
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

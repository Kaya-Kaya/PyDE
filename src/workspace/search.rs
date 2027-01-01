//! Search controls backed by the editor's search session.
use super::{Workspace, typography};
gpui::actions!(pyde, [NextMatch, PreviousMatch]);
use crate::icons::Icon;
use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable, ThemeStyled,
    button::{Button, ButtonVariants},
    input::{
        EditorState, Enter, Escape, IndentInline, Input, InputEvent, InputState, OutdentInline,
        RangeDecoration, RangeDecorationCollection, ReplaceAll, ReplaceNext,
    },
    tooltip::Tooltip,
};

use std::time::{Duration, Instant};

pub(super) const MOTION: Duration = Duration::from_millis(140);

pub(super) fn popup_progress(elapsed: Duration, closing: bool, window: &mut Window) -> f32 {
    let t = (elapsed.as_secs_f32() / MOTION.as_secs_f32()).min(1.);
    if t < 1. {
        window.request_animation_frame();
    }
    if closing {
        1. - t * t
    } else {
        1. - (1. - t).powi(2)
    }
}

pub(super) fn popup_panel(cx: &gpui::App) -> gpui::Div {
    div()
        .popover_style(cx)
        .border_1()
        .border_color(cx.theme().border)
        .rounded_lg()
        .shadow_lg()
        .occlude()
        .overflow_hidden()
}

pub(super) struct SearchBar {
    motion: Option<Instant>,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    outline: RangeDecorationCollection,
}

impl SearchBar {
    pub fn new(
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let replacement = cx.new(|cx| InputState::new(window, cx));
        let outline = editor.update(cx, |e, cx| {
            e.create_range_decorations_collection(vec![], cx)
        });
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let insensitive = this.editor.read(cx).search_session().case_insensitive;
                this.update_query(insensitive, cx);
            }
        })
        .detach();
        cx.subscribe(editor, |this, editor, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && editor.read(cx).search_session().is_active() {
                this.refresh_match(cx);
            }
        })
        .detach();
        Self {
            motion: None,
            query,
            replacement,
            outline,
        }
    }
}

impl Workspace {
    pub(super) fn open_search(
        &mut self,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.editor.read(cx);
        if !state.search_session().is_active() {
            self.search.motion = Some(cx.background_executor().now());
        }
        let selected = self.notebook.as_ref().map_or_else(
            || state.selected_text().to_string(),
            |book| book.read(cx).selected_text(cx),
        );
        let insensitive = state.search_session().case_insensitive;
        let replace = replace && state.is_replaceable();
        if let Some(controls) = &self.python_editor {
            controls.update(cx, |controls, cx| {
                controls.dismiss_hover(cx);
                controls.completion = None;
                cx.notify();
            });
        }
        self.editor.update(cx, |e, cx| {
            e.dismiss_completion_overlay(cx);
            e.set_search_replace_mode(replace, cx);
        });
        self.search.query.update(cx, |field, cx| {
            if !selected.is_empty() {
                field.set_value(selected, window, cx);
            }
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.update_query(insensitive, cx);
    }

    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) {
        if self.editor.read(cx).search_session().is_active() {
            self.search.motion = Some(cx.background_executor().now());
            if let Some(book) = &self.notebook {
                book.update(cx, |b, cx| b.close_search(cx));
            }
            self.editor.update(cx, |e, cx| e.close_search(cx));
            self.search.outline.clear(cx);
            cx.notify();
        }
    }

    fn update_query(&mut self, insensitive: bool, cx: &mut Context<Self>) {
        let query = self.search.query.read(cx).value();
        self.editor
            .update(cx, |e, cx| e.set_search_query(query, insensitive, cx));
        if let Some(book) = &self.notebook {
            let session = self.editor.read(cx).search_session();
            let query = session.query.clone();
            let whole = session.is_whole_word();
            book.update(cx, |b, cx| b.search(query, insensitive, whole, cx));
        }
        self.refresh_match(cx);
    }

    fn refresh_match(&self, cx: &mut Context<Self>) {
        let matcher = &self.editor.read(cx).search_session().matcher;
        let active = matcher
            .matched_ranges()
            .get(matcher.current_match_index())
            .cloned();
        let accent = cx.theme().primary;
        self.search.outline.set(
            active
                .into_iter()
                .map(|range| RangeDecoration::new(range).with_color(accent))
                .collect(),
            cx,
        );
        cx.notify();
    }

    fn navigate_match(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if let Some(book) = &self.notebook {
            book.update(cx, |b, cx| b.navigate_match(backwards, cx));
            return;
        }
        self.editor.update(cx, |e, cx| {
            if backwards {
                e.previous_search_match(cx);
            } else {
                e.next_search_match(cx);
            }
        });
        self.refresh_match(cx);
    }

    fn replace_matches(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.search.replacement.read(cx).value();
        if let Some(book) = &self.notebook {
            book.update(cx, |b, cx| b.replace_matches(all, &value, window, cx));
            return;
        }
        self.editor.update(cx, |e, cx| {
            if all {
                e.replace_all_search_matches(&value, window, cx);
            } else {
                e.replace_current_search_match(&value, window, cx);
            }
        });
        self.refresh_match(cx);
    }

    fn cycle_search_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).search_session().replace_mode {
            let query = self.search.query.focus_handle(cx);
            if query.is_focused(window) {
                self.search.replacement.focus_handle(cx).focus(window, cx);
            } else {
                query.focus(window, cx);
            }
        }
    }

    pub(super) fn search_bar(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let editor = self.editor.read(cx);
        let session = editor.search_session();
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.search.motion?);
        let closing = !session.is_active();
        if closing && elapsed >= MOTION {
            return None;
        }
        let progress = popup_progress(elapsed, closing, window);
        let replace = session.replace_mode && editor.is_replaceable();
        let insensitive = session.case_insensitive;
        let whole = session.is_whole_word();
        let label = self.notebook.as_ref().map_or_else(
            || session.matcher.label(),
            |book| book.read(cx).search_label(cx),
        );
        let matches = label != "0/0";
        let button = |label: &'static str, icon: Icon, selected: bool| {
            let hover = cx.theme().accent;
            div()
                .id(label)
                .debug_selector(move || label.into())
                .aria_label(label)
                .cursor_pointer()
                .size(px(22.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .when(selected, |b| {
                    b.bg(cx.theme().secondary)
                        .text_color(cx.theme().primary)
                        .border_1()
                        .border_color(cx.theme().primary)
                })
                .hover(move |b| b.bg(hover))
                .tooltip(move |window, cx| {
                    let action: Option<Box<dyn gpui::Action>> = match icon {
                        Icon::PreviousMatch => Some(Box::new(PreviousMatch)),
                        Icon::NextMatch => Some(Box::new(NextMatch)),
                        Icon::Close => Some(Box::new(Escape)),
                        _ => None,
                    };
                    let keys = action
                        .map(|a| window.keystroke_text_for(&*a, cx))
                        .unwrap_or_default();
                    let text = if keys.is_empty() {
                        label.to_owned()
                    } else {
                        format!("{label} ({keys})")
                    };
                    Tooltip::new(text).build(window, cx)
                })
                .child(icon.medium())
        };
        let query = Input::new(&self.search.query)
            .small()
            .focus_bordered(false)
            .suffix(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        button("Match case", Icon::MatchCase, !insensitive).on_click(
                            cx.listener(move |this, _, _, cx| this.update_query(!insensitive, cx)),
                        ),
                    )
                    .child(button("Match whole word", Icon::WholeWord, whole).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.editor
                                .update(cx, |e, cx| e.set_search_whole_word(!whole, cx));
                            this.update_query(insensitive, cx);
                        }),
                    )),
            );
        let row =
            div()
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .child(div().flex_1().min_w_0().child(query))
                .when(editor.is_replaceable(), |row| {
                    row.child(button("Toggle replace", Icon::Replace, replace).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.editor
                                .update(cx, |e, cx| e.set_search_replace_mode(!replace, cx));
                            let field = if replace {
                                &this.search.query
                            } else {
                                &this.search.replacement
                            };
                            field.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }),
                    ))
                })
                .child(
                    button("Previous match", Icon::PreviousMatch, false)
                        .when(!matches, |b| b.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| this.navigate_match(true, cx))),
                )
                .child(
                    button("Next match", Icon::NextMatch, false)
                        .when(!matches, |b| b.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| this.navigate_match(false, cx))),
                )
                .child(div().text_size(typography::secondary(cx)).child(label))
                .child(
                    button("Close search", Icon::Close, false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_search(cx);
                            this.document_focus(cx).focus(window, cx);
                        },
                    )),
                );
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(8.) - px(10.) * (1. - progress))
                .px_2()
                .flex()
                .justify_center()
                .opacity(progress)
                .child(
                    popup_panel(cx)
                        .id("search-panel")
                        .debug_selector(|| "search-panel".into())
                        .key_context("SearchPanel")
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(typography::interface(cx) * 39.)
                        .gap_1()
                        .p_2()
                        .on_action(cx.listener(|this, _: &NextMatch, _, cx| {
                            this.navigate_match(false, cx);
                        }))
                        .on_action(cx.listener(|this, _: &PreviousMatch, _, cx| {
                            this.navigate_match(true, cx);
                        }))
                        .capture_action(cx.listener(|_, _: &Enter, _, cx| {
                            cx.stop_propagation();
                        }))
                        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                            cx.stop_propagation();
                            this.close_search(cx);
                            this.document_focus(cx).focus(window, cx);
                        }))
                        .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                            cx.stop_propagation();
                            this.cycle_search_focus(window, cx);
                        }))
                        .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                            cx.stop_propagation();
                            this.cycle_search_focus(window, cx);
                        }))
                        .child(row)
                        .when(replace, |panel| {
                            panel
                                .on_action(cx.listener(|this, _: &ReplaceNext, window, cx| {
                                    this.replace_matches(false, window, cx)
                                }))
                                .on_action(cx.listener(|this, _: &ReplaceAll, window, cx| {
                                    this.replace_matches(true, window, cx)
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Input::new(&self.search.replacement)
                                                    .small()
                                                    .focus_bordered(false),
                                            ),
                                        )
                                        .child(
                                            Button::new("replace-one")
                                                .small()
                                                .ghost()
                                                .label("Replace")
                                                .tooltip("Replace current match")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.replace_matches(false, window, cx)
                                                })),
                                        )
                                        .child(
                                            Button::new("replace-all")
                                                .small()
                                                .ghost()
                                                .label("Replace All")
                                                .tooltip("Replace all matches")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.replace_matches(true, window, cx)
                                                })),
                                        ),
                                )
                        }),
                ),
        )
    }
}

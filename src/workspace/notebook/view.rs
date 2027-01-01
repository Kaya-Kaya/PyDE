use super::{Control, Notebook, actions::After, typography};
use crate::{
    icons::Icon,
    workspace::{Workspace, hover_popup::markdown_view},
};
use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, RopeExt, StyledExt,
    input::{Editor, Input},
    tooltip::Tooltip,
};

#[derive(Clone)]
struct Drag(gpui::EntityId);
impl Render for Drag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .p_2()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .child(Icon::DragHandle.normal())
    }
}

fn button(label: &'static str, icon: Icon, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label)
        .aria_label(label)
        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
        .flex()
        .items_center()
        .justify_center()
        .size(typography::interface(cx) * 1.75)
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(cx.theme().accent))
        .child(icon.normal())
}

impl Notebook {
    pub(in crate::workspace) fn variables_panel(&self, cx: &App) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(typography::interface(cx))
            .child(
                div()
                    .p_2()
                    .font_semibold()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child("Variables"),
            )
            .child(
                div()
                    .id("notebook-variables")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .children(self.variables.iter().map(|(name, ty, value)| {
                        div()
                            .flex()
                            .flex_col()
                            .py_1()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().truncate().child(name.clone()))
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .text_size(typography::secondary(cx))
                                            .child(ty.clone()),
                                    ),
                            )
                            .when(!value.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(typography::editor(cx))
                                        .child(value.clone()),
                                )
                            })
                    })),
            )
    }

    fn choose_kernel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Python".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            if let Some(path) = paths.into_iter().next() {
                let _ = this.update(cx, |this, cx| {
                    this.disconnect();
                    this.interpreter = Some(path);
                    this.reconnect(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let label = if self.kernel.is_some() && self.version.is_empty() {
            "Starting…".to_owned()
        } else if !self.version.is_empty() {
            format!("Python {}", self.version)
        } else if let Some(path) = &self.interpreter {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            "Python".to_owned()
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                button("Run All", Icon::Run, cx)
                    .debug_selector(|| "notebook-run-all".into())
                    .text_color(cx.theme().green)
                    .on_click(cx.listener(|s, _, w, cx| s.control(Control::RunAll, w, cx))),
            )
            .child(
                button("Interrupt", Icon::Stop, cx)
                    .when(!self.busy(), |d| d.opacity(0.4))
                    .on_click(cx.listener(|s, _, w, cx| s.control(Control::Interrupt, w, cx))),
            )
            .child(
                button("Restart Kernel", Icon::CircularReference, cx)
                    .on_click(cx.listener(|s, _, w, cx| s.control(Control::Restart, w, cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("notebook-interpreter")
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .py_1()
                    .rounded_md()
                    .aria_label("Select Python interpreter")
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().accent))
                    .child(div().truncate().child(label))
                    .child(Icon::Down.small())
                    .on_click(cx.listener(|s, _, w, cx| s.choose_kernel(w, cx))),
            )
    }

    fn add_bar(&self, index: usize, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id(("insert", index))
            .group("add-cell")
            .flex()
            .justify_center()
            .items_center()
            .gap_2()
            .h(typography::interface(cx) * 2.)
            .children(
                [("code", "Code"), ("markdown", "Markdown")]
                    .into_iter()
                    .map(|(kind, label)| {
                        div()
                            .id(kind)
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_size(typography::secondary(cx))
                            .when(index != self.cells.len(), |d| {
                                d.invisible().group_hover("add-cell", |s| s.visible())
                            })
                            .cursor_pointer()
                            .text_color(cx.theme().muted_foreground)
                            .hover(|s| s.bg(cx.theme().accent).text_color(cx.theme().foreground))
                            .child(Icon::Plus.small())
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| s.insert(index, kind, w, cx)))
                    }),
            )
    }

    fn cell(&self, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let cell = &self.cells[index];
        let id = cell.id();
        let active = index == self.active;
        let running = self.running == Some(id);
        let code = cell.code();
        let markdown = cell.data["cell_type"] == "markdown";
        let rendered = cell.rendered;
        let colors = cx.theme();
        let font = typography::interface(cx);
        let count = if running {
            "[*]".into()
        } else if self.queue.contains(&id) {
            "[…]".into()
        } else {
            format!(
                "[{}]",
                cell.data["execution_count"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            )
        };
        let gutter = div()
            .flex()
            .flex_col()
            .items_center()
            .w(font * 3.)
            .flex_shrink_0()
            .child(
                div()
                    .id("drag-cell")
                    .aria_label("Move cell")
                    .cursor(gpui::CursorStyle::OpenHand)
                    .p_1()
                    .text_color(colors.muted_foreground)
                    .child(Icon::DragHandle.compact())
                    .on_drag(Drag(id), |drag, _, _, cx| cx.new(|_| drag.clone())),
            )
            .when(code, |d| {
                d.child(
                    div()
                        .text_size(typography::secondary(cx))
                        .text_color(colors.muted_foreground)
                        .child(count),
                )
            });
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .when(code || markdown, |d| {
                d.child(
                    button(
                        if running {
                            "Interrupt Cell"
                        } else {
                            "Run Cell"
                        },
                        if running { Icon::Stop } else { Icon::Run },
                        cx,
                    )
                    .debug_selector(move || format!("run-cell-{index}"))
                    .text_color(if running { colors.red } else { colors.green })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if running {
                            s.control(Control::Interrupt, w, cx)
                        } else {
                            s.run_cell(index, After::Stay, w, cx)
                        }
                    })),
                )
            })
            .child(
                div()
                    .text_color(colors.muted_foreground)
                    .text_size(typography::secondary(cx))
                    .child(if code {
                        "Code"
                    } else if markdown {
                        "Markdown"
                    } else {
                        "Raw"
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .invisible()
                    .group_hover("cell", |s| s.visible())
                    .when(!running, |d| {
                        d.child(
                            button(
                                if code {
                                    "Convert to Markdown"
                                } else {
                                    "Convert to Code"
                                },
                                if code { Icon::Markdown } else { Icon::Python },
                                cx,
                            )
                            .on_click(cx.listener(
                                move |s, _, w, cx| {
                                    s.convert(index, if code { "markdown" } else { "code" }, w, cx)
                                },
                            )),
                        )
                        .child(
                            button("Delete Cell", Icon::Close, cx)
                                .on_click(cx.listener(move |s, _, w, cx| s.delete(index, w, cx))),
                        )
                    }),
            );
        let state = cell.editor.read(cx);
        let rows = state
            .text()
            .lines_len()
            .max(state.display_map().display_row_count())
            .max(1);
        let body = if rendered {
            div()
                .id("markdown-content")
                .min_h(font * 1.6)
                .w_full()
                .cursor_text()
                .child(markdown_view(
                    "notebook-markdown",
                    cell.source(cx).into(),
                    cx,
                ))
                .on_click(cx.listener(move |s, event: &gpui::ClickEvent, w, cx| {
                    s.select(index, event.click_count() == 2, w, cx)
                }))
                .into_any_element()
        } else {
            let editor = cell.editor.clone();
            div()
                .w_full()
                .min_w_0()
                .h((typography::editor(cx) * 1.5).ceil() * rows as f32 + px(12.))
                .debug_selector(move || format!("cell-editor-{index}"))
                .when(code, |d| {
                    d.capture_any_mouse_down(move |event, window, cx| {
                        crate::editor::definition_click(&editor, event, window, cx)
                    })
                    .capture_action(cx.listener(
                        move |book, _: &gpui_component::input::GoToDefinition, window, cx| {
                            cx.stop_propagation();
                            book.go_to_definition(index, window, cx);
                        },
                    ))
                    .on_action(cx.listener(
                        move |book, _: &super::super::ToggleComment, window, cx| {
                            book.cells[index]
                                .editor
                                .update(cx, |e, cx| crate::editor::toggle_comment(e, window, cx));
                        },
                    ))
                    .on_action(cx.listener(
                        move |book, _: &super::super::MoveLinesUp, window, cx| {
                            book.cells[index].editor.update(cx, |e, cx| {
                                crate::editor::move_lines(
                                    e,
                                    crate::editor::Direction::Up,
                                    &mut [],
                                    window,
                                    cx,
                                )
                            });
                        },
                    ))
                    .on_action(cx.listener(
                        move |book, _: &super::super::MoveLinesDown, window, cx| {
                            book.cells[index].editor.update(cx, |e, cx| {
                                crate::editor::move_lines(
                                    e,
                                    crate::editor::Direction::Down,
                                    &mut [],
                                    window,
                                    cx,
                                )
                            });
                        },
                    ))
                    .capture_action(cx.listener(
                        move |book, _: &gpui_component::input::IndentInline, window, cx| {
                            book.cells[index].navigate(false, window, cx)
                        },
                    ))
                    .capture_action(cx.listener(
                        move |book, _: &gpui_component::input::OutdentInline, window, cx| {
                            book.cells[index].navigate(true, window, cx)
                        },
                    ))
                    .capture_action(cx.listener(
                        move |book, _: &gpui_component::input::Backspace, _, cx| {
                            book.cells[index]
                                .editor
                                .update(cx, crate::editor::select_soft_indent);
                        },
                    ))
                    .capture_action(cx.listener(
                        move |book, action: &gpui_component::input::Enter, window, cx| {
                            if !action.secondary
                                && book.cells[index].editor.update(cx, |e, cx| {
                                    crate::editor::split_before_block(e, window, cx)
                                })
                            {
                                cx.stop_propagation();
                            }
                        },
                    ))
                })
                .child(
                    Editor::new(&cell.editor)
                        .appearance(false)
                        .text_size(typography::editor(cx))
                        .h_full(),
                )
                .when(
                    code && active && self.editing && !self.services.signature.label.is_empty(),
                    |d| {
                        d.child(Workspace::signature_for(
                            cell.editor.clone(),
                            &self.services.signature,
                            true,
                        ))
                    },
                )
                .into_any_element()
        };
        let surface = div()
            .flex_1()
            .min_w_0()
            .rounded_lg()
            .border_1()
            .border_color(if active { colors.blue } else { colors.border })
            .when(!rendered, |d| d.bg(colors.muted))
            .px_2()
            .py_1()
            .child(header)
            .child(body)
            .when(!cell.outputs.is_empty(), |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(colors.border)
                        .py_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(
                                    button(
                                        if cell.collapsed {
                                            "Show Output"
                                        } else {
                                            "Hide Output"
                                        },
                                        Icon::disclosure(!cell.collapsed),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            s.cells[index].collapsed = !s.cells[index].collapsed;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(div().flex_1())
                                .child(button("Clear Output", Icon::Close, cx).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        s.cells[index].clear();
                                        s.modified = true;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .when(!cell.collapsed, |d| {
                            d.child(
                                div()
                                    .id("outputs")
                                    .max_h(font * 22.)
                                    .overflow_scroll()
                                    .children(super::output::Output::render_all(&cell.outputs, cx)),
                            )
                        }),
                )
            })
            .when_some(
                self.prompt.as_ref().filter(|_| running),
                |d, (label, input)| {
                    d.child(
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(label.clone())
                            .child(Input::new(input)),
                    )
                },
            );
        div()
            .id(("cell", id))
            .group("cell")
            .flex()
            .items_start()
            .w_full()
            .pr_3()
            .child(gutter)
            .child(surface)
    }
}

// Each row includes the insertion controls above its cell. Target the
// center of those controls, not the edge of the preceding cell.
fn insertion(
    scroll: &gpui::ScrollHandle,
    count: usize,
    y: gpui::Pixels,
    gap: gpui::Pixels,
) -> Option<(usize, gpui::Pixels)> {
    let y = y - scroll.offset().y;
    for slot in 0..=count {
        let bounds = scroll.bounds_for_item(slot)?;
        if slot == count || y < bounds.center().y + gap / 2. {
            return Some((slot, bounds.top() + gap / 2. + scroll.offset().y));
        }
    }
    None
}

impl Render for Notebook {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.cells.len();
        let gap = typography::interface(cx) * 2.;
        let marker = self.scroll.clone();
        let scroll = self.scroll.clone();
        let list = div()
            .id("notebook-cells")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                let Some(from) = s.cells.iter().position(|c| c.id() == drag.0) else {
                    return;
                };
                let Some((slot, _)) = insertion(&scroll, s.cells.len(), w.mouse_position().y, gap)
                else {
                    return;
                };
                let to = slot - usize::from(slot > from);
                let cell = s.cells.remove(from);
                s.cells.insert(to, cell);
                s.structure_changed(cx);
                s.select(to, false, w, cx);
            }))
            .children((0..count).map(|i| {
                div()
                    .id(("cell-row", i))
                    .child(self.add_bar(i, cx))
                    .child(self.cell(i, cx))
            }))
            .child(self.add_bar(count, cx));
        let commands = div().size_full().flex().flex_col().track_focus(&self.focus);
        let commands = if self.editing || self.prompt.is_some() {
            commands
        } else {
            self.command_actions(commands, cx)
        };
        self.actions(
            div()
                .size_full()
                .pl(Workspace::window_inset(window))
                .text_size(typography::interface(cx)),
            cx,
        )
        .child(
            commands
                .child(self.toolbar(cx))
                .when_some(self.error.clone(), |d, e| {
                    d.child(div().p_2().text_color(cx.theme().red).child(e))
                })
                .child(
                    div().relative().flex_1().min_h_0().child(list).child(
                        gpui::canvas(
                            |_, _, _| (),
                            move |_, _, window, cx| {
                                let bounds = marker.bounds();
                                let pointer = window.mouse_position();
                                if cx.has_active_drag()
                                    && bounds.contains(&pointer)
                                    && let Some((_, y)) = insertion(&marker, count, pointer.y, gap)
                                    && (bounds.top()..=bounds.bottom()).contains(&y)
                                {
                                    window.paint_quad(gpui::fill(
                                        gpui::Bounds::new(
                                            gpui::point(bounds.left(), y - px(1.)),
                                            gpui::size(bounds.size.width, px(2.)),
                                        ),
                                        cx.theme().primary,
                                    ));
                                }
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
                ),
        )
    }
}

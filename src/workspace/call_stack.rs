use super::{Workspace, typography};
use crate::icons::Icon;
use crate::python::{DebugCommand, Pause};
use gpui::{
    Context, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, StyledExt,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DebugTab {
    Variables,
    CallStack,
}

struct FrameLabel {
    name: String,
    location: String,
    color: Hsla,
}

impl FrameLabel {
    fn row(&self, cx: &gpui::App) -> gpui::Div {
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .text_size(typography::secondary(cx))
            .child(Icon::Circle.dot().text_color(self.color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_semibold()
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .max_w(gpui::relative(0.55))
                    .truncate()
                    .child(self.location.clone()),
            )
    }
}

impl Workspace {
    fn select_frame(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.inspector.busy() || self.variables.is_none() || index >= self.stack.frames.len() {
            return;
        }
        if index != self.stack.selected {
            self.inspect(DebugCommand::SelectFrame { index }, cx);
        }
    }

    fn frame_label(&self, index: usize, cx: &gpui::App) -> FrameLabel {
        let frame = &self.stack.frames[index];
        let file = if frame.script {
            self.document
                .path
                .as_deref()
                .unwrap_or(Path::new("untitled.py"))
        } else {
            Path::new(&frame.file)
        };
        let basename = file.file_name().unwrap_or_default().to_string_lossy();
        let color = match index {
            0 if self.stack.exception.is_some() => cx.theme().red,
            0 => cx.theme().yellow,
            _ if index == self.stack.selected => cx.theme().blue,
            _ => cx.theme().muted_foreground.opacity(0.35),
        };
        FrameLabel {
            name: if frame.name.starts_with('<') {
                frame.name.clone()
            } else {
                format!("{}()", frame.name)
            },
            location: format!("{basename}:{}", frame.line),
            color,
        }
    }

    pub(super) fn frame_selector(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.variables.as_ref()?;
        self.stack.frames.get(self.stack.selected)?;
        let current = self.frame_label(self.stack.selected, cx);
        let workspace = cx.weak_entity();
        let trigger = Button::new("frame-selector")
            .ghost()
            .compact()
            .w_full()
            .h(typography::secondary(cx) * 1.5 + px(8.))
            .debug_selector(|| "frame-selector".into())
            .tooltip(format!("{} · {}", current.name, current.location))
            .child(current.row(cx).child(Icon::Down.small()));
        Some(
            div()
                .flex_shrink_0()
                .min_w_0()
                .px_1()
                .child(trigger.dropdown_menu(move |mut menu, _, cx| {
                    menu = menu
                        .scrollable(true)
                        .max_h(px(300.))
                        .min_w(px(240.))
                        .max_w(px(420.));
                    let Some(workspace) = workspace.upgrade() else {
                        return menu;
                    };
                    let state = workspace.read(cx);
                    for index in 0..state.stack.frames.len() {
                        let label = state.frame_label(index, cx);
                        let selected = index == state.stack.selected;
                        let handle = workspace.downgrade();
                        let title = format!("{} · {}", label.name, label.location);
                        menu = menu.item(
                            PopupMenuItem::element(move |_, cx| {
                                label
                                    .row(cx)
                                    .debug_selector(|| format!("frame-option-{index}"))
                                    .child(
                                        Icon::Check
                                            .small()
                                            .when(!selected, |icon| icon.invisible()),
                                    )
                            })
                            .accessibility_label(title)
                            .on_click(move |_, _, cx| {
                                let _ = handle.update(cx, |this, cx| this.select_frame(index, cx));
                            }),
                        );
                    }
                    menu
                })),
        )
    }

    pub(super) fn receive_pause(
        &mut self,
        pause: Pause,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = self.variables.is_none()
            || self.stack.selected != pause.stack.selected
            || self.stack.exception.is_some() != pause.stack.exception.is_some();
        self.stack = pause.stack;
        if moved {
            self.set_execution_line(pause.line, cx);
        }
        self.receive_variables(pause.variables, window, cx);
        self.run_status = match (self.stack.exception.is_some(), pause.line) {
            (true, _) => "Exception".into(),
            (_, Some(line)) => format!("Paused · Ln {line}"),
            _ => "Paused outside script".into(),
        };
    }

    pub(super) fn debugger_pane(&self, cx: &Context<Self>) -> impl IntoElement {
        let tabs = [
            (DebugTab::Variables, "Variables"),
            (DebugTab::CallStack, "Call Stack"),
        ];
        let toolbar = if self.inspector.adding_watch() {
            self.variable_toolbar(cx).into_any_element()
        } else {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .border_b_1()
                .pr(self.edge_inset)
                .border_color(cx.theme().border)
                .when(self.notebook.is_some(), |bar| {
                    bar.child(div().p_2().font_semibold().child("Variables"))
                })
                .children(tabs.into_iter().filter(|_| self.notebook.is_none()).map(
                    |(tab, title)| {
                        let hover = cx.theme().secondary;
                        div()
                            .id(title)
                            .debug_selector(move || title.into())
                            .cursor_pointer()
                            .px_2()
                            .py_2()
                            .border_b_2()
                            .border_color(cx.theme().transparent)
                            .hover(move |style| style.bg(hover))
                            .when(self.debug_tab == tab, |item| {
                                item.border_color(cx.theme().blue).font_semibold()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.debug_tab != tab && !this.inspector.busy() {
                                    this.inspector.reset();
                                    this.debug_tab = tab;
                                    cx.notify();
                                }
                            }))
                            .child(title)
                    },
                ))
                .child(div().flex_1())
                .children(
                    (self.debug_tab == DebugTab::Variables).then(|| self.variable_toolbar(cx)),
                )
                .into_any_element()
        };
        let body = match self.debug_tab {
            DebugTab::Variables => self.variables_pane(cx).into_any_element(),
            DebugTab::CallStack => self.stack_list(cx).into_any_element(),
        };
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(typography::secondary(cx))
            .child(toolbar)
            .child(div().flex_1().min_h_0().pr(self.edge_inset).child(body))
    }

    fn stack_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("stack-list")
            .track_scroll(&self.stack_scroll)
            .size_full()
            .overflow_y_scroll();
        if self.stack.frames.is_empty() {
            return list.child(
                div()
                    .p_2()
                    .text_color(cx.theme().muted_foreground)
                    .child("Waiting for a pause…"),
            );
        }
        if let Some(exception) = &self.stack.exception {
            list = list.child(
                div()
                    .p_2()
                    .text_color(cx.theme().red)
                    .child(exception.to_string()),
            );
        }
        for (index, frame) in self.stack.frames.iter().enumerate() {
            let file = if frame.script {
                self.document
                    .path
                    .as_deref()
                    .unwrap_or(Path::new("untitled.py"))
            } else {
                Path::new(&frame.file)
            };
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let detail = format!("{}:{}\n{}", file.display(), frame.line, frame.source);
            let hover = cx.theme().secondary;
            list = list.child(
                div()
                    .id(("frame", index))
                    .debug_selector(|| format!("frame-{index}"))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .hover(move |style| style.bg(hover))
                    .when(index == self.stack.selected, |row| {
                        row.bg(cx.theme().blue.opacity(0.16))
                    })
                    .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_semibold()
                                    .child(frame.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{name}:{}", frame.line)),
                            ),
                    )
                    .when(!frame.source.is_empty(), |row| {
                        row.child(
                            div()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(frame.source.clone()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select_frame(index, cx))),
            );
        }
        list
    }
}

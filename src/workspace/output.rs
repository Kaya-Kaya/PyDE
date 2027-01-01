use super::Workspace;
use crate::{icons::Icon, python};
use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme,
    input::{InputEvent, InputState, Paste},
    tooltip::Tooltip,
};

impl Workspace {
    pub(super) fn new_stdin_field(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && this.variables.is_none()
                && let Some(sender) = &this.stdin
                && sender
                    .try_send(format!("{}\n", field.read(cx).value()))
                    .is_ok()
            {
                field.update(cx, |field, cx| field.set_value("", window, cx));
            }
        })
        .detach();
        field
    }

    fn paste_stdin(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sender) = &self.stdin else { return };
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if !text.contains(['\n', '\r']) {
            return;
        }
        cx.stop_propagation();
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let (lines, tail) = text.split_at(text.rfind('\n').unwrap() + 1);
        let field = self.stdin_field.read(cx);
        let selection = field.selected_range();
        let value = field.value();
        // Send the complete lines together, even for pastes larger than the queue.
        if sender
            .try_send(format!("{}{lines}", &value[..selection.start]))
            .is_ok()
        {
            let remaining = format!("{tail}{}", &value[selection.end..]);
            self.stdin_field.update(cx, |field, cx| {
                field.set_value(remaining, window, cx);
                field.set_selected_range(tail.len()..tail.len(), cx);
            });
        }
    }

    fn close_stdin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stdin = None;
        if self.stdin_field.focus_handle(cx).is_focused(window) {
            self.editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn toggle_run(&mut self, debug: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_pause(cx);
        self.debug_commands = None;
        if self.run_task.take().is_some() {
            // Dropping the task also drops the kill-on-drop Python child.
            self.run_status = "Stopped".into();
            self.close_stdin(window, cx);
            return;
        }
        self.launch_selected(debug, window, cx);
    }

    pub(super) fn start_run(
        &mut self,
        debug: bool,
        mut config: crate::project::runs::Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let managed = config.shell.is_none() && config.launcher.is_empty();
        if managed
            && let Some(tabs) = self.tabs.as_ref().and_then(|t| t.upgrade())
            && tabs.read(cx).needs_setup()
        {
            tabs.update(cx, |tabs, cx| tabs.setup_environment(window, cx));
            return;
        }
        if config.module.is_some() || config.entry_point.is_some() {
            config.active_file = self.document.path.clone();
        }
        if debug
            && let Some(root) = &self.folder
            && let Ok(state) = crate::project::metadata::workspace(root)
        {
            config.watches = state
                .get("watches")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
        }
        let source =
            if config.module.is_some() || config.entry_point.is_some() || config.shell.is_some() {
                SharedString::default()
            } else {
                self.editor.read(cx).value()
            };
        self.output = SharedString::default();
        let (sender, input) = smol::channel::bounded(32);
        self.stdin = Some(sender);
        self.stdin_field.update(cx, |field, cx| {
            field.set_value("", window, cx);
            if !debug {
                field.focus(window, cx);
            }
        });
        let session = debug.then(|| {
            let (sender, receiver) = smol::channel::bounded(1);
            self.debug_commands = Some(sender);
            python::DebugSession {
                commands: receiver,
                breakpoints: self.breakpoint_lines(cx),
            }
        });
        self.run_status = if debug { "Debugging…" } else { "Running…" }.into();
        let mut environment = self.environment.clone();
        let preparing = managed
            && environment
                .as_ref()
                .is_some_and(|p| p.interpreter().is_none());
        if managed && environment.is_some() {
            self.run_status = "Setting Up…".into();
        }
        self.run_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = async {
                if managed && let Some(project) = &environment {
                    let ready = crate::project::environment::prepare(project).await?;
                    this.update(cx, |w, cx| {
                        w.environment = Some(ready.clone());
                        w.run_status = if debug { "Debugging…" } else { "Running…" }.into();
                        w.refresh_interpreter(cx);
                        cx.notify();
                    })?;
                    environment = Some(ready);
                }
                python::launch(
                    environment.as_ref(),
                    config,
                    &source,
                    input,
                    session,
                    |output, pause| {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.refresh_interpreter(cx);
                            this.output = output.into();
                            if this.variables.is_none() {
                                this.output_scroll.scroll_to_bottom();
                            }
                            if let Some(pause) = pause {
                                this.receive_pause(pause, window, cx);
                            }
                            cx.notify();
                        });
                    },
                )
                .await
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if preparing
                    && this
                        .environment
                        .as_ref()
                        .is_some_and(|p| p.interpreter().is_some())
                    && let Some(tabs) = this.tabs.clone()
                {
                    cx.defer(move |cx| {
                        let _ = tabs.update(cx, |tabs, cx| tabs.reload_environment(cx));
                    });
                }
                this.refresh_interpreter(cx);
                this.close_stdin(window, cx);
                this.run_task = None;
                this.debug_commands = None;
                this.clear_pause(cx);
                match result {
                    Ok(status) => this.run_status = status,
                    Err(error) => {
                        this.run_status = "Failed".into();
                        this.output = format!("{error:#}").into();
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn transcript(&self, cx: &Context<Self>) -> impl IntoElement {
        let line_height = super::typography::interface(cx) * 1.5;
        let output = div()
            .id("python-output")
            .track_scroll(&self.output_scroll)
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .p_3()
            .pr(cx.theme().font_size * 0.75 + self.edge_inset)
            .font_family(cx.theme().mono_font_family.clone())
            .line_height(line_height);
        if self.stdin.is_none() || self.variables.is_some() {
            return output.whitespace_nowrap().child(self.output.clone());
        }

        // Keep completed lines together and let the last line share its
        // remaining width with the editable part of the terminal.
        let (history, prompt) = self
            .output
            .rsplit_once('\n')
            .map_or((None, self.output.as_ref()), |(history, prompt)| {
                (Some(history), prompt)
            });
        output
            .children(history.map(|history| {
                div()
                    .min_h(line_height)
                    .whitespace_nowrap()
                    .child(history.to_owned())
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .child(prompt.to_owned())
                    .child(
                        // Render the editable text directly: the standard Input
                        // frame would stretch this terminal row to form-control height.
                        div()
                            .id("stdin-line")
                            .capture_action(cx.listener(Self::paste_stdin))
                            .flex()
                            .flex_1()
                            .min_w(px(24.))
                            .h(line_height)
                            .aria_label("Python standard input")
                            .child(self.stdin_field.clone()),
                    ),
            )
    }

    pub(super) fn can_run(&self, cx: &gpui::App) -> bool {
        self.run_task.is_some()
            || (!self.welcome && self.document.is_python())
            || self
                .profiles
                .as_ref()
                .and_then(|profiles| profiles.read(cx).current())
                .is_some_and(|p| {
                    p.script.is_some()
                        || p.module.is_some()
                        || p.entry_point.is_some()
                        || p.command.is_some()
                })
    }

    pub(super) fn output_pane(&self, cx: &Context<Self>) -> impl IntoElement {
        let running = self.run_task.is_some();
        let enabled = self.can_run(cx);
        let theme = cx.theme();
        let action =
            |id: &'static str, icon: Icon, label: &'static str, color: gpui::Hsla, debug| {
                div()
                    .id(id)
                    .aria_label(label)
                    .rounded_md()
                    .size(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.background)
                    .bg(color)
                    .when(enabled, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.85))
                            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_run(debug, window, cx)
                            }))
                    })
                    .when(!enabled, |button| {
                        button.opacity(0.5).tooltip(|window, cx| {
                            Tooltip::new("Choose a run configuration or open a Python file")
                                .build(window, cx)
                        })
                    })
                    .child(icon.medium())
            };
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(super::typography::interface(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .pr(cx.theme().font_size * 0.25 + self.edge_inset)
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .child(div().truncate().pl_1().child("Output"))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(super::typography::secondary(cx))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(self.run_status.clone()),
                            ),
                    )
                    .children(
                        self.profiles
                            .as_ref()
                            .filter(|_| !running)
                            .map(|profiles| super::runs::selector(profiles, cx)),
                    )
                    .children((!running).then(|| {
                        action(
                            "debug-python",
                            Icon::Debug,
                            "Debug Python",
                            theme.magenta,
                            true,
                        )
                    }))
                    .children((self.stdin.is_some() && self.variables.is_none()).then(|| {
                        div()
                            .id("stdin-eof")
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_size(super::typography::secondary(cx))
                            .bg(cx.theme().secondary)
                            .child("EOF")
                            .tooltip(|window, cx| {
                                Tooltip::new("Close standard input").build(window, cx)
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_stdin(window, cx)),
                            )
                    }))
                    .children(self.variables.is_some().then(|| self.debug_controls(cx)))
                    .child(if running {
                        action("stop-python", Icon::Stop, "Stop", theme.red, false)
                    } else {
                        action("run-python", Icon::Run, "Run Python", theme.green, false)
                    }),
            )
            .child(self.transcript(cx))
    }

    fn debug_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .children(
                [
                    ("Step", "step\n", Icon::StepInto, "Step into"),
                    ("Next", "next\n", Icon::StepOver, "Step over"),
                    ("Continue", "continue\n", Icon::Continue, "Continue"),
                ]
                .into_iter()
                .filter(|(_, command, ..)| {
                    self.stack.exception.is_none() || *command == "continue\n"
                })
                .map(|(name, command, icon, label)| {
                    div()
                        .id(name)
                        .debug_selector(move || name.into())
                        .cursor_pointer()
                        .rounded_md()
                        .aria_label(label)
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(cx.theme().secondary)
                        .hover(|style| style.opacity(0.8))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this.inspector.busy()
                                && let Some(sender) = &this.debug_commands
                                && sender
                                    .try_send(python::DebugCommand::resume(
                                        command,
                                        this.breakpoint_lines(cx),
                                    ))
                                    .is_ok()
                            {
                                this.clear_pause(cx);
                                this.run_status = "Debugging…".into();
                                if this.stdin.is_some() {
                                    this.stdin_field
                                        .update(cx, |field, cx| field.focus(window, cx));
                                }
                                cx.notify();
                            }
                        }))
                        .child(icon.large())
                }),
            )
    }
}

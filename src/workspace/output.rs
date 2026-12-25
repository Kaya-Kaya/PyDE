use super::Workspace;
use crate::python;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative, rgb,
};
use gpui_component::{ActiveTheme, tooltip::Tooltip};

impl Workspace {
    fn toggle_run(&mut self, debug: bool, cx: &mut Context<Self>) {
        self.paused = false;
        self.debug_commands = None;
        if self.run_task.take().is_some() {
            // Dropping the task also drops the kill-on-drop Python child.
            self.run_status = "Stopped".into();
            cx.notify();
            return;
        }
        let source = self.editor.read(cx).value();
        self.output = SharedString::default();
        let commands = debug.then(|| {
            let (sender, receiver) = smol::channel::bounded(1);
            self.debug_commands = Some(sender);
            receiver
        });
        self.run_status = if debug { "Debugging…" } else { "Running…" }.into();
        self.run_task = Some(cx.spawn(async move |this, cx| {
            let result = python::run(&source, commands, |output, paused| {
                let _ = this.update(cx, |this, cx| {
                    this.output = output.into();
                    this.paused = paused;
                    if paused {
                        this.run_status = "Paused".into();
                        this.output_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                });
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.run_task = None;
                this.debug_commands = None;
                this.paused = false;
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

    pub(super) fn output_pane(&self, cx: &Context<Self>) -> impl IntoElement {
        let running = self.run_task.is_some();
        let action = |id: &'static str, icon: &'static str, label: &'static str, color, debug| {
            div()
                .id(id)
                .aria_label(label)
                .cursor_pointer()
                .rounded_md()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xffffff))
                .bg(rgb(color))
                .hover(|style| style.opacity(0.85))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_run(debug, cx)))
                .child(icon)
        };
        div()
            .w(relative(0.36))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child("Output")
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.run_status.clone()),
                    )
                    .children(
                        (!running)
                            .then(|| action("debug-python", "🐞", "Debug Python", 0x1d4ed8, true)),
                    )
                    .child(if running {
                        action("stop-python", "■", "Stop", 0xb91c1c, false)
                    } else {
                        action("run-python", "▶", "Run Python", 0x15803d, false)
                    }),
            )
            .children(self.paused.then(|| {
                div().flex().flex_wrap().gap_1().p_2().children(
                    [
                        ("Step", "step\n"),
                        ("Next", "next\n"),
                        ("Locals", python::LOCALS),
                        ("Continue", "continue\n"),
                    ]
                    .into_iter()
                    .map(|(name, command)| {
                        div()
                            .id(name)
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .bg(cx.theme().secondary)
                            .hover(|style| style.opacity(0.8))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(sender) = &this.debug_commands
                                    && sender.try_send(command).is_ok()
                                {
                                    this.paused = false;
                                    this.run_status = "Debugging…".into();
                                    cx.notify();
                                }
                            }))
                            .child(name)
                    }),
                )
            }))
            .child(
                div()
                    .id("python-output")
                    .track_scroll(&self.output_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .font_family(cx.theme().mono_font_family.clone())
                    .whitespace_nowrap()
                    .child(self.output.clone()),
            )
            .children(self.problems_pane(cx))
    }
}

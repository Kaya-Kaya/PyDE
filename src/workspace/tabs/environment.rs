use super::{Tabs, typography};
use crate::project::{
    Runtime,
    environment::{self, Detection},
};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    WeakEntity, div, px,
};
use gpui_component::ActiveTheme;

impl Tabs {
    pub(super) fn refresh_setup_files(&self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(root) = &self.project else { return };
        let paths = [
            ".pyde/project.toml",
            ".pyde/workspace.json",
            "pyproject.toml",
            "uv.lock",
        ]
        .map(|name| root.join(name));
        for tab in &self.files {
            let workspace = tab.workspace.read(cx);
            let Some(path) = workspace.document.path.as_ref() else {
                continue;
            };
            if !paths.contains(path) || tab.dirty(cx) {
                continue;
            }
            let Ok(document) = crate::document::Document::open(path) else {
                continue;
            };
            if document.saved == workspace.document.saved {
                continue;
            }
            tab.workspace.update(cx, |w, cx| {
                w.document = document;
                w.editor.update(cx, |editor, cx| {
                    editor.set_value(w.document.saved.to_string(), window, cx);
                });
                cx.notify();
            });
        }
    }

    pub(in crate::workspace) fn reload_environment(&mut self, cx: &mut Context<Self>) {
        let Some(root) = &self.project else { return };
        self.detection = environment::detect(root).unwrap_or_else(|e| Detection {
            needs_choice: true,
            python_project: true,
            notice: Some(format!("Cannot read Python configuration: {e}")),
            ..Default::default()
        });
        self.environment = self.detection.project.clone();
        if let Some(panel) = &self.welcome_panel {
            panel.update(cx, |w, cx| {
                w.environment = self.environment.clone();
                cx.notify();
            });
        }
        for tab in &self.files {
            tab.workspace.update(cx, |w, cx| {
                w.environment = self.environment.clone();
                if w.client.is_some() || (tab.started && w.notebook.is_some()) {
                    w.connect(cx);
                }
                cx.notify();
            });
        }
        cx.notify();
    }
    pub(in crate::workspace) fn needs_setup(&self) -> bool {
        self.detection.needs_choice
    }
    pub(in crate::workspace) fn environment_label(&self) -> String {
        let Some(project) = &self.environment else {
            return self.detection.requirement.as_ref().map_or_else(
                || "Set Up Environment".into(),
                |spec| format!("Python {spec} Required"),
            );
        };
        let mut label = "Python".to_owned();
        if let Some(v) = self
            .detection
            .version
            .as_ref()
            .or(self.detection.pin.as_ref())
        {
            label.push(' ');
            label.push_str(v);
        }
        match &project.runtime {
            Runtime::Uv => label.push_str(" · uv"),
            Runtime::Python(p) if p.starts_with(project.root.join(".venv")) => {
                label.push_str(" · .venv")
            }
            _ => {}
        }
        label
    }
    pub(in crate::workspace) fn environment_button(
        tabs: WeakEntity<Self>,
        label: String,
        cx: &gpui::App,
    ) -> impl IntoElement {
        super::super::status_button("python-environment", cx)
            .child(label)
            .on_click(move |_, window, cx| {
                let _ = tabs.update(cx, |tabs, cx| tabs.setup_environment(window, cx));
            })
    }
    pub(super) fn environment_notice(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let text = self.detection.notice.clone()?;
        let action = if self.detection.manager.as_deref() == Some("uv") {
            "Sync Dependencies…"
        } else {
            "Set Up…"
        };
        Some(
            div()
                .absolute()
                .bottom(px(42.))
                .right_4()
                .w(px(330.))
                .rounded_md()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_md()
                .p_3()
                .text_size(typography::interface(cx))
                .child(text)
                .child(
                    div()
                        .flex()
                        .mt_2()
                        .gap_3()
                        .justify_end()
                        .child(
                            div()
                                .id("dismiss-environment")
                                .cursor_pointer()
                                .child("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.detection.notice = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("setup-environment")
                                .cursor_pointer()
                                .text_color(cx.theme().primary)
                                .child(action)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.setup_environment(window, cx)
                                })),
                        ),
                ),
        )
    }
}

use super::{Save, Workspace};
use gpui::{App, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::ActiveTheme;
use std::path::PathBuf;

impl Workspace {
    pub(super) fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_path {
            return;
        }
        if let Some(path) = self.document.path.clone() {
            self.save_to(path, cx);
            return;
        }
        self.choosing_path = true;
        let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let prompt = cx.prompt_for_new_path(&directory, Some("untitled.py"));
        cx.spawn(async move |this, cx| {
            let result = prompt.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |this, cx| {
                this.choosing_path = false;
                match result {
                    Ok(Some(path)) => this.save_to(path, cx),
                    Ok(None) => (),
                    Err(err) => this.save_error = Some(format!("Save failed: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let first_save = self.document.path.is_none();
        match self.document.save(path, self.editor.read(cx).text()) {
            Ok(()) => {
                self.save_error = None;
                if first_save {
                    self.connect(cx);
                }
            }
            Err(err) => self.save_error = Some(format!("Save failed: {err}")),
        }
        cx.notify();
    }

    pub(super) fn file_status(&self, cx: &App) -> impl IntoElement {
        let name = self
            .document
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        div()
            .flex()
            .gap_2()
            .child(name)
            .children(
                self.document
                    .is_dirty(self.editor.read(cx).text())
                    .then(|| div().text_color(cx.theme().yellow).child("● Unsaved")),
            )
            .children(
                self.save_error
                    .clone()
                    .map(|err| div().text_color(cx.theme().red).child(err)),
            )
    }
}

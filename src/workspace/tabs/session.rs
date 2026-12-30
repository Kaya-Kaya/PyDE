use super::{Document, Tabs};
use crate::project::session::Session;
use gpui::{App, Context, PromptLevel, Window};
use std::path::PathBuf;

impl Tabs {
    pub(in crate::workspace) fn has_pins(&self) -> bool {
        self.pin_count != 0
    }
    pub(in crate::workspace) fn save_pins(&mut self, cx: &App) {
        let Some(session) = &mut self.session else {
            return;
        };
        let paths = self.files[..self.pin_count]
            .iter()
            .filter_map(|tab| tab.workspace.read(cx).document.path.clone())
            .collect();
        if let Err(err) = session.pins(paths) {
            eprintln!("Cannot save pinned tabs: {err}");
        }
    }

    pub(super) fn restore_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.project.clone() else {
            return;
        };
        self.history.opened(&root);
        self.load_profiles(cx);
        self.reload_environment(cx);
        self.session = Session::open(&root)
            .map_err(|e| eprintln!("Cannot load workspace: {e}"))
            .ok();
        if let Some(paths) = self.session.as_ref().map(Session::paths) {
            for path in paths {
                if let Ok(doc) = Document::open(&path) {
                    self.add(doc, window, cx);
                }
            }
            self.pin_count = self.files.len();
        }
    }

    pub(super) fn switch_folder(
        &mut self,
        root: PathBuf,
        entry: Option<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.files.iter().any(|t| t.dirty(cx));
        let running = self
            .files
            .iter()
            .any(|t| t.workspace.read(cx).run_task.is_some());
        if !dirty && !running {
            self.replace_folder(root, entry, window, cx);
            return;
        }
        let buttons = if dirty {
            vec!["Cancel", "Discard", "Save All"]
        } else {
            vec!["Cancel", "Stop and Switch"]
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Switch folders?",
            Some("All tabs will close and running scripts will stop."),
            &buttons,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice @ (1 | 2)) = answer.await else {
                return;
            };
            if choice == 2 {
                let Ok(files) = this.read_with(cx, |tabs, cx| {
                    tabs.files
                        .iter()
                        .filter(|t| t.dirty(cx))
                        .map(|t| t.workspace.clone())
                        .collect::<Vec<_>>()
                }) else {
                    return;
                };
                for file in files {
                    let (path, name) =
                        file.read_with(cx, |w, _| (w.document.path.clone(), w.file_name()));
                    let path = if let Some(path) = path {
                        path
                    } else {
                        let Ok(prompt) = cx.update(|_, cx| {
                            cx.prompt_for_new_path(
                                &std::env::current_dir().unwrap_or_default(),
                                Some(&format!("{name}.py")),
                            )
                        }) else {
                            return;
                        };
                        let Ok(Ok(Some(path))) = prompt.await else {
                            return;
                        };
                        path
                    };
                    let result = file.update(cx, |w, cx| {
                        if w.document.path.is_none()
                            && let Ok(canonical) = path.canonicalize()
                            && this
                                .upgrade()
                                .is_some_and(|tabs| tabs.read(cx).contains_path(&canonical, cx))
                        {
                            anyhow::bail!("File already open");
                        }
                        w.document.save(path, w.editor.read(cx).text())?;
                        w.store_breakpoints(cx);
                        cx.notify();
                        Ok::<_, anyhow::Error>(())
                    });
                    if let Err(err) = result {
                        let _ = cx.update(|window, cx| {
                            let _ = window.prompt(
                                PromptLevel::Critical,
                                "Could not save file",
                                Some(&err.to_string()),
                                &["OK"],
                                cx,
                            );
                        });
                        return;
                    }
                }
            }
            let _ = this.update_in(cx, |tabs, window, cx| {
                if choice == 2 && tabs.files.iter().any(|t| t.dirty(cx)) {
                    return;
                }
                if choice == 2 && tabs.pin_count > 0 {
                    tabs.save_pins(cx);
                }
                tabs.replace_folder(root, entry, window, cx);
            });
        })
        .detach();
    }

    fn replace_folder(
        &mut self,
        root: PathBuf,
        entry: Option<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.clear();
        self.pin_count = 0;
        self.active = 0;
        self.untitled_count = 0;
        self.filter = None;
        self.explorer = None;
        crate::settings::folder(Some(&root), cx);
        self.project = Some(root);
        self.restore_folder(window, cx);
        if let Some(doc) = entry {
            self.open_tabs(vec![doc], window, cx);
        } else if self.files.is_empty() {
            self.focus_empty(window, cx);
        } else {
            self.activate(0, window, cx);
        }
        cx.notify();
    }
}

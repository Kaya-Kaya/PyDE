use super::{Save, Workspace};
use crate::{document::Document, settings::Settings};
use gpui::{App, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::{
    ActiveTheme,
    input::{Rope, RopeExt},
};
use std::{path::PathBuf, time::Duration};

// Map UTF-8 byte boundaries through whitespace and other formatting changes.
fn format_offsets(source: &str, formatted: &str) -> Vec<usize> {
    use similar::{ChangeTag, TextDiff};
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(150))
        .diff_chars(source, formatted);
    let mut offsets = vec![0; source.len() + 1];
    let (mut old, mut new) = (0, 0);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Insert => new += len,
            ChangeTag::Delete => old += len,
            ChangeTag::Equal => {
                offsets[old] = new;
                old += len;
                new += len;
            }
        }
        offsets[old] = new;
    }
    offsets
}

impl Workspace {
    pub(super) fn is_dirty(&self, cx: &App) -> bool {
        self.notebook.as_ref().map_or_else(
            || self.document.is_dirty(self.editor.read(cx).text()),
            |book| book.read(cx).dirty(cx),
        )
    }

    pub(super) fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_path {
            return;
        }
        if let Some(path) = self.document.path.clone() {
            self.save_to(path, window, cx);
            return;
        }
        self.choosing_path = true;
        let directory = self
            .tabs
            .as_ref()
            .and_then(|tabs| tabs.upgrade())
            .and_then(|tabs| tabs.read(cx).project.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!(
            "{}.{}",
            self.file_name().to_lowercase(),
            self.document.untitled_kind.extension()
        );
        let prompt = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let result = prompt.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing_path = false;
                match result {
                    Ok(Some(path)) => {
                        if let Some(tabs) = this.tabs.as_ref().and_then(|tabs| tabs.upgrade())
                            && let Ok(target) = path.canonicalize()
                            && tabs.read(cx).contains_path(&target, cx)
                        {
                            this.save_error =
                                Some("Save failed: file is open in another tab".into());
                        } else {
                            this.save_to(path, window, cx);
                        }
                    }
                    Ok(None) => (),
                    Err(err) => this.save_error = Some(format!("Save failed: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.format_task = None;
        // Commit the requested save even if Ruff is unavailable or the window closes.
        let first_save = self.document.path.is_none();
        let snapshot = self.notebook.as_ref().map_or_else(
            || self.editor.read(cx).text().clone(),
            |book| book.read(cx).snapshot(cx),
        );
        match self.document.save(path.clone(), &snapshot) {
            Ok(()) => {
                self.save_error = None;
                if let Some(book) = &self.notebook {
                    book.update(cx, |book, cx| book.saved(cx));
                }
                if first_save {
                    if let Some(tabs) = &self.tabs {
                        let owner = tabs.clone();
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |tabs, cx| {
                                if tabs.has_pins() {
                                    tabs.save_pins(cx);
                                }
                            });
                        });
                        self.environment = tabs
                            .update(cx, |tabs, _| {
                                tabs.record_save(&self.document);
                                tabs.environment_for(&path)
                            })
                            .ok()
                            .flatten();
                    }
                }
                if self.notebook.is_some() {
                    if first_save {
                        self.connect(cx);
                    }
                    cx.notify();
                    return;
                }
                if first_save {
                    if self.document.is_python() {
                        self.connect(cx);
                    } else {
                        self.disable_python(window, cx);
                    }
                }
                self.store_breakpoints(cx);
                if self.document.is_python()
                    && cx.global::<Settings>().format_on_save
                    && self.editor.read(cx).is_editable()
                {
                    let width = cx.global::<Settings>().tab_size_override;
                    self.format_task = Some(cx.spawn_in(window, async move |this, cx| {
                        let source = snapshot.to_string();
                        let formatted =
                            match crate::language::format_python(&path, &source, width).await {
                                Ok(value) if value != source => value,
                                Ok(_) => return,
                                Err(err) => {
                                    eprintln!("Saved without formatting: {err}");
                                    return;
                                }
                            };
                        let edit = cx
                            .background_executor()
                            .spawn(async move { FormattedSave::new(snapshot, source, formatted) })
                            .await;
                        let _ = this
                            .update_in(cx, |this, window, cx| this.apply_format(edit, window, cx));
                    }));
                }
            }
            Err(err) => self.save_error = Some(format!("Save failed: {err}")),
        }
        cx.notify();
    }

    pub(super) fn apply_format(
        &mut self,
        edit: FormattedSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FormattedSave {
            snapshot,
            formatted,
            offsets,
        } = edit;
        let state = self.editor.read(cx);
        if state.text() != &snapshot
            || !state.is_editable()
            || !cx.global::<Settings>().format_on_save
        {
            return;
        }
        let Some(path) = self.document.path.clone() else {
            return;
        };
        let Ok(disk) = Document::open(&path) else {
            return;
        };
        if disk.saved != snapshot {
            return;
        }
        let mut selections = state.selections();
        for (range, _) in &mut selections {
            *range = offsets[range.start]..offsets[range.end];
        }
        let scroll = state.scroll_offset();
        let new_text = Rope::from(formatted.as_str());
        let lines = self
            .breakpoints
            .get_ranges(cx)
            .into_iter()
            .filter(|r| !r.is_empty())
            .map(|r| new_text.offset_to_point(offsets[r.start]).row + 1)
            .collect::<Vec<_>>();
        if let Err(err) = self.document.save(path, &new_text) {
            self.save_error = Some(format!("Saved without formatting: {err}"));
            cx.notify();
            return;
        }
        self.editor.update(cx, |e, cx| {
            e.replace_all(formatted, window, cx);
            e.set_selections(selections, cx);
            e.set_scroll_offset(scroll, cx);
        });
        self.restore_breakpoints(lines, cx);
        self.store_breakpoints(cx);
        cx.notify();
    }

    pub(super) fn file_icon(&self, cx: &App) -> gpui::Div {
        use crate::{document::FileKind, icons::Icon};
        if let Some(terminal) = &self.terminal {
            return terminal.read(cx).icon.normal().text_color(cx.theme().green);
        }
        if self.welcome {
            return Icon::NewTab.normal();
        }
        if self.document.path.is_none() {
            match self.document.untitled_kind {
                FileKind::Markdown => return Icon::Markdown.normal().text_color(cx.theme().blue),
                FileKind::Notebook => return Icon::Notebook.normal().text_color(cx.theme().yellow),
                FileKind::Python => (),
            }
        }
        Icon::for_file(self.document.path.as_deref(), cx)
    }

    pub(super) fn file_name(&self) -> String {
        self.document
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| match self.untitled_number {
                1 => "Untitled".into(),
                n => format!("Untitled {n}"),
            })
    }

    pub(super) fn file_status(&self, cx: &App) -> impl IntoElement {
        let name = match (
            &self.document.path,
            self.tabs.as_ref().and_then(|tabs| tabs.upgrade()),
        ) {
            (Some(path), Some(tabs)) => tabs.read(cx).status_path(path),
            _ => self.file_name(),
        };
        div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap_2()
            .child(self.file_icon(cx))
            .child(div().min_w_0().truncate().child(name))
            .children(self.is_dirty(cx).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(cx.theme().yellow)
                    .child(crate::icons::Icon::Circle.dot())
                    .child("Unsaved")
            }))
            .children(
                self.save_error
                    .clone()
                    .map(|err| div().text_color(cx.theme().red).child(err)),
            )
    }
}

pub(super) struct FormattedSave {
    snapshot: Rope,
    formatted: String,
    offsets: Vec<usize>,
}

impl FormattedSave {
    pub(super) fn new(snapshot: Rope, source: String, formatted: String) -> Self {
        let offsets = format_offsets(&source, &formatted);
        Self {
            snapshot,
            formatted,
            offsets,
        }
    }
}

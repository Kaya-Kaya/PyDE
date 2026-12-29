//! Empty-window actions and recent documents. A project is a directory on disk.
use super::{NewTab, OpenFiles, Tabs, typography};
use crate::{document::Document, icons::Icon};
use gpui::{
    App, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, PromptLevel,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, StyledExt, tooltip::Tooltip};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct History {
    files: Vec<PathBuf>,
    projects: Vec<PathBuf>,
    #[serde(skip)]
    storage: Option<PathBuf>,
}

impl History {
    pub(super) fn load() -> Self {
        let storage = dirs::config_dir().map(|dir| dir.join("pyde/recents.json"));
        let mut history: Self = storage
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        history.storage = storage;
        history
    }

    fn remember(list: &mut Vec<PathBuf>, path: &Path) {
        list.retain(|p| p != path);
        list.insert(0, path.to_owned());
        list.truncate(10);
    }

    pub(super) fn files(&mut self, documents: &[Document]) {
        let mut changed = false;
        for path in documents.iter().rev().filter_map(|doc| doc.path.as_deref()) {
            Self::remember(&mut self.files, path);
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.storage else {
            return;
        };
        let write = || -> anyhow::Result<()> {
            let parent = path.parent().unwrap();
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer_pretty(&mut file, self)?;
            writeln!(file)?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(err) = write() {
            eprintln!("Cannot save recent items: {err}");
        }
    }
}

#[test]
fn recents_keep_files_and_projects_separate() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let main = project.join("main.py");
    fs::write(&main, "print(42)")?;
    let doc = Document::open(&main)?;
    let storage = dir.path().join("recents.json");
    let mut history = History {
        storage: Some(storage.clone()),
        ..History::default()
    };
    History::remember(&mut history.projects, &project);
    history.files(std::slice::from_ref(&doc));
    history.files(&[doc]);
    let saved: History = serde_json::from_slice(&fs::read(storage)?)?;
    assert_eq!(saved.files, [main.canonicalize()?]);
    assert_eq!(saved.projects, [project]);
    Ok(())
}

impl Tabs {
    pub(in crate::workspace) fn record_save(&mut self, document: &Document) {
        self.history.files(std::slice::from_ref(document));
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = prompt
                .await
                .map_err(anyhow::Error::from)
                .flatten()
                .map(|paths| paths.and_then(|mut paths| paths.pop()));
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Some(path)) => this.open_project(path, window, cx),
                Ok(None) => (),
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    fn welcome_error(err: anyhow::Error, window: &mut Window, cx: &mut App) {
        let _ = window.prompt(
            PromptLevel::Critical,
            "Could not open item",
            Some(&format!("{err:#}")),
            &["OK"],
            cx,
        );
    }

    pub(super) fn created_project(
        &mut self,
        project: crate::project::Project,
        doc: Document,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project = Some(project.root.clone());
        History::remember(&mut self.history.projects, &project.root);
        if let Err(err) = self.projects.remember(project) {
            let _ = window.prompt(
                PromptLevel::Warning,
                "Could not save interpreter settings",
                Some(&err.to_string()),
                &["OK"],
                cx,
            );
        }
        self.open_tabs(vec![doc], window, cx);
    }

    fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let path = path.canonicalize()?;
                    fs::read_dir(&path)?;
                    Ok::<_, anyhow::Error>(path)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(path) => {
                    History::remember(&mut this.history.projects, &path);
                    this.project = Some(path);
                    this.history.save();
                    this.toggle_explorer(window, cx);
                }
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    fn recent_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Document::open(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(doc) => this.open_tabs(vec![doc], window, cx),
                Err(err) => Self::welcome_error(err, window, cx),
            });
        })
        .detach();
    }

    fn recent_list(&self, projects: bool, cx: &Context<Self>) -> impl IntoElement {
        let (title, items, empty) = if projects {
            (
                "Recent Projects",
                &self.history.projects,
                "No recent projects",
            )
        } else {
            ("Recent Files", &self.history.files, "No recent files")
        };
        let colors = cx.theme();
        let hover = colors.accent;
        div()
            .id(title)
            .min_w_0()
            .w_full()
            .child(div().px_2().pb_2().font_semibold().child(title))
            .when(items.is_empty(), |list| {
                list.child(
                    div()
                        .p_2()
                        .text_size(typography::secondary(cx))
                        .text_color(colors.muted_foreground)
                        .child(empty),
                )
            })
            .children(items.iter().enumerate().map(|(index, path)| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let parent = path.parent().unwrap_or(path).display().to_string();
                let full = path.display().to_string();
                let icon = if projects {
                    Icon::Folder.at(14.).text_color(colors.primary)
                } else {
                    Icon::for_file(Some(path), cx)
                };
                let path = path.clone();
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |r| r.bg(hover))
                    .aria_label(full.clone())
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(name))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(typography::secondary(cx))
                                    .text_color(colors.muted_foreground)
                                    .child(parent),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if projects {
                            this.open_project(path.clone(), window, cx);
                        } else {
                            this.recent_file(path.clone(), window, cx);
                        }
                    }))
            }))
    }

    pub(super) fn welcome(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let sidebar = self.reserved_width(window, cx);
        let font = typography::interface(cx);
        let room = window.viewport_size().width - sidebar;
        let colors = cx.theme();
        let hover = colors.accent;
        let actions = div()
            .grid()
            .grid_cols(if room > font * 42. {
                4
            } else if room > font * 22. {
                2
            } else {
                1
            })
            .gap_2()
            .children(
                [
                    ("Open File", Icon::OpenFolder),
                    ("Open Folder", Icon::Folder),
                    ("New File", Icon::Plus),
                    ("New Project", Icon::Code),
                ]
                .into_iter()
                .map(|(label, icon)| {
                    div()
                        .id(label)
                        .debug_selector(move || label.into())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .py_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.muted)
                        .hover(move |b| b.bg(hover))
                        .child(icon.at(15.).text_color(colors.primary))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| match label {
                            "Open File" => this.open(&OpenFiles, window, cx),
                            "New File" => this.new_tab(&NewTab, window, cx),
                            "New Project" => this.new_project(window, cx),
                            _ => this.choose_folder(window, cx),
                        }))
                }),
            );
        let lists = div()
            .grid()
            .grid_cols(if room > font * 32. { 2 } else { 1 })
            .gap_4()
            .mt_6()
            .child(self.recent_list(false, cx))
            .child(self.recent_list(true, cx));
        div()
            .id("empty-workspace")
            .debug_selector(|| "empty-workspace".into())
            .flex_1()
            .min_h_0()
            .ml(sidebar)
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .justify_center()
                    .px_4()
                    .pt((window.viewport_size().height * 0.15).min(font * 10.))
                    .pb_4()
                    .child(div().w_full().max_w(font * 48.).child(actions).child(lists)),
            )
    }
}

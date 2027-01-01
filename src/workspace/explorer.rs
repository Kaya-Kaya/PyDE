//! Floating, two-column browser. Directory reads and bounded previews run off the UI thread.
use super::{Tabs, typography};
use crate::{document::Document, icons::Icon};
use gpui::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, div,
    prelude::FluentBuilder, px, uniform_list,
};
use gpui_component::{ActiveTheme, StyledExt, ThemeStyled, tooltip::Tooltip};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) fn button(tabs: WeakEntity<Tabs>, cx: &App) -> impl IntoElement {
    super::status_button("explorer-toggle", cx)
        .debug_selector(|| "explorer-toggle".into())
        .aria_label("File explorer")
        .tooltip(|window, cx| Tooltip::new("File explorer").build(window, cx))
        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            let _ = tabs.update(cx, |tabs, cx| tabs.toggle_explorer(window, cx));
        })
        .child(Icon::FileExplorer.large())
}

struct Entry {
    path: PathBuf,
    name: SharedString,
    folder: bool,
}

fn entries(path: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        let path = item.path();
        let folder = path.is_dir();
        entries.push(Entry {
            path,
            name: item.file_name().to_string_lossy().into_owned().into(),
            folder,
        });
    }
    entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    Ok(entries)
}

#[derive(Default)]
pub(super) struct Preview {
    text: SharedString,
    python: Option<gpui_component::highlighter::SyntaxHighlighter>,
    matched: Option<std::ops::Range<usize>>,
}

#[derive(Clone, PartialEq)]
pub(super) struct PreviewMatch {
    pub row: usize,
    pub bytes: std::ops::Range<usize>,
}

const PREVIEW_CONTEXT: usize = 4;

impl Preview {
    fn plain(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            python: None,
            matched: None,
        }
    }

    pub(super) fn load(path: &Path) -> Self {
        Self::at_line(path, None)
    }

    pub(super) fn at_line(path: &Path, hit: Option<&PreviewMatch>) -> Self {
        let text = match preview(path, hit.map(|h| h.row)) {
            Ok(text) if text.is_empty() => return Self::plain("Empty file"),
            Ok(text) => text,
            Err(err) => return Self::plain(err.to_string()),
        };
        let python = Document::is_python_path(path).then(|| {
            let mut syntax = gpui_component::highlighter::SyntaxHighlighter::new("python");
            syntax.update(
                None,
                &gpui_component::input::Rope::from(text.as_str()),
                None,
            );
            syntax
        });
        let matched = hit.and_then(|hit| {
            let mut lines = text.split_inclusive('\n');
            let start: usize = lines
                .by_ref()
                .take(hit.row.min(PREVIEW_CONTEXT))
                .map(str::len)
                .sum();
            lines.next()?.get(hit.bytes.clone())?;
            Some(start + hit.bytes.start..start + hit.bytes.end)
        });
        Self {
            text: text.into(),
            python,
            matched,
        }
    }

    pub(super) fn match_range(&self) -> Option<std::ops::Range<usize>> {
        self.matched.clone()
    }

    pub(super) fn content(&self, cx: &App) -> gpui::StyledText {
        let text = gpui::StyledText::new(self.text.clone());
        let styles = self
            .python
            .as_ref()
            .map(|syntax| syntax.styles(&(0..self.text.len()), &*cx.theme().highlight_theme))
            .unwrap_or_default();
        if let Some(range) = &self.matched {
            let mark = gpui::HighlightStyle {
                background_color: Some(cx.theme().blue.opacity(0.35)),
                ..Default::default()
            };
            text.with_highlights(gpui::combine_highlights(styles, [(range.clone(), mark)]))
        } else {
            text.with_highlights(styles)
        }
    }
}

fn preview(path: &Path, row: Option<usize>) -> anyhow::Result<String> {
    use std::io::{BufRead, BufReader};
    const LIMIT: usize = 64 * 1024;
    anyhow::ensure!(path.is_file(), "Not a regular file");
    let mut bytes = Vec::new();
    let mut file = BufReader::new(fs::File::open(path)?);
    for _ in 0..row.unwrap_or(0).saturating_sub(PREVIEW_CONTEXT) {
        if file.skip_until(b'\n')? == 0 {
            break;
        }
    }
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    anyhow::ensure!(!bytes.contains(&0), "Binary file — no text preview");
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(err) if truncated && err.error_len().is_none() => {
            std::str::from_utf8(&bytes[..err.valid_up_to()])?
        }
        Err(_) => anyhow::bail!("No UTF-8 text preview available"),
    };
    let mut body = text.replace("\r\n", "\n");
    if truncated {
        body.push_str("\n… Preview limited to 64 KiB");
    }
    Ok(body)
}

struct Column {
    path: PathBuf,
    entries: io::Result<Vec<Entry>>,
    scroll: gpui::UniformListScrollHandle,
}

impl Column {
    fn new(path: PathBuf, entries: io::Result<Vec<Entry>>, selected: Option<&Path>) -> Self {
        let scroll = gpui::UniformListScrollHandle::default();
        if let Ok(rows) = &entries
            && let Some(i) = rows.iter().position(|e| Some(e.path.as_path()) == selected)
        {
            scroll.scroll_to_item(i, gpui::ScrollStrategy::Nearest);
        }
        Self {
            path,
            entries,
            scroll,
        }
    }
}

pub(super) struct Explorer {
    tabs: WeakEntity<Tabs>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    columns: Vec<Column>,
    selected: Option<PathBuf>,
    preview: Preview,
    preview_scroll: ScrollHandle,
    task: Task<()>,
}

impl Explorer {
    pub(super) fn new(
        directory: PathBuf,
        tabs: WeakEntity<Tabs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let previous = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut explorer = Self {
            tabs,
            focus,
            previous,
            columns: vec![],
            selected: None,
            preview: Preview::default(),
            preview_scroll: ScrollHandle::new(),
            task: Task::ready(()),
        };
        explorer.navigate(directory, cx);
        explorer
    }

    fn navigate(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        self.selected = None;
        self.preview = Preview::default();
        self.task = cx.spawn(async move |this, cx| {
            let (parent, children) = cx
                .background_executor()
                .spawn(async move {
                    let parent = directory.parent().map(|p| (p.to_owned(), entries(p)));
                    let children = entries(&directory);
                    (parent, (directory, children))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.columns.clear();
                let (path, entries) = children;
                if let Some((parent, rows)) = parent {
                    this.columns.push(Column::new(parent, rows, Some(&path)));
                }
                this.columns.push(Column::new(path, entries, None));
                cx.notify();
            });
        });
        cx.notify();
    }

    fn select(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&path) {
            return;
        }
        self.selected = Some(path.clone());
        self.preview_scroll = ScrollHandle::new();
        self.preview = Preview::plain("Loading…");
        self.task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Preview::load(&path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.preview = result;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let page = self
            .tabs
            .upgrade()
            .and_then(|tabs| tabs.read(cx).active_page(cx));
        self.task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Document::open(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(doc) => {
                    let _ = this.tabs.update(cx, |tabs, cx| {
                        tabs.open_from_page(page, vec![doc], window, cx)
                    });
                }
                Err(err) => {
                    this.preview = Preview::plain(format!("Cannot open file: {err}"));
                    cx.notify();
                }
            });
        });
    }

    pub(super) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(previous) = &self.previous {
            previous.focus(window, cx);
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.tabs.update(cx, |tabs, cx| {
            self.restore_focus(window, cx);
            tabs.explorer = None;
            cx.notify();
        });
    }

    fn column(&self, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let column = &self.columns[index];
        let path = column.path.clone();
        let colors = cx.theme();
        let hover = colors.accent;
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .when(index > 0 && self.selected.is_none(), |d| {
                d.border_l_1().border_color(colors.border)
            })
            .child(
                div()
                    .id(("directory", index))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .font_semibold()
                    .text_size(typography::secondary(cx))
                    .truncate()
                    .bg(colors.muted)
                    .child(
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(path.clone(), cx))),
            );
        let count = match &column.entries {
            Ok(entries) if !entries.is_empty() => entries.len(),
            result => {
                return body.child(
                    div().p_2().text_color(colors.muted_foreground).child(
                        result
                            .as_ref()
                            .err()
                            .map(|e| e.to_string())
                            .unwrap_or_else(|| "Empty folder".into()),
                    ),
                );
            }
        };
        let handle = cx.weak_entity();
        body.child(
            uniform_list(("explorer-column", index), count, move |range, _, cx| {
                let Some(entity) = handle.upgrade() else {
                    return vec![];
                };
                let this = entity.read(cx);
                let colors = cx.theme();
                range
                    .filter_map(|i| {
                        let entry = this.columns.get(index)?.entries.as_ref().ok()?.get(i)?;
                        let path = entry.path.clone();
                        let folder = entry.folder;
                        let selected = match &this.selected {
                            Some(file) => file == &path,
                            None => this.columns.get(index + 1).is_some_and(|c| c.path == path),
                        };
                        let handle = handle.clone();
                        Some(
                            div()
                                .id(i)
                                .debug_selector(|| format!("explorer-{index}-{}", entry.name))
                                .w_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .h(typography::interface(cx) * 2.)
                                .hover(move |s| s.bg(hover))
                                .when(selected, |r| {
                                    r.bg(colors.accent).text_color(colors.accent_foreground)
                                })
                                .child(if folder {
                                    Icon::Folder.compact().text_color(colors.primary)
                                } else {
                                    Icon::for_file(Some(&path), cx)
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(entry.name.clone()),
                                )
                                .when(folder, |r| {
                                    r.child(Icon::Right.small().text_color(colors.muted_foreground))
                                })
                                .on_click(move |event, window, cx| {
                                    let _ = handle.update(cx, |this, cx| {
                                        if folder {
                                            this.navigate(path.clone(), cx);
                                        } else {
                                            this.select(path.clone(), window, cx);
                                            if event.click_count() == 2 {
                                                this.open(window, cx);
                                            }
                                        }
                                    });
                                }),
                        )
                    })
                    .collect()
            })
            .track_scroll(&column.scroll)
            .flex_1()
            .min_h_0()
            .w_full(),
        )
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme();
        let size = window.viewport_size();
        let font = typography::interface(cx);
        let bottom = font * 1.5 + px(10.);
        let current = self
            .selected
            .as_deref()
            .and_then(Path::parent)
            .and_then(|path| self.columns.iter().position(|c| c.path == path));
        let directory = current
            .map(|i| &self.columns[i])
            .or_else(|| self.columns.last());
        let parent = directory.and_then(|c| c.path.parent()).map(Path::to_owned);
        let can_go_back = current.is_some() || parent.is_some();
        let title = directory
            .map(|c| c.path.display().to_string())
            .unwrap_or_else(|| "Loading…".into());
        div()
            .id("file-explorer")
            .debug_selector(|| "file-explorer".into())
            .absolute()
            .bottom(bottom)
            .left(px(8.))
            .w((size.width - px(16.)).min(font * 46.))
            .h((size.height - bottom - px(44.)).min(font * 34.))
            .track_focus(&self.focus)
            .occlude()
            .popover_style(cx)
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_size(font)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.close(window, cx),
                    "enter" => this.open(window, cx),
                    _ => return,
                }
            }))
            .on_mouse_down_out(cx.listener(
                move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.position.y < window.viewport_size().height - font * 1.5 - px(3.)
                        || event.position.x > window.rem_size() * 2. + px(1.)
                    {
                        this.close(window, cx);
                    }
                },
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        div()
                            .id("explorer-up")
                            .debug_selector(|| "explorer-up".into())
                            .aria_label(if current.is_some() {
                                "Back to folders"
                            } else {
                                "Parent folder"
                            })
                            .child(Icon::PreviousMatch.medium())
                            .when(!can_go_back, |d| d.opacity(0.4))
                            .when(can_go_back, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.selected.take().is_some() {
                                            this.task = Task::ready(());
                                            this.preview = Preview::default();
                                            cx.notify();
                                        } else if let Some(path) = &parent {
                                            this.navigate(path.clone(), cx);
                                        }
                                    }))
                            }),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        div()
                            .id("explorer-close")
                            .aria_label("Close file explorer")
                            .cursor_pointer()
                            .child(Icon::Close.compact())
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(
                        (0..self.columns.len())
                            .filter(|&i| current.is_none_or(|active| active == i))
                            .map(|i| self.column(i, cx)),
                    )
                    .children(self.selected.as_ref().map(|file| {
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .border_l_1()
                            .border_color(colors.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .bg(colors.muted)
                                    .text_size(typography::secondary(cx))
                                    .child(Icon::for_file(Some(file), cx))
                                    .child(
                                        div().flex_1().min_w_0().truncate().font_semibold().child(
                                            file.file_name()
                                                .unwrap_or_default()
                                                .to_string_lossy()
                                                .into_owned(),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .id("explorer-open")
                                            .cursor_pointer()
                                            .text_color(colors.primary)
                                            .child("Open")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open(window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("file-preview")
                                    .debug_selector(|| "file-preview".into())
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_scroll()
                                    .track_scroll(&self.preview_scroll)
                                    .p_2()
                                    .on_click(cx.listener(
                                        |this, event: &gpui::ClickEvent, window, cx| {
                                            // The first click moves the file list to the left.
                                            if event.click_count() == 2 {
                                                this.open(window, cx);
                                            }
                                        },
                                    ))
                                    .font_family(colors.mono_font_family.clone())
                                    .text_size(typography::editor(cx))
                                    .whitespace_nowrap()
                                    .child(self.preview.content(cx)),
                            )
                    })),
            )
    }
}

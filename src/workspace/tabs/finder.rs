use super::{Tabs, Workspace, palette::Command, typography};
use crate::workspace::explorer::Preview;
use crate::{icons::Icon, workspace::FuzzyFind};
use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollStrategy, StatefulInteractiveElement, Styled, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::FluentBuilder, px, uniform_list,
};
use gpui_component::{
    ActiveTheme, ThemeStyled,
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
use nucleo::{
    Config, Matcher, Nucleo,
    pattern::{CaseMatching, Normalization},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

const MOTION: Duration = Duration::from_millis(140);

fn files(root: &Path) -> impl Iterator<Item = PathBuf> {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|entry| {
            entry.depth() == 0
                || !matches!(
                    entry.file_name().to_str(),
                    Some(".git" | ".jj" | ".venv" | "__pycache__")
                )
        })
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|ty| ty.is_file()))
        .map(|entry| entry.into_path())
}

enum Source {
    Files(PathBuf),
    Actions(Vec<Command>),
}

impl Source {
    fn label(&self) -> &'static str {
        match self {
            Self::Files(_) => "Search Files",
            Self::Actions(_) => "Action Palette",
        }
    }
}

enum Entry {
    File(PathBuf),
    Action(usize),
}

pub(super) struct Finder {
    tabs: WeakEntity<Tabs>,
    source: Source,
    previous: Option<gpui::FocusHandle>,
    input: Entity<InputState>,
    query: String,
    search: Nucleo<Entry>,
    highlights: Matcher,
    selected: usize,
    preview_path: Option<PathBuf>,
    preview: Preview,
    preview_scroll: gpui::ScrollHandle,
    preview_task: gpui::Task<()>,
    scroll: UniformListScrollHandle,
    motion: Instant,
    closing: bool,
    pending: bool,
    confirm: bool,
    _scan: Arc<()>,
}

impl Tabs {
    pub(in crate::workspace) fn finder_button(
        tabs: WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, icon: Icon, palette: bool| {
            let tabs = tabs.clone();
            super::super::status_button(id, cx)
                .debug_selector(move || id.into())
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .on_click(move |_, window, cx| {
                    let _ = tabs.update(cx, |tabs, cx| {
                        if palette {
                            tabs.toggle_palette(&crate::workspace::ActionPalette, window, cx)
                        } else {
                            tabs.toggle_finder(&FuzzyFind, window, cx)
                        }
                    });
                })
                .child(icon.large())
        };
        div()
            .flex()
            .gap_1()
            .items_center()
            .child(button("fuzzy-find", "Search Files", Icon::FileFind, false))
            .child(button(
                "action-palette",
                "Action Palette",
                Icon::ActionPalette,
                true,
            ))
    }

    pub(super) fn toggle_palette(
        &mut self,
        _: &crate::workspace::ActionPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_finder(None, window, cx);
    }

    pub(super) fn toggle_finder(
        &mut self,
        _: &FuzzyFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self
            .project
            .clone()
            .or_else(|| {
                self.files
                    .get(self.active)?
                    .workspace
                    .read(cx)
                    .document
                    .path
                    .as_deref()?
                    .parent()
                    .map(Path::to_owned)
            })
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };
        self.show_finder(Some(root), window, cx);
    }

    fn show_finder(&mut self, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(finder) = &self.finder
            && !finder.read(cx).closing
        {
            let same = matches!(finder.read(cx).source, Source::Files(_)) == root.is_some();
            finder.update(cx, |finder, cx| finder.close(window, cx));
            if same {
                return;
            }
            self.focus_active(window, cx);
        }
        self.explorer = None;
        self.show(false, window, cx);
        let source = match root {
            Some(root) => Source::Files(root),
            None => Source::Actions(self.commands(window, cx)),
        };
        let tabs = cx.weak_entity();
        self.finder = Some(cx.new(|cx| Finder::new(source, tabs, window, cx)));
        cx.notify();
    }
}

impl Finder {
    fn new(
        source: Source,
        tabs: WeakEntity<Tabs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let previous = window.focused(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(source.label()));
        input.focus_handle(cx).focus(window, cx);
        // Coalesce worker notifications instead of scheduling a redraw per file.
        let (wake, updates) = smol::channel::bounded(1);
        let config = match source {
            Source::Files(_) => Config::DEFAULT.match_paths(),
            Source::Actions(_) => Config::DEFAULT,
        };
        let search = Nucleo::new(
            config.clone(),
            Arc::new(move || {
                let _ = wake.try_send(());
            }),
            Some(2),
            1,
        );
        let injector = search.injector();
        let alive = Arc::new(());
        match &source {
            Source::Actions(commands) => {
                for (i, command) in commands.iter().enumerate() {
                    injector.push(Entry::Action(i), |_, cols| {
                        cols[0] = command.label.as_str().into()
                    });
                }
            }
            Source::Files(directory) => {
                let directory = directory.clone();
                let cancelled = Arc::downgrade(&alive);
                cx.background_executor()
                    .spawn(async move {
                        for path in files(&directory) {
                            if cancelled.upgrade().is_none() {
                                break;
                            }
                            injector.push(Entry::File(path), |entry, cols| {
                                let Entry::File(path) = entry else {
                                    unreachable!()
                                };
                                cols[0] = path
                                    .strip_prefix(&directory)
                                    .unwrap_or(path)
                                    .to_string_lossy()
                                    .as_ref()
                                    .into();
                            });
                        }
                    })
                    .detach();
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            while updates.recv().await.is_ok() {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if this
                    .update_in(cx, |finder, window, cx| finder.tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    this.search.pattern.reparse(
                        0,
                        &query,
                        CaseMatching::Smart,
                        Normalization::Smart,
                        query.starts_with(&this.query),
                    );
                    this.query = query;
                    this.selected = 0;
                    this.pending = true;
                    this.confirm = false;
                    this.tick(window, cx);
                }
                InputEvent::Blur => this.close(window, cx),
                _ => (),
            },
        )
        .detach();
        Self {
            tabs,
            source,
            previous,
            input,
            query: String::new(),
            search,
            highlights: Matcher::new(config),
            selected: 0,
            preview_path: None,
            preview: Default::default(),
            preview_scroll: gpui::ScrollHandle::new(),
            preview_task: gpui::Task::ready(()),
            scroll: UniformListScrollHandle::new(),
            motion: Instant::now(),
            closing: false,
            pending: false,
            confirm: false,
            _scan: alive,
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let status = self.search.tick(0);
        if status.changed && (!self.pending || !status.running) {
            self.pending = false;
            self.select(self.selected, cx);
            if self.confirm {
                self.open(self.selected, window, cx);
            }
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = self.search.snapshot().matched_item_count() as usize;
        self.selected = index.min(count.saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        let path = self
            .search
            .snapshot()
            .get_matched_item(self.selected as u32)
            .and_then(|item| match item.data {
                Entry::File(path) => Some(path),
                Entry::Action(_) => None,
            });
        if path == self.preview_path.as_ref() {
            return;
        }
        self.preview_path = path.cloned();
        self.preview = Default::default();
        self.preview_scroll = gpui::ScrollHandle::new();
        self.preview_task = gpui::Task::ready(());
        let Some(path) = self.preview_path.clone() else {
            return;
        };
        self.preview_task = cx.spawn(async move |this, cx| {
            let (path, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = Preview::load(&path);
                    (path, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.preview_path.as_ref() == Some(&path) {
                    this.preview = result;
                    cx.notify();
                }
            });
        });
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if self.pending {
            self.confirm = true;
            return;
        }
        let Some(item) = self.search.snapshot().get_matched_item(index as u32) else {
            return;
        };
        match (&self.source, item.data) {
            (Source::Actions(commands), Entry::Action(i)) => {
                let action = commands[*i].action.clone();
                let tabs = self.tabs.clone();
                let previous = self.previous.clone();
                self.close(window, cx);
                window.defer(cx, move |window, cx| {
                    let _ = tabs.update(cx, |tabs, cx| {
                        if !tabs.is_foreground(cx) {
                            return;
                        }
                        if let Some(focus) = previous {
                            focus.focus(window, cx);
                        }
                        tabs.execute(action, window, cx);
                    });
                });
            }
            (_, Entry::File(path)) => {
                let path = path.clone();
                self.close(window, cx);
                let _ = self
                    .tabs
                    .update(cx, |tabs, cx| tabs.open_file_path(path, window, cx));
            }
            _ => unreachable!(),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.motion = Instant::now();
        let tabs = self.tabs.clone();
        let id = cx.entity_id();
        let focus = self.input.focus_handle(cx);
        window.defer(cx, move |window, cx| {
            let _ = tabs.update(cx, |tabs, cx| {
                if focus.is_focused(window) && tabs.is_foreground(cx) {
                    tabs.focus_active(window, cx);
                }
            });
        });
        let tabs = self.tabs.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(MOTION).await;
            let _ = tabs.update(cx, |tabs, cx| {
                if tabs
                    .finder
                    .as_ref()
                    .is_some_and(|finder| finder.entity_id() == id)
                {
                    tabs.finder = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn row(&mut self, index: usize, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let snapshot = self.search.snapshot();
        let item = snapshot.get_matched_item(index as u32)?;
        let (label, icon, shortcut) = match (&self.source, item.data) {
            (Source::Files(root), Entry::File(path)) => (
                path.strip_prefix(root).ok()?.to_string_lossy().into_owned(),
                Some(Icon::for_file(Some(path), cx)),
                None,
            ),
            (Source::Actions(commands), Entry::Action(i)) => (
                commands[*i].label.clone(),
                None,
                Some(commands[*i].shortcut.clone()),
            ),
            _ => return None,
        };
        let colors = cx.theme();
        let mut indices = Vec::new();
        snapshot.pattern().column_pattern(0).indices(
            item.matcher_columns[0].slice(..),
            &mut self.highlights,
            &mut indices,
        );
        indices.sort_unstable();
        let marks = label
            .grapheme_indices(true)
            .enumerate()
            .filter_map(|(i, (start, g))| {
                indices.binary_search(&(i as u32)).ok()?;
                Some((
                    start..start + g.len(),
                    gpui::HighlightStyle {
                        color: Some(colors.blue),
                        font_weight: Some(gpui::FontWeight::BOLD),
                        ..Default::default()
                    },
                ))
            });
        let text = gpui::StyledText::new(label.clone()).with_highlights(marks);
        Some(
            div()
                .id(index)
                .debug_selector(move || format!("finder-row-{index}"))
                .flex()
                .w_full()
                .items_center()
                .h(typography::interface(cx) * 2.)
                .gap_2()
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .when(index == self.selected, |d| d.bg(colors.accent))
                .hover(|s| s.bg(colors.accent))
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx)))
                .children(icon)
                .child(div().flex_1().min_w_0().truncate().child(text))
                .when_some(shortcut, |d, keys| {
                    d.child(
                        div()
                            .text_size(typography::secondary(cx))
                            .text_color(colors.muted_foreground)
                            .child(keys),
                    )
                }),
        )
    }
}

impl Render for Finder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let font = typography::interface(cx);
        let width = (font * 39.).min(size.width - px(24.));
        let bar = super::super::status_height(cx, Workspace::window_inset(window));
        let t = (self.motion.elapsed().as_secs_f32() / MOTION.as_secs_f32()).min(1.);
        if t < 1. {
            window.request_animation_frame();
        }
        let progress = if self.closing {
            1. - t * t
        } else {
            1. - (1. - t).powi(2)
        };
        let count = self.search.snapshot().matched_item_count() as usize;
        let view = cx.entity();
        let gap = px(8.);
        let available = (size.height - bar - font * 4. - px(60.) - gap).max(px(0.));
        let preview_height = if matches!(self.source, Source::Files(_)) {
            (typography::editor(cx) * 28.).min(available * 0.84)
        } else {
            px(0.)
        };
        let list = uniform_list("finder-results", count, move |range, _, cx| {
            view.update(cx, |this, cx| {
                range
                    .filter_map(|index| this.row(index, cx))
                    .collect::<Vec<_>>()
            })
        })
        .track_scroll(&self.scroll)
        .y_flipped(true)
        .w_full()
        .h((font * (2. * count.min(10) as f32)).min(available - preview_height));
        let panel = || {
            div()
                .popover_style(cx)
                .border_1()
                .border_color(cx.theme().border)
                .rounded_lg()
                .shadow_lg()
                .occlude()
                .overflow_hidden()
        };
        div()
            .id("file-finder")
            .debug_selector(|| "file-finder".into())
            .absolute()
            .bottom(bar + px(8.) - px(10.) * (1. - progress))
            .left((size.width - width) / 2.)
            .w(width)
            .opacity(progress)
            .flex()
            .flex_col()
            .gap(gap)
            .text_size(font)
            .on_mouse_down_out(cx.listener(
                move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.position.y < size.height - bar
                        || (event.position.x - size.width / 2.).abs() > window.rem_size() * 2.
                    {
                        this.close(window, cx);
                    }
                },
            ))
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Escape, window, cx| {
                    cx.stop_propagation();
                    this.close(window, cx);
                }),
            )
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.close(window, cx),
                    "enter" => this.open(this.selected, window, cx),
                    "up" => this.select(this.selected + 1, cx),
                    "down" => this.select(this.selected.saturating_sub(1), cx),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .when(count > 0 && preview_height > px(0.), |d| {
                d.child(
                    panel()
                        .id("finder-preview")
                        .h(preview_height)
                        .p_2()
                        .bg(cx.theme().muted)
                        .overflow_scroll()
                        .track_scroll(&self.preview_scroll)
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(typography::editor(cx))
                        .whitespace_nowrap()
                        .child(self.preview.content(cx)),
                )
            })
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .p_1()
                    .when(count > 0, |d| d.child(list))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .when(count > 0, |d| {
                                d.mt_1().border_t_1().border_color(cx.theme().border)
                            })
                            .child(
                                Icon::Search
                                    .medium()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.input)
                                        .appearance(false)
                                        .aria_label(self.source.label()),
                                ),
                            )
                            .child(
                                div()
                                    .text_size(typography::secondary(cx))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(count.to_string()),
                            ),
                    ),
            )
    }
}

#[test]
fn discovery_respects_project_ignores_and_keeps_hidden_source_files() -> anyhow::Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    std::fs::write(root.join(".gitignore"), "*.log\n")?;
    std::fs::write(root.join(".ignore"), "generated/\n")?;
    for path in [
        ".github/ci.yml",
        "src/café.py",
        "src/run.log",
        "generated/out.py",
        ".venv/lib.py",
        ".git/config",
        ".jj/state",
        "src/__pycache__/cache.pyc",
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, "")?;
    }
    let paths: Vec<_> = files(root).collect();
    assert!(paths.contains(&root.join("src/café.py")));
    assert!(paths.contains(&root.join(".github/ci.yml")));
    assert_eq!(paths.len(), 4, "{paths:?}");
    Ok(())
}

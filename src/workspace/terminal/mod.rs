//! Interactive terminal tabs. The terminal owns its shell, screen and input focus.
mod images;
mod input;
mod screen;
pub(super) use images::decode_bitmap;
pub(super) use screen::color as ansi_color;
mod session;
mod shells;
mod warning;

use gpui::{
    App, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div, px,
};
use gpui_component::ActiveTheme;
use session::{Event, Session};
pub(crate) use shells::Shells;
pub(super) use shells::{Shell, discover};
use std::path::Path;

type Cell = (u16, u16);

pub(super) struct Exited {
    shell: String,
    code: u32,
    early: bool,
}
impl gpui::EventEmitter<Exited> for Terminal {}
pub(super) struct Renamed;
impl gpui::EventEmitter<Renamed> for Terminal {}

pub(super) struct Terminal {
    pub name: String,
    pub icon: crate::icons::Icon,
    focus: FocusHandle,
    session: Option<Session>,
    parser: vt100::Parser,
    images: images::Images,
    blink_timer: Option<gpui::Task<()>>,
    blink_off: bool,
    grid: screen::Grid,
    selection: Option<(Cell, Cell)>,
    scroll_delta: f32,
    error: Option<String>,
    startup: warning::Startup,
}

impl Terminal {
    pub fn open(
        shell: &Shell,
        directory: &Path,
        cx: &mut App,
    ) -> anyhow::Result<gpui::Entity<Self>> {
        use gpui::AppContext;
        let (session, events) = Session::spawn(&shell.path, directory)?;
        #[cfg(unix)]
        let shell_name = shell
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        #[cfg(not(unix))]
        let shell_name = shell.name.clone();
        let name = shell_name.clone();
        Ok(cx.new(|cx: &mut Context<Self>| {
            cx.on_release(|terminal, cx| terminal.images.clear(cx))
                .detach();
            cx.spawn(async move |this, cx| {
                while let Ok(first) = events.recv().await {
                    // Bound each update even when a process is continuously producing output.
                    let mut batch = vec![first];
                    while batch.len() < 16 && !matches!(batch.last(), Some(Event::Image(_))) {
                        let Ok(next) = events.try_recv() else { break };
                        batch.push(next);
                    }
                    if this
                        .update(cx, |this, cx| {
                            let style = this.parser.screen().cursor_style();
                            for event in batch {
                                match event {
                                    Event::Output(data) => this.parser.process(&data),
                                    Event::Image(image) => {
                                        this.images.insert(image, &mut this.parser, &this.grid, cx)
                                    }
                                    Event::Foreground(process) => {
                                        this.name = process.unwrap_or_else(|| shell_name.clone());
                                        cx.emit(Renamed);
                                    }
                                    Event::Exit(code) => {
                                        this.session = None;
                                        cx.emit(Exited {
                                            shell: shell_name.clone(),
                                            code,
                                            early: this.startup.is_early(),
                                        });
                                        return;
                                    }
                                    Event::Error(error) => {
                                        this.error = Some(error);
                                        this.session = None;
                                    }
                                }
                            }
                            if style != this.parser.screen().cursor_style() {
                                this.reset_blink();
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                    smol::Timer::after(std::time::Duration::from_millis(5)).await;
                }
            })
            .detach();
            Self {
                name,
                icon: shell.icon(),
                focus: cx.focus_handle(),
                session: Some(session),
                blink_timer: None,
                blink_off: false,
                parser: vt100::Parser::new(
                    vt100::Parser::DEFAULT_ROWS,
                    vt100::Parser::DEFAULT_COLS,
                    5000,
                ),
                grid: Default::default(),
                images: Default::default(),
                selection: None,
                scroll_delta: 0.,
                error: None,
                startup: Default::default(),
            }
        }))
    }

    pub fn running(&self) -> bool {
        self.session.is_some()
    }

    fn reset_blink(&mut self) {
        self.blink_timer = None;
        self.blink_off = false;
    }

    fn cursor_visible(&self, window: &Window) -> bool {
        let screen = self.parser.screen();
        self.running()
            && self.focus.is_focused(window)
            && !screen.hide_cursor()
            && screen.scrollback() == 0
    }

    fn update_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        use vt100::CursorStyle::*;
        if !self.cursor_visible(window)
            || !window.is_window_active()
            || !matches!(
                self.parser.screen().cursor_style(),
                BlinkBlock | BlinkUnderline | BlinkVerticalBar
            )
        {
            self.reset_blink();
        } else if self.blink_timer.is_none() {
            // Only a rendered terminal schedules another tick, so hidden tabs go idle.
            self.blink_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.blink_timer = None;
                    this.blink_off = !this.blink_off;
                    cx.notify();
                });
            }));
        }
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_blink(window, cx);
        let size = super::typography::editor(cx);
        let family = cx.theme().mono_font_family.clone();
        let fonts = window.text_system();
        let cell_width = fonts
            .layout_width(fonts.resolve_font(&gpui::font(family.clone())), size, 'M')
            .max(px(1.));
        let cell_height = (size * 1.5).ceil();
        let scale = window.scale_factor();
        let view = cx.weak_entity();
        let draw = view.clone();
        let inset = super::Workspace::window_inset(window);
        div()
            .id("terminal")
            .debug_selector(|| "terminal".into())
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p_2()
            .pl(cx.theme().font_size * 0.5 + inset)
            .font_family(family)
            .text_size(size)
            .line_height(cell_height)
            .cursor_text()
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let cell = this.grid.cell(event.position);
                    this.selection = Some((cell, cell));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(gpui::MouseButton::Left)
                    && let Some((_, end)) = &mut this.selection
                {
                    *end = this.grid.cell(event.position);
                    cx.notify();
                }
            }))
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        let _ = view.update(cx, |this, _| {
                            this.resize(bounds, cell_width, cell_height, scale)
                        });
                    },
                    move |_, _, window, cx| {
                        let _ = draw.update(cx, |view, cx| view.paint(size, window, cx));
                    },
                )
                .flex_1()
                .w_full()
                .min_h_0(),
            )
            .children(
                self.error
                    .clone()
                    .map(|status| div().text_color(cx.theme().muted_foreground).child(status)),
            )
    }
}

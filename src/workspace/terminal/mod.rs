//! Interactive terminal tabs. The terminal owns its shell, screen and input focus.
mod input;
mod screen;
mod session;
mod shells;

use gpui::{
    App, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div, px,
};
use gpui_component::ActiveTheme;
use session::{Event, Session};
pub(super) use shells::{Shell, discover};
use std::path::Path;

type Cell = (u16, u16);

pub(super) struct Exited;
impl gpui::EventEmitter<Exited> for Terminal {}

pub(super) struct Terminal {
    pub name: String,
    focus: FocusHandle,
    session: Option<Session>,
    parser: vt100::Parser,
    grid: screen::Grid,
    selection: Option<(Cell, Cell)>,
    scroll_delta: f32,
    error: Option<String>,
}

impl Terminal {
    pub fn open(
        shell: &Shell,
        directory: &Path,
        cx: &mut App,
    ) -> anyhow::Result<gpui::Entity<Self>> {
        use gpui::AppContext;
        let (session, events) = Session::spawn(&shell.path, directory)?;
        Ok(cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |this, cx| {
                while let Ok(first) = events.recv().await {
                    // Bound each update even when a process is continuously producing output.
                    let batch = std::iter::once(first)
                        .chain(std::iter::from_fn(|| events.try_recv().ok()))
                        .take(16)
                        .collect::<Vec<_>>();
                    if this
                        .update(cx, |this, cx| {
                            for event in batch {
                                match event {
                                    Event::Output(data) => this.parser.process(&data),
                                    Event::Exit => {
                                        this.session = None;
                                        cx.emit(Exited);
                                        return;
                                    }
                                    Event::Error(error) => {
                                        this.error = Some(error);
                                        this.session = None;
                                    }
                                }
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
                name: shell.name.clone(),
                focus: cx.focus_handle(),
                session: Some(session),
                parser: vt100::Parser::new(
                    vt100::Parser::DEFAULT_ROWS,
                    vt100::Parser::DEFAULT_COLS,
                    5000,
                ),
                grid: Default::default(),
                selection: None,
                scroll_delta: 0.,
                error: None,
            }
        }))
    }

    pub fn running(&self) -> bool {
        self.session.is_some()
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = super::typography::editor(cx);
        let family = cx.theme().mono_font_family.clone();
        let fonts = window.text_system();
        let cell_width = fonts
            .layout_width(fonts.resolve_font(&gpui::font(family.clone())), size, 'M')
            .max(px(1.));
        let cell_height = (size * 1.5).ceil();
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
                        let _ =
                            view.update(cx, |this, _| this.resize(bounds, cell_width, cell_height));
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

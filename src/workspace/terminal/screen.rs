use super::{Cell, Terminal};
use gpui::{App, Bounds, Hsla, Pixels, Point, Window, point, px, size};
use gpui_component::ActiveTheme;
use vt100::{Color, CursorStyle};

#[derive(Default)]
pub(super) struct Grid {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) width: Pixels,
    pub(super) height: Pixels,
    pub(super) scale: f32,
    rows: u16,
    cols: u16,
}

impl Grid {
    pub fn cell(&self, position: Point<Pixels>) -> Cell {
        let p = position - self.bounds.origin;
        (
            ((p.y / self.height).floor() as u16).min(self.rows.saturating_sub(1)),
            ((p.x / self.width).round() as u16).min(self.cols),
        )
    }
}

// Map the shell's ANSI palette to the theme; extended and true colors are
// supplied by terminal programs, not part of the IDE's chrome.
pub(in crate::workspace) fn color(value: Color, default: Hsla, cx: &App) -> Hsla {
    let theme = cx.theme();
    match value {
        Color::Default => default,
        Color::Idx(index @ 0..=15) => [
            theme.background.blend(theme.muted_foreground.opacity(0.65)),
            theme.red,
            theme.green,
            theme.yellow,
            theme.blue,
            theme.magenta,
            theme.cyan,
            theme.foreground.blend(theme.muted_foreground.opacity(0.4)),
            theme.muted_foreground,
            theme.red_light,
            theme.green_light,
            theme.yellow_light,
            theme.blue_light,
            theme.magenta_light,
            theme.cyan_light,
            theme.foreground,
        ][usize::from(index)],
        Color::Idx(index @ 16..=231) => {
            let index = index - 16;
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            color(
                Color::Rgb(level(index / 36), level(index / 6 % 6), level(index % 6)),
                default,
                cx,
            )
        }
        Color::Idx(index) => {
            let gray = 8 + (index - 232) * 10;
            color(Color::Rgb(gray, gray, gray), default, cx)
        }
        Color::Rgb(r, g, b) => gpui::rgb(u32::from_be_bytes([0, r, g, b])).into(),
    }
}

impl Terminal {
    pub(super) fn resize(
        &mut self,
        bounds: Bounds<Pixels>,
        width: Pixels,
        height: Pixels,
        scale: f32,
    ) {
        let rows = ((bounds.size.height / height).floor() as u16).clamp(1, 512);
        let cols = ((bounds.size.width / width).floor() as u16).clamp(2, 1024);
        let changed = (rows, cols) != (self.grid.rows, self.grid.cols);
        self.grid = Grid {
            scale,
            bounds,
            width,
            height,
            rows,
            cols,
        };
        if changed {
            self.selection = None;
            self.parser
                .set_size(rows.try_into().unwrap(), cols.try_into().unwrap());
            if let Some(session) = &self.session {
                let _ = session.resize(rows, cols);
            }
        }
    }

    pub(super) fn paint(&self, font_size: Pixels, window: &mut Window, cx: &mut App) {
        let grid = &self.grid;
        let screen = self.parser.screen();
        let selected = self.selection.map(|(a, b)| a.min(b)..a.max(b));
        let cursor = (self.cursor_visible(window) && !self.blink_off).then(|| {
            let (row, col) = screen.cursor_position();
            (row, col.min(grid.cols - 1))
        });
        let mut cursor_overlay = None;
        let origin = |r: u16, c: u16| {
            grid.bounds.origin + point(grid.width * f32::from(c), grid.height * f32::from(r))
        };
        for r in 0..grid.rows {
            let mut text = String::new();
            let mut runs: Vec<gpui::TextRun> = Vec::new();
            let mut strips = Vec::new();
            let mut strip_end = 0;
            for c in 0..grid.cols {
                let Some(cell) = screen.cell(r, c) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let width = if cell.is_wide() {
                    grid.width * 2.
                } else {
                    grid.width
                };
                let point = origin(r, c);
                let mut fg = color(cell.fgcolor(), cx.theme().foreground, cx);
                let mut bg = color(cell.bgcolor(), cx.theme().background, cx);
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if selected
                    .as_ref()
                    .is_some_and(|range| range.contains(&(r, c)))
                {
                    bg = bg.blend(cx.theme().selection);
                }
                let at_cursor =
                    cursor == Some((r, c)) || (cell.is_wide() && cursor == Some((r, c + 1)));
                let mut block = false;
                if at_cursor {
                    match screen.cursor_style() {
                        CursorStyle::Default
                        | CursorStyle::BlinkBlock
                        | CursorStyle::SteadyBlock => {
                            block = true;
                            bg = cx.theme().primary;
                            fg = cx.theme().primary_foreground;
                        }
                        CursorStyle::BlinkUnderline | CursorStyle::SteadyUnderline => {
                            let mut start = point;
                            start.y += grid.height - px(2.);
                            cursor_overlay = Some(Bounds::new(start, size(width, px(2.))));
                        }
                        CursorStyle::BlinkVerticalBar | CursorStyle::SteadyVerticalBar => {
                            cursor_overlay = Some(Bounds::new(point, size(px(2.), grid.height)));
                        }
                    }
                }
                if block || cell.bgcolor() != Color::Default || bg != cx.theme().background {
                    window.paint_quad(gpui::fill(Bounds::new(point, size(width, grid.height)), bg));
                }
                let tile = super::images::tile(cell.contents());
                if let Some((id, row, col)) = tile
                    && c >= strip_end
                    && !at_cursor
                {
                    strip_end = c + 1;
                    while strip_end < grid.cols
                        && cursor != Some((r, strip_end))
                        && screen
                            .cell(r, strip_end)
                            .and_then(|cell| super::images::tile(cell.contents()))
                            == Some((id, row, col + strip_end - c))
                    {
                        strip_end += 1;
                    }
                    strips.push(((id, row, col), point, strip_end - c));
                }
                let value = if cell.contents().is_empty() || tile.is_some() {
                    " "
                } else {
                    cell.contents()
                };
                text.push_str(value);
                let mut run = window.text_style().to_run(value.len());
                run.color = if cell.dim() && !block {
                    fg.opacity(0.65)
                } else {
                    fg
                };
                if cell.bold() {
                    run.font.weight = gpui::FontWeight::BOLD;
                }
                if cell.italic() {
                    run.font.style = gpui::FontStyle::Italic;
                }
                if cell.underline() {
                    run.underline = Some(gpui::UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    });
                }
                if let Some(prev) = runs.last_mut()
                    && prev.font == run.font
                    && prev.color == run.color
                    && prev.underline == run.underline
                {
                    prev.len += run.len;
                } else {
                    runs.push(run);
                }
            }
            for (tile, start, count) in strips {
                self.images.paint_strip(tile, start, count, grid, window);
            }
            if !text.trim().is_empty() {
                let line = window.text_system().shape_line(
                    text.into(),
                    font_size,
                    &runs,
                    Some(grid.width),
                );
                let _ = line.paint(
                    origin(r, 0),
                    grid.height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
        if let Some(bounds) = cursor_overlay {
            window.paint_quad(gpui::fill(bounds, cx.theme().primary));
        }
    }
}

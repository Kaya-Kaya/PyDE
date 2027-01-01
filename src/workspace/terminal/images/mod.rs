//! iTerm2 OSC 1337 inline images. Decode on the PTY reader, never in paint.
mod protocol;
use super::screen::Grid;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{App, Bounds, Pixels, Point, RenderImage, Window, point, size};
use image::{ImageDecoder, ImageFormat, ImageReader};
use protocol::Options;
pub(super) use protocol::Protocol;
use std::{collections::VecDeque, io::Cursor, sync::Arc};

const CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGES: usize = 128;

pub(super) struct Image {
    options: Options,
    data: Arc<RenderImage>,
    width: f32,
    height: f32,
}

pub(in crate::workspace) fn decode_bitmap(encoded: &[u8]) -> Option<(Arc<RenderImage>, u32, u32)> {
    let bytes = STANDARD.decode(encoded).ok()?;
    let format = image::guess_format(&bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
    ) {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(CACHE_BYTES as u64);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > CACHE_BYTES as u64 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let mut rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    // GPUI's texture atlas takes BGRA bytes.
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let data = Arc::new(RenderImage::new([image::Frame::new(rgba)]));
    Some((data, width, height))
}

impl Image {
    fn decode(options: Options, encoded: &[u8]) -> Option<Self> {
        let (data, width, height) = decode_bitmap(encoded)?;
        Some(Self {
            options,
            data,
            width: width as f32,
            height: height as f32,
        })
    }

    // Return fractional cell dimensions, so rounding to reserve rows never stretches an image.
    fn dimensions(&self, grid: &Grid, cols: u16, rows: u16, start: u16) -> (f32, f32) {
        let cw = grid.width.as_f32().max(1.);
        let ch = grid.height.as_f32().max(1.);
        let scale = grid.scale.max(1.);
        let max_w = cw * f32::from(cols - start);
        let max_h = ch * f32::from(rows);
        let w = self.options.width.resolve(cw, cw * f32::from(cols), scale);
        let h = self.options.height.resolve(ch, max_h, scale);
        let ratio = self.width / self.height;
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) if self.options.stretch => (w, h),
            (Some(w), Some(h)) => (w.min(h * ratio), h.min(w / ratio)),
            (Some(w), None) => (w, w / ratio),
            (None, Some(h)) => (h * ratio, h),
            (None, None) => (self.width / scale, self.height / scale),
        };
        let fit = (max_w / w).min(max_h / h).min(1.);
        (w * fit / cw, h * fit / ch)
    }
}

// A one-column object replacement character followed by zero-width variation
// selectors. vt100 moves and erases these with the surrounding text, including
// when entering the alternate screen, resizing or scrolling into history.
const OBJECT: char = '\u{fffc}';
const SELECTOR: u32 = 0xe0100;
const BASE: u32 = 240;

fn push_marker(text: &mut String, id: u32, row: u16, col: u16) {
    let mut value = (id * 512 + u32::from(row)) * 1024 + u32::from(col);
    text.push(OBJECT);
    for _ in 0..4 {
        text.push(char::from_u32(SELECTOR + value % BASE).unwrap());
        value /= BASE;
    }
}

pub(super) fn tile(text: &str) -> Option<(u32, u16, u16)> {
    if text.len() != 19 || !text.starts_with(OBJECT) {
        return None;
    }
    let mut value = 0;
    for c in text[OBJECT.len_utf8()..].chars().rev() {
        let digit = (c as u32).checked_sub(SELECTOR)?;
        if digit >= BASE {
            return None;
        }
        value = value * BASE + digit;
    }
    Some((
        value >> 19,
        ((value >> 10) & 511) as u16,
        (value & 1023) as u16,
    ))
}

pub(super) fn selection_text(text: String) -> String {
    if !text.contains(OBJECT) {
        return text;
    }
    let mut rest = text.as_str();
    let mut result = String::new();
    while let Some(index) = rest.find(OBJECT) {
        result.push_str(&rest[..index]);
        rest = &rest[index..];
        if rest.get(..19).and_then(tile).is_some() {
            result.push(' ');
            rest = &rest[19..];
        } else {
            result.push(OBJECT);
            rest = &rest[OBJECT.len_utf8()..];
        }
    }
    result.push_str(rest);
    result
}

struct Placement {
    id: u32,
    data: Arc<RenderImage>,
    width: f32,
    height: f32,
}

#[derive(Default)]
pub(super) struct Images {
    next: u32,
    bytes: usize,
    entries: VecDeque<Placement>,
}

impl Images {
    pub fn clear(&mut self, cx: &mut App) {
        for entry in self.entries.drain(..) {
            cx.drop_image(entry.data, None);
        }
        self.bytes = 0;
    }

    pub fn insert(&mut self, image: Image, parser: &mut vt100::Parser, grid: &Grid, cx: &mut App) {
        let (rows, cols) = parser.screen().size();
        let start = parser.screen().cursor_position().1.min(cols.get() - 1);
        let (width, height) = image.dimensions(grid, cols.get(), rows.get(), start);
        let id = self.next;
        self.next = (id + 1) % 6000;
        let bytes = image.data.as_bytes(0).unwrap().len();
        while self.bytes + bytes > CACHE_BYTES || self.entries.len() >= MAX_IMAGES {
            let Some(old) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old.data.as_bytes(0).unwrap().len();
            cx.drop_image(old.data, None);
        }
        self.bytes += bytes;
        self.entries.push_back(Placement {
            id,
            data: image.data,
            width,
            height,
        });
        let columns = (width.ceil() as u16).min(cols.get() - start);
        let lines = (height.ceil() as u16).min(rows.get());
        let next_line = format!("\r\n\x1b[{}G", start + 1);
        let mut line = String::new();
        for r in 0..lines {
            if r > 0 {
                parser.process(next_line.as_bytes());
            }
            line.clear();
            for c in 0..columns {
                push_marker(&mut line, id, r, c);
            }
            parser.process(line.as_bytes());
        }
    }

    pub fn paint_strip(
        &self,
        tile: (u32, u16, u16),
        start: Point<Pixels>,
        count: u16,
        grid: &Grid,
        window: &mut Window,
    ) {
        let (id, row, col) = tile;
        let Some(entry) = self.entries.iter().find(|entry| entry.id == id) else {
            return;
        };
        let origin = start - point(grid.width * f32::from(col), grid.height * f32::from(row));
        let bounds = Bounds::new(
            origin,
            size(grid.width * entry.width, grid.height * entry.height),
        );
        let strip = Bounds::new(start, size(grid.width * f32::from(count), grid.height))
            .intersect(&grid.bounds);
        window.with_content_mask(Some(gpui::ContentMask { bounds: strip }), |window| {
            let _ = window.paint_image(
                bounds,
                bounds,
                Default::default(),
                entry.data.clone(),
                0,
                false,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::terminal::session::Event;
    use gpui::px;

    fn png() -> String {
        let mut data = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 24, 0, 255]))
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        STANDARD.encode(data.into_inner())
    }

    #[test]
    fn chunked_osc_preserves_text_and_ignores_downloads() {
        let encoded = png();
        let mut protocol = Protocol::default();
        let mut text = Vec::new();
        let mut positions = vec![];
        let input = format!(
            "a\x1b[32m\x1b]1337;File=inline=1;width=3:{encoded}\x07b\x1b]1337;File=inline=0:{encoded}\x07\x1b]1337;File=inline=1:bad!\x07c\x1b]1337;MultipartFile=inline=1\x1b\\\x1b]1337;FilePart={}\x07\x1b]1337;FilePart={}\x1b\\\x1b]1337;FileEnd\x07d",
            &encoded[..13],
            &encoded[13..]
        );
        for byte in input.as_bytes().chunks(1) {
            protocol.feed(byte, |event| {
                match event {
                    Event::Output(data) => text.extend(data),
                    Event::Image(image) => {
                        assert_eq!(&image.data.as_bytes(0).unwrap()[..4], &[0, 24, 255, 255]);
                        positions.push(text.len());
                    }
                    _ => unreachable!(),
                }
                true
            });
        }
        assert_eq!(text, b"a\x1b[32mbcd");
        assert_eq!(positions, [6, 8]);
    }

    #[gpui::test]
    fn image_cells_scroll_and_erase_with_text(cx: &mut gpui::TestAppContext) {
        let mut parser = vt100::Parser::new(3.try_into().unwrap(), 12.try_into().unwrap(), 10);
        let mut images = Images::default();
        let mut grid = Grid::default();
        grid.width = px(8.);
        grid.height = px(16.);
        grid.scale = 2.;
        let mut protocol = Protocol::default();
        let input = format!(
            "ab\x1b]1337;File=inline=1;width=50%;height=64px;preserveAspectRatio=0:{}\x07",
            png()
        );
        cx.update(|cx| {
            protocol.feed(input.as_bytes(), |event| {
                match event {
                    Event::Output(bytes) => parser.process(&bytes),
                    Event::Image(image) => images.insert(image, &mut parser, &grid, cx),
                    _ => unreachable!(),
                }
                true
            })
        });
        assert_eq!(parser.screen().cursor_position(), (1, 8));
        let at =
            |parser: &vt100::Parser, r, c| tile(parser.screen().cell(r, c).unwrap().contents());
        assert_eq!(at(&parser, 0, 2), Some((0, 0, 0)));
        assert_eq!(at(&parser, 1, 7), Some((0, 1, 5)));
        assert_eq!(
            selection_text(parser.screen().contents_between(0, 0, 0, 8)),
            "ab      "
        );
        parser.process(b"\r\nnext\r\nlast");
        assert_eq!(at(&parser, 0, 2), Some((0, 1, 0)));
        parser.screen_mut().set_scrollback(1);
        assert_eq!(at(&parser, 0, 2), Some((0, 0, 0)));
        parser.screen_mut().set_scrollback(0);
        parser.process(b"\x1b[2J");
        assert_eq!(at(&parser, 0, 2), None);
    }
}

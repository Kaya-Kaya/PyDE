use super::{EM, Equation};
use anyhow::{Context, Result, ensure};
use ratex_types::{
    display_item::{DisplayItem, DisplayList},
    path_command::PathCommand,
};
use std::{borrow::Cow, cell::RefCell, collections::HashMap};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform};
use ttf_parser::{Face, OutlineBuilder};

const PAD: f32 = 4.;

fn px(em: f64) -> f32 {
    em as f32 * EM
}

pub(super) fn rasterize(list: &DisplayList) -> Result<Equation> {
    rasterize_items(list, false)
}

pub(super) fn rasterize_recovered(list: &DisplayList) -> Result<Equation> {
    rasterize_items(list, true)
}

fn rasterize_items(list: &DisplayList, mark_errors: bool) -> Result<Equation> {
    let width = (px(list.width).ceil() + 2. * PAD) as u32;
    let height = (px(list.total_height()).ceil() + 2. * PAD) as u32;
    ensure!(
        list.width >= 0.
            && list.total_height() >= 0.
            && px(list.height).is_finite()
            && width <= 8192
            && height <= 4096
            && width * height <= 4_000_000,
        "Invalid or oversized equation"
    );
    let mut image = Pixmap::new(width, height).context("Invalid equation dimensions")?;
    let mut paint = Paint::default();
    let marker = mark_errors
        .then(|| ratex_types::color::Color::from_hex(super::recovery::ERROR_MARKER).unwrap());
    for item in &list.items {
        let (x, y, color) = match item {
            DisplayItem::GlyphPath { x, y, color, .. }
            | DisplayItem::Line { x, y, color, .. }
            | DisplayItem::Rect { x, y, color, .. }
            | DisplayItem::Path { x, y, color, .. } => (px(*x) + PAD, px(*y) + PAD, color),
        };
        // The premultiplied red channel tracks visible error coverage alongside total alpha.
        let error = marker.as_ref() == Some(color);
        let red = if error { 255 } else { 0 };
        paint.set_color_rgba8(red, 0, 0, (color.a * 255.).round() as u8);
        match item {
            DisplayItem::GlyphPath {
                scale,
                font,
                char_code,
                ..
            } => {
                let ch = char::from_u32(*char_code).context("Invalid equation character")?;
                if ch.is_whitespace() {
                    continue;
                }
                let (path, units) = glyph(font, ch)
                    .or_else(|| glyph("Main-Regular", ch))
                    .with_context(|| format!("Missing equation glyph {ch} in {font}"))?;
                // Only font outlines use an upward y axis. RaTeX positions start at the top.
                let s = px(*scale) / units;
                let transform = Transform::from_row(s, 0., 0., -s, x, y);
                image.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
            DisplayItem::Line {
                width,
                thickness,
                dashed,
                ..
            } => {
                let t = px(*thickness).max(1.);
                let mut line = PathBuilder::new();
                line.move_to(x, y);
                line.line_to(x + px(*width), y);
                let mut stroke = Stroke {
                    width: t,
                    ..Default::default()
                };
                if *dashed {
                    stroke.dash = StrokeDash::new(vec![4. * t, 4. * t], 0.);
                }
                if let Some(path) = line.finish() {
                    image.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
            DisplayItem::Rect { width, height, .. } => {
                if let Some(rect) = Rect::from_xywh(x, y, px(*width), px(*height)) {
                    let path = PathBuilder::from_rect(rect);
                    image.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            DisplayItem::Path { commands, fill, .. } => {
                let transform = Transform::from_translate(x, y);
                // Stretchy arrows can have overlapping components with opposite winding.
                for part in commands.chunk_by(|_, next| !matches!(next, PathCommand::MoveTo { .. }))
                {
                    let Some(path) = path(part) else { continue };
                    if *fill {
                        image.fill_path(&path, &paint, FillRule::Winding, transform, None);
                    } else {
                        let stroke = Stroke {
                            width: 1.5,
                            ..Default::default()
                        };
                        image.stroke_path(&path, &paint, &stroke, transform, None);
                    }
                }
            }
        }
    }
    let pixels = image.pixels();
    let error_alpha = if mark_errors && pixels.iter().any(|pixel| pixel.red() != 0) {
        pixels.iter().map(|pixel| pixel.red()).collect()
    } else {
        Vec::new()
    };
    Ok(Equation {
        width,
        height,
        baseline: (px(list.height) + PAD).round() as i32,
        alpha: pixels.iter().map(|pixel| pixel.alpha()).collect(),
        error_alpha,
    })
}

fn path(commands: &[PathCommand]) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    for &cmd in commands {
        match cmd {
            PathCommand::MoveTo { x, y } => builder.move_to(px(x), px(y)),
            PathCommand::LineTo { x, y } => builder.line_to(px(x), px(y)),
            PathCommand::QuadTo { x1, y1, x, y } => builder.quad_to(px(x1), px(y1), px(x), px(y)),
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => builder.cubic_to(px(x1), px(y1), px(x2), px(y2), px(x), px(y)),
            PathCommand::Close => builder.close(),
        }
    }
    builder.finish()
}

fn glyph(font: &str, ch: char) -> Option<(tiny_skia::Path, f32)> {
    thread_local! {
        static FACES: RefCell<HashMap<String, Face<'static>>> = RefCell::default();
    }
    FACES.with_borrow_mut(|faces| {
        if !faces.contains_key(font) {
            let Cow::Borrowed(bytes) = ratex_katex_fonts::ttf_bytes(&format!("KaTeX_{font}.ttf"))?
            else {
                return None;
            };
            faces.insert(font.to_owned(), Face::parse(bytes, 0).ok()?);
        }
        let face = faces.get(font)?;
        let mut outline = Outline(PathBuilder::new());
        face.outline_glyph(face.glyph_index(ch)?, &mut outline)?;
        Some((outline.0.finish()?, face.units_per_em() as f32))
    })
}

struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

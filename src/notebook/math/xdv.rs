//! The fixed preamble uses classic TeX fonts. Decode only DVI's
//! positioning, glyph and rule commands; reject other XeTeX extensions.
use super::{Mark, font::Font, pixels};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashMap, io::Read};
use tectonic::{config::PersistentConfig, status::NoopStatusBackend};

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        self.0.split_off(..count).context("truncated XDV")
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn number(&mut self, len: u8) -> Result<i32> {
        let mut value = 0;
        for b in self.take(len as usize)? {
            value = value << 8 | i32::from(*b);
        }
        Ok(value)
    }
    fn distance(&mut self, len: u8) -> Result<i32> {
        let shift = (4 - len) * 8;
        Ok(self.number(len)? << shift >> shift)
    }
}

#[derive(Clone, Copy, Default)]
struct Position {
    x: i32,
    y: i32,
    // The four reusable displacement registers w, x, y, z.
    step: [i32; 4],
}

pub(super) fn draw(data: &[u8]) -> Result<Vec<super::Equation>> {
    let mut reader = Reader(data);
    ensure!(reader.byte()? == 247, "missing XDV preamble");
    reader.take(13)?;
    let comment = reader.byte()?;
    reader.take(comment.into())?;
    let mut bundle = PersistentConfig::default().default_bundle(false)?;
    let mut resource = |name: &str| -> Result<Vec<u8>> {
        let mut buf = vec![];
        bundle
            .input_open_name(name, &mut NoopStatusBackend::default())
            .must_exist()?
            .read_to_end(&mut buf)?;
        Ok(buf)
    };
    let mut fonts = HashMap::<i32, Font>::new();
    let mut current = -1;
    let mut marks = Vec::new();
    let mut pages = Vec::new();
    let mut pos = Position::default();
    let mut stack = Vec::new();
    let mut baseline = None;
    let mut bytes = 0;
    loop {
        let op = reader.byte()?;
        match op {
            0..=131 | 133..=136 => {
                let code = match op {
                    0..=127 => op,
                    128..=131 => reader.number(op - 127)?.try_into()?,
                    _ => reader.number(op - 132)?.try_into()?,
                };
                let font = fonts.get_mut(&current).context("undefined font")?;
                let mark = font.glyph(
                    code,
                    pixels(pos.x).round() as i32,
                    pixels(pos.y).round() as i32,
                )?;
                bytes += mark.mask.len();
                ensure!(bytes <= 8 * 1024 * 1024, "oversized equation");
                marks.push(mark);
                if op <= 131 {
                    pos.x += font.advance(code).context("unknown character")?;
                }
            }
            132 | 137 => {
                let h = reader.number(4)?;
                let w = reader.number(4)?;
                if w > 0 && h > 0 {
                    let height = pixels(h).ceil() as i32;
                    marks.push(Mark {
                        x: pixels(pos.x).round() as i32,
                        y: pixels(pos.y).round() as i32 - height,
                        width: pixels(w).ceil() as i32,
                        height,
                        mask: vec![],
                    });
                }
                if op == 132 {
                    pos.x += w;
                }
            }
            138 => (),
            139 => {
                reader.take(44)?;
                pos = Position::default();
                current = -1;
                bytes = 0;
            }
            140 => {
                ensure!(stack.is_empty(), "unbalanced XDV stack");
                pages.push(super::rasterize(
                    std::mem::take(&mut marks),
                    baseline.take().context("missing baseline")?,
                )?);
            }
            248 => break,
            141 => stack.push(pos),
            142 => pos = stack.pop().context("XDV stack")?,
            143..=146 => pos.x += reader.distance(op - 142)?,
            157..=160 => pos.y += reader.distance(op - 156)?,
            147..=156 | 161..=170 => {
                let (axis, index, start) = if op < 157 {
                    (&mut pos.x, 0, 147)
                } else {
                    (&mut pos.y, 2, 161)
                };
                let reg = &mut pos.step[index + usize::from((op - start) / 5)];
                let len = (op - start) % 5;
                if len != 0 {
                    *reg = reader.distance(len)?;
                }
                *axis += *reg;
            }
            171..=234 => current = (op - 171).into(),
            235..=238 => current = reader.number(op - 234)?,
            239..=242 => {
                let len = reader.number(op - 238)?;
                if reader.take(len.try_into()?)? == b"pyde:baseline" {
                    baseline = Some(pixels(pos.y).round() as i32);
                }
            }
            243..=246 => {
                let id = reader.number(op - 242)?;
                reader.take(4)?;
                let size = reader.number(4)?;
                reader.take(4)?;
                ensure!(reader.byte()? == 0, "unexpected font directory");
                let len = reader.byte()?;
                let name = std::str::from_utf8(reader.take(len.into())?)?;
                ensure!(
                    name.bytes().all(|c| c.is_ascii_alphanumeric()),
                    "invalid font name"
                );
                let font = Font::new(
                    resource(&format!("{name}.pfb"))?,
                    resource(&format!("{name}.tfm"))?,
                    size,
                )?;
                fonts.insert(id, font);
            }
            _ => bail!("unsupported XDV instruction {op}"),
        }
    }
    Ok(pages)
}

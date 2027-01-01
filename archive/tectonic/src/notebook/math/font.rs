//! Draw the Type 1 fonts corresponding to TeX's classic math font encodings.
use anyhow::{Result, ensure};
use freetype_sys as ft;
use std::{ptr, slice};

pub(super) struct Font {
    face: ft::FT_Face,
    library: ft::FT_Library,
    // FT_New_Memory_Face borrows this buffer until FT_Done_Face.
    _data: Vec<u8>,
    metrics: Vec<u8>,
    size: i32,
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: these handles are owned by this Font and destroyed in order.
        unsafe {
            if !self.face.is_null() {
                ft::FT_Done_Face(self.face);
            }
            ft::FT_Done_FreeType(self.library);
        }
    }
}

impl Font {
    pub fn new(data: Vec<u8>, metrics: Vec<u8>, size: i32) -> Result<Self> {
        ensure!((1..=100 * 65536).contains(&size), "invalid font size");
        let mut library = ptr::null_mut();
        // SAFETY: the output pointers are writable, and Font owns the font
        // bytes and library for the lifetime of its non-shared face.
        unsafe {
            ensure!(
                ft::FT_Init_FreeType(&mut library) == 0,
                "FreeType initialization"
            );
            let mut font = Self {
                face: ptr::null_mut(),
                library,
                _data: data,
                metrics,
                size,
            };
            ensure!(
                ft::FT_New_Memory_Face(
                    library,
                    font._data.as_ptr(),
                    font._data.len().try_into()?,
                    0,
                    &mut font.face
                ) == 0,
                "invalid math font"
            );
            ensure!(
                ft::FT_Select_Charmap(font.face, ft::FT_ENCODING_ADOBE_CUSTOM) == 0,
                "missing TeX encoding"
            );
            let height = (super::pixels(size) * 64.).round() as ft::FT_F26Dot6;
            ensure!(
                ft::FT_Set_Char_Size(font.face, 0, height, 72, 72) == 0,
                "font size"
            );
            Ok(font)
        }
    }

    // DVI advances use the TFM width table, not the rounded bitmap width.
    pub fn advance(&self, code: u8) -> Option<i32> {
        let tfm = &self.metrics;
        let half = |at| Some(u16::from_be_bytes(tfm.get(at..at + 2)?.try_into().ok()?) as usize);
        let first = half(4)?;
        let last = half(6)?;
        let c = code as usize;
        if !(first..=last).contains(&c) {
            return None;
        }
        let start = 6 + half(2)?;
        let index = *tfm.get((start + c - first) * 4)? as usize;
        let at = (start + last + 1 - first + index) * 4;
        let width = i32::from_be_bytes(tfm.get(at..at + 4)?.try_into().ok()?);
        i32::try_from((i64::from(width) * i64::from(self.size)) >> 20).ok()
    }

    pub fn glyph(&mut self, code: u8, x: i32, y: i32) -> Result<super::Mark> {
        // SAFETY: loading a glyph updates the face's own slot. Copy each
        // 8-bit coverage row before loading the next glyph or freeing the face.
        unsafe {
            let index = ft::FT_Get_Char_Index(self.face, code.into());
            ensure!(
                index != 0
                    && ft::FT_Load_Glyph(
                        self.face,
                        index,
                        ft::FT_LOAD_RENDER | ft::FT_LOAD_NO_HINTING
                    ) == 0,
                "missing glyph {code}"
            );
            let slot = &*(*self.face).glyph;
            let bmp = &slot.bitmap;
            ensure!(
                bmp.pixel_mode as u32 == ft::FT_PIXEL_MODE_GRAY
                    && bmp.pitch >= bmp.width
                    && !bmp.buffer.is_null(),
                "unexpected glyph bitmap"
            );
            let mut mask = Vec::new();
            for row in 0..bmp.rows {
                mask.extend_from_slice(slice::from_raw_parts(
                    bmp.buffer.add((row * bmp.pitch) as usize),
                    bmp.width as usize,
                ));
            }
            Ok(super::Mark {
                x: x + slot.bitmap_left,
                y: y - slot.bitmap_top,
                width: bmp.width,
                height: bmp.rows,
                mask,
            })
        }
    }
}

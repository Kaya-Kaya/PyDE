//! GPUI's built-in search bar requests SVG paths. Use the same bundled glyphs
//! as the rest of PyDE and let GPUI tint them for each button state.
use super::{FONT, Icon};
use gpui::{AssetSource, SharedString};
use gpui_component::{IconName, IconNamed};
use std::{borrow::Cow, collections::HashMap, fmt::Write};
use ttf_parser::{Face, OutlineBuilder};

pub(crate) struct SearchAssets(HashMap<SharedString, Vec<u8>>);

impl SearchAssets {
    pub fn new() -> Self {
        let face = Face::parse(FONT, 0).expect("invalid bundled icon font");
        let icons = [
            (IconName::CaseSensitive, Icon::MatchCase),
            (IconName::WholeWord, Icon::WholeWord),
            (IconName::Replace, Icon::Replace),
            (IconName::ChevronLeft, Icon::PreviousMatch),
            (IconName::ChevronDown, Icon::Down),
            (IconName::Check, Icon::Check),
            (IconName::Minus, Icon::Minus),
            (IconName::ChevronRight, Icon::NextMatch),
            (IconName::Close, Icon::Close),
        ];
        Self(icons.into_iter().map(|(name, icon)| {
            let glyph = face.glyph_index(icon.glyph().chars().next().unwrap()).expect("missing search icon");
            let mut path = Outline(String::new());
            let bounds = face.outline_glyph(glyph, &mut path).expect("empty search icon");
            let side = f32::from(face.units_per_em());
            let x = (side - f32::from(bounds.width())) / 2. - f32::from(bounds.x_min);
            let y = (side - f32::from(bounds.height())) / 2. + f32::from(bounds.y_max);
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}"><path transform="translate({x} {y}) scale(1 -1)" d="{}"/></svg>"#, path.0);
            (name.path(), svg.into_bytes())
        }).collect())
    }
}

impl AssetSource for SearchAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(self.0.get(path).cloned().map(Cow::Owned))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(self
            .0
            .keys()
            .filter(|key| key.starts_with(path))
            .cloned()
            .collect())
    }
}

struct Outline(String);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        write!(self.0, "M{x} {y}").unwrap();
    }
    fn line_to(&mut self, x: f32, y: f32) {
        write!(self.0, "L{x} {y}").unwrap();
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        write!(self.0, "Q{a} {b} {x} {y}").unwrap();
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        write!(self.0, "C{a} {b} {c} {d} {x} {y}").unwrap();
    }
    fn close(&mut self) {
        self.0.push('Z');
    }
}

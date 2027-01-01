//! Offline notebook math. RaTeX lays out the expression in em units; the
//! renderer produces a coverage mask that can be reused across themes.
mod draw;
mod recovery;

use anyhow::{Result, ensure};
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_types::{MathStyle, display_item::DisplayList};

pub(crate) const EM: f32 = 48.;

pub(crate) struct Equation {
    pub width: u32,
    pub height: u32,
    pub baseline: i32,
    pub alpha: Vec<u8>,
    pub error_alpha: Vec<u8>,
}

impl Equation {
    pub(crate) fn bytes(&self) -> usize {
        self.alpha.len() + self.error_alpha.len()
    }
}

pub(crate) fn supported(tex: &str) -> bool {
    tex.len() <= 4096 && !tex.trim().is_empty()
}

pub(crate) fn render(tex: &str, display: bool) -> Result<Equation> {
    draw::rasterize(&display_list(tex, display)?)
}

/// Only the temporary preview under editable display math may repair source.
pub(crate) fn render_editing(tex: &str) -> Option<Equation> {
    if !supported(tex) {
        return None;
    }
    render(tex, true).ok().or_else(|| recovery::recover(tex))
}

fn render_recovered(tex: &str) -> Result<Equation> {
    draw::rasterize_recovered(&display_list(tex, true)?)
}

fn display_list(tex: &str, display: bool) -> Result<DisplayList> {
    ensure!(supported(tex), "Empty or oversized equation");
    let nodes = ratex_parser::parse(tex)?;
    let options = LayoutOptions {
        style: if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        },
        ..Default::default()
    };
    let equation = layout(&nodes, &options);
    validate_layout(&equation).map_err(anyhow::Error::msg)?;
    let list = to_display_list(&equation);
    ensure!(
        !list.items.is_empty() && list.items.len() <= 4096,
        "Invalid equation size"
    );
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equations_render_offline() {
        for tex in [
            r"\frac{\alpha}{\mathbb{R}}+\sum_{i=1}^n i",
            r"\begin{aligned}a&=b\\c&=d\end{aligned}",
            r"\begin{pmatrix}1&2\\3&4\end{pmatrix}",
            r"p_{\text{simple}} \sim p_{\text{data}}",
            r"dX_t = u_t^{\text{ref}}(X_t|z)\,dt,\quad \quad X_0 \sim p_{\text{simple}}.",
            r"\sqrt{1+x^2}",
        ] {
            let eq = render(tex, true).unwrap_or_else(|err| panic!("{tex}: {err}"));
            assert!(eq.alpha.contains(&255), "{tex}");
            assert!(eq.baseline > 0 && eq.baseline < eq.height as i32, "{tex}");
        }
        let sum = r"\sum_{i=1}^n i";
        assert!(render(sum, true).unwrap().height > render(sum, false).unwrap().height);
    }

    #[test]
    fn invalid_equations_fall_back_to_source() {
        for tex in [
            r"\input{file}",
            r"\frac{1}",
            r"\unknowncommand",
            "",
            &"x".repeat(4097),
        ] {
            assert!(render(tex, false).is_err(), "{tex}");
        }
    }
}

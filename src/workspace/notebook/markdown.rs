//! Notebook math is parsed alongside Markdown, so code spans and fences stay literal.
use super::typography;
use gpui::{
    App, Image, ImageFormat, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div, img,
};
use gpui_component::{
    ActiveTheme,
    text::{
        InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
        MarkdownPlugin, TextView, markdown_ast::Node,
    },
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

pub(super) fn markdown_view(id: &'static str, source: SharedString, cx: &App) -> TextView {
    let ink = u32::from(gpui::Rgba::from(cx.theme().foreground)) >> 8;
    let extensions = MarkdownExtensions::default()
        .plugin(Math { block: false, ink })
        .plugin(Math { block: true, ink })
        .parser_revision(ink.into());
    crate::workspace::hover_popup::markdown_view(id, source, cx).markdown_extensions(extensions)
}

struct Math {
    block: bool,
    ink: u32,
}

#[derive(Clone)]
struct Formula {
    image: Arc<Image>,
    // Dimensions in em, including the ink above the alphabetic baseline.
    width: f32,
    height: f32,
    ascent: f32,
}

// Markdown probes inline nodes before parsing them, and a virtualized cell
// can be parsed again when it returns to view. Keep a small, bounded cache.
struct Cached {
    tex: String,
    display: bool,
    ink: u32,
    formula: Option<Formula>,
}

fn cached_formula(tex: &str, display: bool, ink: u32) -> Option<Formula> {
    static CACHE: Mutex<VecDeque<Cached>> = Mutex::new(VecDeque::new());
    if tex.trim().is_empty() || tex.len() > 8192 {
        return None;
    }
    if let Some(hit) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|item| item.display == display && item.ink == ink && item.tex == tex)
    {
        return hit.formula.clone();
    }
    let formula = typeset(tex, display, ink);
    if formula
        .as_ref()
        .is_none_or(|eq| eq.image.bytes().len() <= 64 * 1024)
    {
        let mut cache = CACHE.lock().unwrap();
        cache.truncate(127);
        cache.push_front(Cached {
            tex: tex.to_owned(),
            display,
            ink,
            formula: formula.clone(),
        });
    }
    formula
}

fn typeset(tex: &str, display: bool, ink: u32) -> Option<Formula> {
    let result = mathra::convert(
        tex,
        &mathra::Options {
            display,
            strict: true,
            ..Default::default()
        },
    )
    .ok()?;
    let doc = roxmltree::Document::parse(&result.svg).ok()?;
    let root = doc.root_element();
    let em = |name| {
        root.attribute(name)?
            .strip_suffix("em")?
            .parse::<f32>()
            .ok()
    };
    let width = em("width")?;
    let height = em("height")?;
    if !(0.0 < width && width <= 128. && 0.0 < height && height <= 64.) {
        return None;
    }
    let view = root.attribute("viewBox")?;
    let mut coords = view.split_whitespace();
    let top = coords.nth(1)?.parse::<f32>().ok()?;
    let view_height = coords.nth(1)?.parse::<f32>().ok()?;
    let ascent = -top * height / view_height;
    if !ascent.is_finite() {
        return None;
    }
    // GPUI rasterizes SVG at its intrinsic size. Keep extra resolution for
    // Retina displays and bound the decoded size of very wide equations.
    let scale = 48_f32
        .min(4096. / width.max(height))
        .min((4_000_000. / (width * height)).sqrt());
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}" width="{}" height="{}">"#,
        width * scale,
        height * scale
    );
    // Only the glyph definitions and drawing are needed. Text selection
    // and accessibility belong to the Markdown node.
    for child in root
        .children()
        .filter(|n| matches!(n.tag_name().name(), "defs" | "g"))
    {
        svg.push_str(&result.svg[child.range()]);
    }
    svg.push_str("</svg>");
    let bytes = svg
        .replace("currentColor", &format!("#{ink:06x}"))
        .into_bytes();
    Some(Formula {
        image: Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)),
        width,
        height,
        ascent,
    })
}

impl MarkdownPlugin for Math {
    fn name(&self) -> &str {
        if self.block {
            "display-math"
        } else {
            "inline-math"
        }
    }

    fn is_block(&self) -> bool {
        self.block
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let source = cx.node_source(node)?;
        let tex = match node {
            Node::Math(math) if self.block => {
                if !source.trim_end().ends_with("$$") {
                    return Some(
                        MarkdownNode::new(self.name().to_owned(), None::<Formula>)
                            .text(source.to_owned()),
                    );
                }
                &math.value
            }
            // A standalone $$...$$ on one line is parsed as a paragraph.
            Node::Paragraph(p) if self.block && source.starts_with("$$") => {
                let [Node::InlineMath(math)] = p.children.as_slice() else {
                    return None;
                };
                &math.value
            }
            Node::InlineMath(math) if !self.block => {
                // Don't consume the dollars in prices like "$5 and $10".
                if !source.starts_with("$$") && (source.ends_with(" $") || source.starts_with("$ "))
                {
                    return None;
                }
                &math.value
            }
            _ => return None,
        };
        let formula = cached_formula(tex, self.block || source.starts_with("$$"), self.ink);
        Some(MarkdownNode::new(self.name().to_owned(), formula).text(source.to_owned()))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(Some(eq)) = node.data::<Option<Formula>>() else {
            return node.as_text().to_owned().into_any_element();
        };
        let em = typography::interface(cx);
        div()
            .debug_selector(|| "display-math".into())
            .w_full()
            .flex()
            .justify_center()
            .py_2()
            .child(
                img(eq.image.clone())
                    .w(em * eq.width)
                    .max_w_full()
                    .aspect_ratio(eq.width / eq.height),
            )
            .into_any_element()
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let Some(eq) = node.data::<Option<Formula>>()? else {
            return Some(InlineElement::new(node.as_text().to_owned()));
        };
        let em = context.font_size();
        Some(
            InlineElement::new(
                img(eq.image.clone())
                    .debug_selector(|| "inline-math".into())
                    .w(em * eq.width)
                    .h(em * eq.height),
            )
            .with_baseline(em * eq.ascent),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_layout_and_cache_follow_style_and_theme() {
        let tex = r"\frac{\alpha}{\beta}";
        let inline = cached_formula(tex, false, 0x123456).unwrap();
        assert!(inline.ascent > 0. && inline.ascent < inline.height);
        assert!(Arc::ptr_eq(
            &inline.image,
            &cached_formula(tex, false, 0x123456).unwrap().image
        ));
        assert!(cached_formula(tex, true, 0x123456).unwrap().height > inline.height);
        let other = cached_formula(tex, false, 0xabcdef).unwrap();
        assert!(
            std::str::from_utf8(other.image.bytes())
                .unwrap()
                .contains("#abcdef")
        );
        assert!(typeset(r"\begin{aligned}a&=b\\c&=d\end{aligned}", true, 0).is_some());
        assert!(typeset(r"\begin{pmatrix}a&b\\c&d\end{pmatrix}", true, 0).is_some());
        assert!(typeset(r"\badcommand{x}", false, 0).is_none());
    }
}

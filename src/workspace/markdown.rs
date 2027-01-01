use super::typography;
use crate::notebook::math;
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderImage, SharedString,
    StyleRefinement, Styled, Window, div, img, prelude::FluentBuilder, rems,
};
use gpui_component::{
    ActiveTheme,
    text::{
        InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
        TextView, TextViewStyle, markdown_ast::Node,
    },
};
use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

pub(super) fn markdown_view(id: &'static str, source: SharedString, cx: &App) -> TextView {
    super::hover_popup::markdown_view(id, source, cx)
        .plugin(Math::Inline)
        .plugin(Math::Display)
}

// Match GPUI's Markdown heading scale in both the preview and editable source.
pub(super) fn heading_size(level: u8, base: gpui::Pixels) -> gpui::Pixels {
    base * match level {
        1 => 1.8,
        2 => 4. / 3.,
        3 => 17. / 15.,
        4 => 1.,
        5 => 14. / 15.,
        _ => 13. / 15.,
    }
}

/// Each row must supply a unique parent element ID for the text view's state.
pub(super) fn preview(source: SharedString, cx: &App) -> TextView {
    let size = typography::editor(cx);
    let style = TextViewStyle::default()
        .heading_font_size(move |level, _| heading_size(level, size))
        .paragraph_gap(rems(0.))
        .code_block(StyleRefinement::default().py_0().text_size(size))
        .table_cell(StyleRefinement::default().py_0());
    TextView::markdown("markdown-preview", source)
        .style(style)
        .text_size(size)
        .py_0()
        .selectable(false)
        .scrollable(false)
        .code_block_actions(|_, _, _| gpui::Empty)
        .image_source(|_| gpui::ImageSource::Custom(Arc::new(|_, _| None)))
        .on_link_click(|_, _, _, _| {})
        .plugin(Math::Inline)
        .plugin(Math::PreviewDisplay)
}

#[derive(Clone, PartialEq)]
struct Formula {
    tex: SharedString,
    mode: MathMode,
}

#[derive(Clone, Copy, PartialEq)]
enum MathMode {
    Inline,
    Display,
    Editing,
}

#[derive(Clone)]
struct Picture {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
    baseline: f32,
}

#[derive(Default)]
struct Cache {
    queue: VecDeque<Request>,
    ready: VecDeque<Entry>,
    bytes: usize,
}
impl gpui::Global for Cache {}

struct Request {
    formula: Formula,
    views: HashSet<gpui::EntityId>,
}

struct Entry {
    formula: Formula,
    equation: Option<math::Equation>,
    tinted: Option<(Ink, Picture)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Ink {
    foreground: u32,
    error: u32,
}

impl Ink {
    fn pixel(self, alpha: u8, error: u8) -> image::Rgba<u8> {
        let [r, g, b, _] = self.foreground.to_be_bytes();
        if error == 0 {
            return image::Rgba([b, g, r, alpha]);
        }
        let [er, eg, eb, _] = self.error.to_be_bytes();
        let mix = |normal: u8, marked: u8| {
            ((normal as u16 * alpha.saturating_sub(error) as u16 + marked as u16 * error as u16)
                / alpha.max(1) as u16) as u8
        };
        image::Rgba([mix(b, eb), mix(g, eg), mix(r, er), alpha])
    }
}

impl Entry {
    fn picture(&mut self, color: Ink) -> Option<Picture> {
        let eq = self.equation.as_ref()?;
        if let Some((ink, picture)) = &self.tinted
            && *ink == color
        {
            return Some(picture.clone());
        }
        let pixels = image::RgbaImage::from_fn(eq.width, eq.height, |x, y| {
            let i = (y * eq.width + x) as usize;
            color.pixel(eq.alpha[i], eq.error_alpha.get(i).copied().unwrap_or(0))
        });
        let pic = Picture {
            image: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
            width: eq.width as f32 / math::EM,
            height: eq.height as f32 / math::EM,
            baseline: eq.baseline as f32 / math::EM,
        };
        self.tinted = Some((color, pic.clone()));
        Some(pic)
    }
}

fn picture(formula: &Formula, window: &Window, cx: &mut App) -> Option<Picture> {
    let color = Ink {
        foreground: u32::from(gpui::Rgba::from(cx.theme().foreground)),
        error: u32::from(gpui::Rgba::from(cx.theme().red)),
    };
    let cache = cx.default_global::<Cache>();
    if let Some(hit) = cache
        .ready
        .iter_mut()
        .find(|entry| &entry.formula == formula)
    {
        let old = hit
            .tinted
            .as_ref()
            .filter(|(ink, _)| *ink != color)
            .map(|(_, p)| p.image.clone());
        let picture = hit.picture(color);
        if let Some(image) = old {
            cx.drop_image(image, None);
        }
        return picture;
    }
    let view = window.current_view();
    if let Some(request) = cache.queue.iter_mut().find(|req| &req.formula == formula) {
        request.views.insert(view);
        return None;
    }
    if cache.queue.len() >= 128 {
        return None;
    }
    cache.queue.push_back(Request {
        formula: formula.clone(),
        views: HashSet::from([view]),
    });
    // Coalesce requests from the same redraw, keeping layout and rasterization
    // off the UI thread even for large Markdown cells.
    if cache.queue.len() == 1 {
        cx.spawn(async move |cx| {
            loop {
                let batch: Vec<_> = cx.update(|cx| {
                    cx.global::<Cache>()
                        .queue
                        .iter()
                        .take(64)
                        .map(|r| r.formula.clone())
                        .collect()
                });
                if batch.is_empty() {
                    break;
                }
                let results = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .into_iter()
                            .map(|f| {
                                std::panic::catch_unwind(|| match f.mode {
                                    MathMode::Editing => math::render_editing(&f.tex),
                                    mode => math::render(&f.tex, mode == MathMode::Display).ok(),
                                })
                                .ok()
                                .flatten()
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let drained = cx.update(|cx| {
                    let cache = cx.global_mut::<Cache>();
                    let mut views = HashSet::new();
                    for result in results {
                        let request = cache.queue.pop_front().unwrap();
                        views.extend(request.views);
                        cache.bytes += result.as_ref().map_or(0, math::Equation::bytes);
                        cache.ready.push_back(Entry {
                            formula: request.formula,
                            equation: result,
                            tinted: None,
                        });
                    }
                    let mut stale = vec![];
                    while cache.ready.len() > 256 || cache.bytes > 12 * 1024 * 1024 {
                        let old = cache.ready.pop_front().unwrap();
                        cache.bytes -= old.equation.as_ref().map_or(0, math::Equation::bytes);
                        if let Some((_, pic)) = old.tinted {
                            stale.push(pic.image);
                        }
                    }
                    let drained = cache.queue.is_empty();
                    for image in stale {
                        cx.drop_image(image, None);
                    }
                    for view in views {
                        cx.notify(view);
                    }
                    drained
                });
                if drained {
                    break;
                }
            }
        })
        .detach();
    }
    None
}

pub(super) fn editing_equation(
    row: usize,
    source: &str,
    previous_height: gpui::Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement> {
    let tex = source.trim().strip_prefix("$$")?.strip_suffix("$$")?.trim();
    if !math::supported(tex) || tex.contains("$$") {
        return None;
    }
    let formula = Formula {
        tex: tex.to_owned().into(),
        mode: MathMode::Editing,
    };
    // Retain just a cache key for this block, scoped to its editing session.
    // Looking up the image again also respects theme changes during an error.
    let equation = window.with_global_id(("equation-history", row).into(), |id, window| {
        window.with_element_state::<Option<Formula>, _>(id, |last, window| {
            if let Some(eq) = picture(&formula, window, cx) {
                return (Some(eq), Some(formula.clone()));
            }
            let last = last.flatten();
            let fallback = last.as_ref().and_then(|f| picture(f, window, cx));
            (fallback, last)
        })
    });
    if let Some(eq) = equation {
        return Some(display_picture(eq, true, cx).into_any_element());
    }
    // Keep the next paragraph still between a keystroke and the new raster.
    cx.global::<Cache>()
        .queue
        .iter()
        .any(|req| req.formula == formula)
        .then(|| div().h(previous_height).into_any_element())
}

fn display_picture(eq: Picture, preview: bool, cx: &App) -> impl IntoElement {
    let em = if preview {
        typography::editor(cx)
    } else {
        typography::interface(cx)
    };
    div()
        .debug_selector(|| "display-math".into())
        .w_full()
        .flex()
        .justify_center()
        .when(!preview, |d| d.py_2())
        .child(
            img(eq.image)
                .w(em * eq.width)
                .max_w_full()
                .aspect_ratio(eq.width / eq.height),
        )
}

enum Math {
    Inline,
    Display,
    PreviewDisplay,
}
impl MarkdownPlugin for Math {
    fn name(&self) -> &str {
        if self.is_block() {
            "display-math"
        } else {
            "inline-math"
        }
    }
    fn is_block(&self) -> bool {
        !matches!(self, Self::Inline)
    }
    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let source = cx.node_source(node)?;
        let tex = match node {
            Node::Math(math) if self.is_block() && source.trim_end().ends_with("$$") => &math.value,
            Node::Paragraph(p) if self.is_block() && source.starts_with("$$") => {
                let [Node::InlineMath(math)] = p.children.as_slice() else {
                    return None;
                };
                &math.value
            }
            Node::InlineMath(math) if !self.is_block() => {
                if source.ends_with(" $") || source.starts_with("$ ") {
                    return None;
                }
                &math.value
            }
            _ => return None,
        };
        if !math::supported(tex) {
            return None;
        }
        let formula = Formula {
            tex: tex.clone().into(),
            mode: if self.is_block() || source.starts_with("$$") {
                MathMode::Display
            } else {
                MathMode::Inline
            },
        };
        Some(MarkdownNode::new(self.name().to_owned(), formula).text(source.to_owned()))
    }
    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(eq) = node.data::<Formula>().and_then(|f| picture(f, window, cx)) else {
            return node.as_text().to_owned().into_any_element();
        };
        display_picture(eq, matches!(self, Self::PreviewDisplay), cx).into_any_element()
    }
    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let Some(eq) = picture(node.data::<Formula>()?, window, cx) else {
            return Some(InlineElement::new(node.as_text().to_owned()));
        };
        let em = context.font_size();
        Some(
            InlineElement::new(
                img(eq.image)
                    .debug_selector(|| "inline-math".into())
                    .w(em * eq.width)
                    .h(em * eq.height),
            )
            .with_baseline(em * eq.baseline),
        )
    }
}

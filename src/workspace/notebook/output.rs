use super::{Notebook, typography};
use crate::{
    notebook::multiline,
    workspace::{hover_popup::markdown_view, terminal},
};
use gpui::{App, AppContext, Context, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui::{InteractiveElement, StyledImage};
use gpui_component::ActiveTheme;
use serde_json::Value;
use std::sync::Arc;

pub(super) enum Output {
    Stream(SharedString, bool),
    Text(SharedString, bool),
    Markdown(SharedString),
    Image(gpui::Entity<Bitmap>),
}

pub(super) struct Bitmap(Option<(Arc<gpui::RenderImage>, u32, u32)>);

impl Output {
    pub(super) fn new(data: &Value, cx: &mut Context<Notebook>) -> Self {
        let bundle = &data["data"];
        if let Some(encoded) =
            multiline(&bundle["image/png"]).or_else(|| multiline(&bundle["image/jpeg"]))
            && encoded.len() <= 16 * 1024 * 1024
        {
            let bitmap = cx.new(|cx: &mut Context<Bitmap>| {
                cx.on_release(|this, cx| {
                    if let Some((image, _, _)) = this.0.take() {
                        cx.drop_image(image, None);
                    }
                })
                .detach();
                Bitmap(None)
            });
            let target = bitmap.downgrade();
            cx.spawn(async move |book, cx| {
                let decoded = cx
                    .background_executor()
                    .spawn(async move { terminal::decode_bitmap(encoded.trim().as_bytes()) })
                    .await;
                if target.update(cx, |bitmap, _| bitmap.0 = decoded).is_ok() {
                    let _ = book.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
            return Self::Image(bitmap);
        }
        if let Some(text) = multiline(&bundle["text/markdown"]) {
            return Self::Markdown(text.into());
        }
        let error = data["output_type"] == "error";
        let text = if error {
            data["traceback"]
                .as_array()
                .filter(|a| !a.is_empty())
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_else(|| {
                    format!(
                        "{}: {}",
                        data["ename"].as_str().unwrap_or_default(),
                        data["evalue"].as_str().unwrap_or_default()
                    )
                })
        } else {
            multiline(&data["text"])
                .or_else(|| multiline(&bundle["text/plain"]))
                .unwrap_or_default()
        };
        if data["output_type"] == "stream" {
            Self::Stream(text.into(), data["name"] == "stderr")
        } else {
            Self::Text(text.into(), error)
        }
    }

    pub(super) fn render_all(outputs: &[Self], cx: &App) -> Vec<gpui::Stateful<gpui::Div>> {
        // A kernel can split a single line across multiple stream messages.
        let mut rows = Vec::new();
        let mut index = 0;
        for group in
            outputs.chunk_by(|a, b| matches!((a,b), (Self::Stream(_,x),Self::Stream(_,y)) if x==y))
        {
            let last = index + group.len() == outputs.len();
            let element = match group {
                [single] => single.render(last, cx),
                [Self::Stream(_, err), ..] => {
                    let mut text = String::new();
                    for part in group {
                        if let Self::Stream(chunk, _) = part {
                            text.push_str(chunk);
                        }
                    }
                    Self::Text(text.into(), *err).render(last, cx)
                }
                _ => unreachable!(),
            };
            rows.push(div().id(index).child(element));
            index += group.len();
        }
        rows
    }

    fn render(&self, last: bool, cx: &App) -> gpui::AnyElement {
        match self {
            Self::Markdown(text) => {
                markdown_view("output-markdown", text.clone(), cx).into_any_element()
            }
            Self::Stream(text, err) | Self::Text(text, err) => {
                let default = if *err {
                    cx.theme().red
                } else {
                    cx.theme().foreground
                };
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(typography::editor(cx))
                    .text_color(default)
                    .children(ansi(text, last, default, cx))
                    .into_any_element()
            }
            Self::Image(bitmap) => {
                let Some((image, w, h)) = &bitmap.read(cx).0 else {
                    return div().into_any_element();
                };
                gpui::img(image.clone())
                    .w(px(*w as f32))
                    .max_w_full()
                    .aspect_ratio(*w as f32 / *h as f32)
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element()
            }
        }
    }
}

// Keep the original ANSI bytes for saving. Resolve color runs against the live theme.
fn ansi(text: &str, last: bool, default: gpui::Hsla, cx: &App) -> Option<gpui::StyledText> {
    let mut plain = String::new();
    let mut styles = Vec::new();
    let mut fg = vt100::Color::Default;
    let mut bold = false;
    for (i, part) in text.split("\x1b[").enumerate() {
        let mut body = part;
        if i > 0
            && let Some(end) = part.find(|ch: char| ch.is_ascii_alphabetic())
        {
            body = &part[end + 1..];
            if part.as_bytes()[end] == b'm' {
                let mut codes = part[..end]
                    .split(';')
                    .map(|n| n.parse::<u8>().unwrap_or_default());
                while let Some(code) = codes.next() {
                    match code {
                        0 => {
                            fg = vt100::Color::Default;
                            bold = false;
                        }
                        1 => bold = true,
                        22 => bold = false,
                        30..=37 => fg = vt100::Color::Idx(code - 30),
                        90..=97 => fg = vt100::Color::Idx(code - 90 + 8),
                        39 => fg = vt100::Color::Default,
                        38 | 48 => {
                            let color = match codes.next() {
                                Some(5) => vt100::Color::Idx(codes.next().unwrap_or_default()),
                                Some(2) => vt100::Color::Rgb(
                                    codes.next().unwrap_or_default(),
                                    codes.next().unwrap_or_default(),
                                    codes.next().unwrap_or_default(),
                                ),
                                _ => vt100::Color::Default,
                            };
                            if code == 38 {
                                fg = color;
                            }
                        }
                        _ => (),
                    }
                }
            }
        }
        if body.is_empty() {
            continue;
        }
        let start = plain.len();
        plain.push_str(body);
        styles.push((
            start..plain.len(),
            gpui::HighlightStyle {
                color: Some(terminal::ansi_color(fg, default, cx)),
                font_weight: bold.then_some(gpui::FontWeight::BOLD),
                ..Default::default()
            },
        ));
    }
    // The next output block already starts on a fresh line. At the end of
    // the cell, defer all line breaks, including those before an ANSI reset.
    let visible = if last {
        plain.trim_end_matches(['\r', '\n'])
    } else {
        plain
            .strip_suffix("\r\n")
            .or_else(|| plain.strip_suffix('\n'))
            .unwrap_or(&plain)
    };
    if last && visible.is_empty() {
        return None;
    }
    plain.truncate(visible.len());
    styles.retain(|(range, _)| range.start < plain.len());
    if let Some((range, _)) = styles.last_mut() {
        range.end = plain.len();
    }
    Some(gpui::StyledText::new(plain).with_highlights(styles))
}

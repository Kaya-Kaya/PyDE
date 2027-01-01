use super::Terminal;
use gpui::{ClipboardItem, Context, KeyDownEvent, Keystroke, ScrollEvent, Window};

fn encode(key: &Keystroke, application: bool) -> Option<String> {
    let mods = key.modifiers;
    if mods.platform {
        return None;
    }
    let name = key.key.as_str();
    let sequence = match name {
        "enter" => "\r",
        "escape" => "\x1b",
        "backspace" => "\x7f",
        "delete" => "\x1b[3~",
        "tab" if mods.shift => "\x1b[Z",
        "tab" => "\t",
        "space" if mods.control => "\0",
        "space" => " ",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "insert" => "\x1b[2~",
        "up" | "down" | "left" | "right" | "home" | "end" => {
            let suffix = match name {
                "up" => 'A',
                "down" => 'B',
                "right" => 'C',
                "left" => 'D',
                "home" => 'H',
                _ => 'F',
            };
            let modifier =
                1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.control);
            return Some(if modifier > 1 {
                format!("\x1b[1;{modifier}{suffix}")
            } else {
                format!("\x1b{}{suffix}", if application { 'O' } else { '[' })
            });
        }
        "f1" => "\x1bOP",
        "f2" => "\x1bOQ",
        "f3" => "\x1bOR",
        "f4" => "\x1bOS",
        "f5" => "\x1b[15~",
        "f6" => "\x1b[17~",
        "f7" => "\x1b[18~",
        "f8" => "\x1b[19~",
        "f9" => "\x1b[20~",
        "f10" => "\x1b[21~",
        "f11" => "\x1b[23~",
        "f12" => "\x1b[24~",
        _ if mods.control && !mods.alt && name.len() == 1 => {
            let byte = name.as_bytes()[0].to_ascii_uppercase();
            return (b'@'..=b'_')
                .contains(&byte)
                .then(|| char::from(byte & 31).to_string());
        }
        _ => match &key.key_char {
            Some(text) if !text.is_empty() => text,
            _ if name.chars().count() == 1 && !mods.control => name,
            _ => return None,
        },
    };
    Some(if mods.alt && key.key_char.is_none() {
        format!("\x1b{sequence}")
    } else {
        sequence.to_owned()
    })
}

impl Terminal {
    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let clipboard = key.modifiers.platform || (key.modifiers.control && key.modifiers.shift);
        let screen = self.parser.screen();
        let text = match key.key.as_str() {
            "c" if clipboard => {
                if let Some((a, b)) = self.selection {
                    let (start, end) = (a.min(b), a.max(b));
                    if start != end {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            super::images::selection_text(
                                screen.contents_between(start.0, start.1, end.0, end.1),
                            ),
                        ));
                    }
                }
                cx.stop_propagation();
                return;
            }
            "v" if clipboard => {
                let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                    return;
                };
                let text = text.replace("\r\n", "\n").replace('\n', "\r");
                if screen.bracketed_paste() {
                    format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
                } else {
                    text
                }
            }
            _ => {
                let Some(text) = encode(key, screen.application_cursor()) else {
                    return;
                };
                text
            }
        };
        cx.stop_propagation();
        self.selection = None;
        self.reset_blink();
        self.parser.screen_mut().set_scrollback(0);
        if let Some(session) = &self.session {
            self.startup.record(&text);
            session.send(text.into_bytes());
        }
        cx.notify();
    }

    pub(super) fn scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = window.line_height();
        self.scroll_delta += event.delta.pixel_delta(line).y / line;
        let rows = self.scroll_delta.trunc() as isize;
        self.scroll_delta -= rows as f32;
        if rows != 0 {
            let screen = self.parser.screen_mut();
            screen.set_scrollback(screen.scrollback().saturating_add_signed(rows));
            self.selection = None;
            cx.notify();
        }
        cx.stop_propagation();
    }
}

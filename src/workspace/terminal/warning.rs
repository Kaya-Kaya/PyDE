use super::Exited;
use crate::{icons::Icon, settings::Settings, workspace::typography};
use gpui::{App, AppContext, ParentElement, Styled, Window, div};
use gpui_component::{ActiveTheme, WindowExt, checkbox::Checkbox};

// Track submission, not the command text. Shell startup output isn't user input.
#[derive(Default)]
pub(super) struct Startup {
    pending: bool,
    finished: bool,
}

impl Startup {
    pub fn is_early(&self) -> bool {
        !self.finished
    }

    pub fn record(&mut self, text: &str) {
        if self.finished {
            return;
        }
        if let Some(paste) = text.strip_prefix("\x1b[200~") {
            self.pending |= !paste.trim_end_matches("\x1b[201~").trim().is_empty();
            return;
        }
        if text.starts_with('\x1b') {
            self.pending |= matches!(text, "\x1b[A" | "\x1bOA");
            return;
        }
        for ch in text.chars() {
            match ch {
                '\x04' => self.finished = true,
                '\r' | '\n' if self.pending => self.finished = true,
                '\x03' | '\x15' => self.pending = false,
                _ if !ch.is_control() && !ch.is_whitespace() => self.pending = true,
                _ => (),
            }
        }
    }
}

impl Exited {
    pub(in crate::workspace) fn warn_if_needed(&self, window: &mut Window, cx: &mut App) {
        if !self.early || !cx.global::<Settings>().warn_on_early_exit {
            return;
        }
        let message = format!(
            "{} exited with code {} before the first command.",
            self.shell, self.code
        );
        let suppress = cx.new(|_| false);
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let checked = *suppress.read(cx);
            let toggle = suppress.clone();
            let save = suppress.clone();
            dialog
                .title(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(typography::interface(cx))
                        .child(Icon::Warning.medium().text_color(cx.theme().yellow))
                        .child("Terminal exited unexpectedly"),
                )
                .description(
                    div()
                        .text_size(typography::interface(cx))
                        .child(message.clone()),
                )
                .child(
                    Checkbox::new("suppress-early-exit")
                        .label("Do not show again")
                        .checked(checked)
                        .on_click(move |value, window, cx| {
                            toggle.update(cx, |state, _| *state = *value);
                            window.refresh();
                        }),
                )
                .show_cancel(false)
                .on_ok(move |_, _, cx| {
                    if *save.read(cx)
                        && let Err(err) = Settings::disable_early_exit_warning(cx)
                    {
                        eprintln!("Cannot save terminal settings: {err}");
                    }
                    true
                })
        });
    }
}

#[test]
fn early_exit_distinguishes_submission_from_typing_and_eof() {
    for (input, early) in [
        ("", true),
        ("\r", true),
        ("pwd", true),
        ("pwd\r", false),
        ("exit\n", false),
        ("\x04", false),
        ("pwd\x03\r", true),
    ] {
        let mut startup = Startup::default();
        startup.record(input);
        assert_eq!(startup.is_early(), early, "{input:?}");
    }
}

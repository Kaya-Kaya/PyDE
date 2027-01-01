//! Run and Debug share the same selected project configuration.
mod editor;
mod fields;

use super::{Workspace, typography};
use crate::{
    icons::Icon,
    project::runs::{CURRENT, Launch, Profiles},
};
use gpui::{
    App, Context, Entity, InteractiveElement, IntoElement, ParentElement, PromptLevel, Styled,
    Window, div, prelude::FluentBuilder,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

pub(super) fn selector(profiles: &Entity<Profiles>, cx: &Context<Workspace>) -> impl IntoElement {
    let profiles = profiles.clone();
    let active = profiles
        .read(cx)
        .active
        .as_deref()
        .unwrap_or(CURRENT)
        .to_owned();
    let font = typography::secondary(cx);
    Button::new("run-configurations")
        .ghost()
        .compact()
        .debug_selector(|| "run-configurations".into())
        .accessibility_label(format!("Run configuration: {active}"))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_size(font)
                .child(div().max_w(font * 8.).truncate().child(active))
                .child(Icon::Down.small()),
        )
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |mut menu, _, cx| {
            let state = profiles.read(cx);
            menu = menu
                .min_w(font * 16.)
                .max_w(font * 30.)
                .max_h(font * 25.)
                .scrollable(true);
            for name in std::iter::once(None).chain(state.run.iter().map(|p| Some(p.name.clone())))
            {
                let selected = name == state.active;
                let title = name.as_deref().unwrap_or(CURRENT).to_owned();
                let label = title.clone();
                let profiles = profiles.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(typography::interface(cx))
                            .child(
                                Icon::Check
                                    .compact()
                                    .when(!selected, |icon| icon.invisible()),
                            )
                            .child(div().min_w_0().truncate().child(label.clone()))
                    })
                    .accessibility_label(title)
                    .on_click(move |_, window, cx| {
                        if selected {
                            return;
                        }
                        let result = profiles.update(cx, |state, cx| {
                            let result = state.select(name.clone());
                            cx.notify();
                            result
                        });
                        if let Err(err) = result {
                            report(err, window, cx);
                        }
                    }),
                );
            }
            menu = menu.separator();
            let index = state
                .run
                .iter()
                .position(|p| Some(&p.name) == state.active.as_ref());
            for (title, edit) in std::iter::once(("New Configuration…", None))
                .chain(index.map(|i| ("Edit Configuration…", Some(i))))
            {
                let profiles = profiles.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        div().text_size(typography::interface(cx)).child(title)
                    })
                    .accessibility_label(title)
                    .on_click(move |_, _, cx| {
                        let profiles = profiles.clone();
                        cx.defer(move |cx| editor::open(profiles, edit, cx));
                    }),
                );
            }
            menu
        })
}

fn report(error: anyhow::Error, window: &mut Window, cx: &mut App) {
    let _ = window.prompt(
        PromptLevel::Warning,
        "Run configuration",
        Some(&format!("{error:#}")),
        &["OK"],
        cx,
    );
}

impl Workspace {
    pub(super) fn launch_selected(
        &mut self,
        debug: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profiles) = self.profiles.clone() else {
            return self.start_run(debug, Launch::default(), window, cx);
        };
        let state = profiles.read(cx);
        let Some(profile) = state.current() else {
            return self.start_run(debug, Launch::default(), window, cx);
        };
        let Some(tabs) = self.tabs.as_ref().and_then(|tabs| tabs.upgrade()) else {
            return;
        };
        if !tabs.read(cx).runs_trusted() {
            let profile = profile.clone();
            let detail = format!(
                "{}\n\nConfigurations can execute commands and load environment files. Review .pyde/project.toml before trusting this project. {} will remember your approval on this machine.\n\nSelected: {}",
                state.root.display(),
                crate::APP_TITLE,
                profile.name
            );
            let confirm = if debug {
                "Trust and Debug"
            } else {
                "Trust and Run"
            };
            let answer = window.prompt(
                PromptLevel::Warning,
                "Trust this project's run configurations?",
                Some(&detail),
                &["Cancel", confirm],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                if matches!(answer.await, Ok(1)) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.run_task.is_none()
                            && this.profiles.as_ref() == Some(&profiles)
                            && profiles.read(cx).current() == Some(&profile)
                        {
                            if let Err(error) =
                                tabs.update(cx, |tabs, cx| tabs.trust_runs(&profiles.read(cx).root))
                            {
                                return report(error, window, cx);
                            }
                            this.launch_selected(debug, window, cx);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        let mut config = match state
            .resolve(profile)
            .and_then(|p| p.launch(&state.root, debug))
        {
            Ok(launch) => launch,
            Err(err) => return report(err, window, cx),
        };
        if let Some(script) = &config.script {
            match script.canonicalize() {
                Ok(path) if Some(&path) == self.document.path.as_ref() => {
                    config.script = Some(path)
                }
                Ok(_) => {
                    // Switch outside this workspace update: activating the target can change focus.
                    if let Some(tabs) = self.tabs.clone() {
                        window.defer(cx, move |window, cx| {
                            if let Ok(Err(err)) = tabs.update(cx, |tabs, cx| {
                                tabs.launch_script(config, debug, window, cx)
                            }) {
                                report(err, window, cx);
                            }
                        });
                    }
                    return;
                }
                Err(err) => {
                    return report(anyhow::anyhow!("{}: {err}", script.display()), window, cx);
                }
            }
        } else if config.module.is_none() && config.entry_point.is_none() && config.shell.is_none()
        {
            config.script = self.document.path.clone();
        }
        self.start_run(debug, config, window, cx);
    }
}

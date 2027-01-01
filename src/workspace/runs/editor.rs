use super::{Profiles, Workspace, fields::FieldList, typography};
use crate::{
    icons::Icon,
    project::runs::{CURRENT, Profile, project_scripts},
    settings::Settings,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions,
    div, prelude::FluentBuilder, px, size,
};
use gpui_component::{
    ActiveTheme, Disableable, IndexPath, Root, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectState},
    switch::Switch,
};

const TARGETS: [&str; 5] = [
    CURRENT,
    "Python script",
    "Python module",
    "Custom command",
    "Entry point",
];

#[derive(Default)]
struct ConfigurationDialog {
    handle: Option<AnyWindowHandle>,
    opening: bool,
}

impl gpui::Global for ConfigurationDialog {}

pub(super) fn open(profiles: Entity<Profiles>, index: Option<usize>, cx: &mut App) {
    let dialog = cx.default_global::<ConfigurationDialog>();
    if dialog.opening {
        return;
    }
    if let Some(handle) = dialog.handle
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    cx.global_mut::<ConfigurationDialog>().opening = true;
    let bounds = Bounds::centered(None, size(px(610.), px(250.)), cx);
    #[cfg(target_os = "macos")]
    let options = gpui_component::TitleBar::window_options();
    #[cfg(not(target_os = "macos"))]
    let options = WindowOptions::default();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: crate::theme::backdrop(cx.global::<Settings>()),
            is_resizable: false,
            ..options
        },
        move |window, cx| {
            window.set_window_title("Run/Debug Configuration");
            crate::theme::follow_system(window, cx);
            let form = cx.new(|cx| Form::new(profiles, index, window, cx));
            cx.new(|cx| Root::new(form, window, cx))
        },
    );
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let dialog = cx.global_mut::<ConfigurationDialog>();
            dialog.opening = false;
            match result {
                Ok(handle) => dialog.handle = Some(handle.into()),
                Err(error) => eprintln!("Run configuration: {error}"),
            }
        });
    })
    .detach();
}

struct Form {
    height: crate::workspace::dialog::Height,
    profiles: Entity<Profiles>,
    index: Option<usize>,
    original: Option<Profile>,
    credential_error: Option<String>,
    kind: Entity<SelectState<SearchableVec<String>>>,
    name: Entity<InputState>,
    targets: [Entity<InputState>; 3],
    entry_point: Entity<SelectState<SearchableVec<String>>>,
    entry_hint: String,
    entries_empty: bool,
    advanced: bool,
    args: Entity<FieldList<1>>,
    inherit_debug: bool,
    debug: Entity<FieldList<1>>,
    interpreter: Entity<FieldList<1>>,
    directory: Entity<InputState>,
    env: Entity<FieldList<2>>,
    files: Entity<FieldList<1>>,
    error: Option<String>,
}

impl Form {
    fn new(
        profiles: Entity<Profiles>,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let height = crate::workspace::dialog::watch(window, cx);
        let original = index.and_then(|i| profiles.read(cx).run.get(i)).cloned();
        let (profile, credential_error) = match original
            .as_ref()
            .map(|p| profiles.read(cx).resolve(p))
            .transpose()
        {
            Ok(profile) => (profile.unwrap_or_default(), None),
            Err(error) => (
                original.clone().unwrap_or_default(),
                Some(format!("{error:#} Reopen the editor to retry.")),
            ),
        };
        let targets = [
            (profile.script, "src/main.py"),
            (profile.module, "myapp.server"),
            (profile.command, "uv run python src/main.py"),
        ];
        let kind = if profile.entry_point.is_some() {
            4
        } else {
            targets
                .iter()
                .position(|(value, _)| value.is_some())
                .map_or(0, |i| i + 1)
        };
        let scripts = project_scripts(&profiles.read(cx).root);
        let entries: Vec<_> = scripts
            .as_ref()
            .ok()
            .into_iter()
            .flat_map(|scripts| scripts.keys())
            .filter(|name| !name.trim().is_empty())
            .cloned()
            .collect();
        let entries_empty = entries.is_empty();
        let selected = profile
            .entry_point
            .as_ref()
            .and_then(|name| entries.iter().position(|key| key == name))
            .map(IndexPath::new);
        let entry_hint = if scripts.is_err() {
            "Could not read [project.scripts] in pyproject.toml".into()
        } else if entries_empty {
            "No scripts defined in [project.scripts]".into()
        } else if let Some(name) = profile.entry_point {
            format!("Missing: {name} — choose a replacement")
        } else {
            "Select an entry point".into()
        };
        let entry_point =
            cx.new(|cx| SelectState::new(SearchableVec::new(entries), selected, window, cx));
        let kind = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(TARGETS.map(String::from).to_vec()),
                Some(IndexPath::new(kind)),
                window,
                cx,
            )
        });
        cx.subscribe(&kind, |_, _, _: &SelectEvent<SearchableVec<String>>, cx| {
            cx.notify()
        })
        .detach();
        let mut input = |value: String, hint: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(hint)
            })
        };
        let name = input(profile.name, "Configuration name");
        let targets = targets.map(|(value, hint)| input(value.unwrap_or_default(), hint));
        let directory = input(
            profile.working_directory.unwrap_or_default(),
            "Project root",
        );
        let mut list = |hint, values: Vec<String>| {
            FieldList::new([hint], values.into_iter().map(|v| ([v], false)), window, cx)
        };
        let args = list("Argument", profile.arguments);
        let inherit_debug = profile.debug_arguments.is_none();
        let debug = list(
            "Debug argument",
            profile.debug_arguments.unwrap_or_default(),
        );
        let interpreter = list("Interpreter argument", profile.interpreter_arguments);
        let files = list("Environment file path", profile.env_files);
        let env = FieldList::new(
            ["Key", "Value"],
            profile
                .environment
                .into_iter()
                .map(|(k, v)| ([k, v], false))
                .chain(
                    profile
                        .private_environment
                        .into_iter()
                        .map(|(k, v)| ([k, v], true)),
                ),
            window,
            cx,
        );
        name.update(cx, |field, cx| field.focus(window, cx));
        Self {
            height,
            profiles,
            index,
            original,
            credential_error,
            kind,
            name,
            targets,
            entry_point,
            entry_hint,
            entries_empty,
            advanced: false,
            args,
            inherit_debug,
            debug,
            interpreter,
            directory,
            env,
            files,
            error: None,
        }
    }

    fn kind(&self, cx: &App) -> usize {
        self.kind
            .read(cx)
            .selected_index(cx)
            .map_or(0, |index| index.row)
    }

    fn profile(&self, cx: &App) -> Result<Profile> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let mut p = Profile {
            name: text(&self.name),
            arguments: self.args.read(cx).strings(cx),
            debug_arguments: (!self.inherit_debug).then(|| self.debug.read(cx).strings(cx)),
            interpreter_arguments: self.interpreter.read(cx).strings(cx),
            env_files: self.files.read(cx).strings(cx),
            ..Default::default()
        };
        match self.kind(cx) {
            0 => (),
            1 => p.script = Some(text(&self.targets[0])),
            2 => p.module = Some(text(&self.targets[1])),
            3 => p.command = Some(text(&self.targets[2])),
            4 => {
                p.entry_point = Some(
                    self.entry_point
                        .read(cx)
                        .selected_value()
                        .cloned()
                        .context("Select an entry point from [project.scripts]")?,
                )
            }
            _ => unreachable!(),
        }
        let directory = text(&self.directory);
        if !directory.is_empty() {
            p.working_directory = Some(directory);
        }
        ensure!(
            p.env_files.iter().all(|path| !path.trim().is_empty()),
            "Enter a path for each environment file or remove the empty row"
        );
        for ([key, value], private) in self.env.read(cx).values(cx) {
            let key = key.trim();
            ensure!(
                !key.is_empty(),
                "Enter a key for each environment variable or remove the empty row"
            );
            ensure!(
                !p.environment.contains_key(key) && !p.private_environment.contains_key(key),
                "Duplicate variable: {key}"
            );
            let variables = if private {
                &mut p.private_environment
            } else {
                &mut p.environment
            };
            variables.insert(key.into(), value);
        }
        Ok(p)
    }

    fn save(&mut self, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.credential_error.is_some() {
            return;
        }
        let result = (!delete)
            .then(|| self.profile(cx))
            .transpose()
            .and_then(|profile| {
                self.profiles.update(cx, |profiles, cx| {
                    if let Some(i) = self.index {
                        ensure!(
                            profiles.run.get(i) == self.original.as_ref(),
                            "This configuration changed. Reopen the editor."
                        );
                    }
                    let result = profiles.edit(self.index, profile);
                    cx.notify();
                    result
                })
            });
        match result {
            Ok(()) => window.remove_window(),
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
            }
        }
    }
}

fn row(label: &'static str, field: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(182.)).flex_shrink_0().child(label))
        .child(div().flex_1().min_w_0().child(field))
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme();
        let pad = colors.font_size + Workspace::window_inset(window);
        let field = |label: &'static str, input: &Entity<InputState>| {
            row(label, Input::new(input).small().aria_label(label))
        };
        let kind = self.kind(cx);
        let frame = div().flex().flex_col().text_size(typography::interface(cx));
        #[cfg(target_os = "macos")]
        let frame = frame.child(crate::workspace::title_bar("Run/Debug Configuration", cx));
        let frame = frame
            .child(
                div()
                    .id("run-options")
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(pad)
                    .py_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(field("Name", &self.name))
                            .child(row(
                                "Target",
                                Select::new(&self.kind)
                                    .small()
                                    .w_full()
                                    .accessibility_label("Target"),
                            ))
                            .when(kind != 0, |d| {
                                d.child(if kind == 4 {
                                    row(
                                        TARGETS[kind],
                                        Select::new(&self.entry_point)
                                            .small()
                                            .w_full()
                                            .accessibility_label("Entry point")
                                            .placeholder(self.entry_hint.clone())
                                            .disabled(self.entries_empty),
                                    )
                                } else {
                                    field(TARGETS[kind], &self.targets[kind - 1])
                                })
                            })
                            .child(
                                div()
                                    .id("advanced-run-options")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .py_2()
                                    .child(Icon::disclosure(self.advanced).compact())
                                    .child("Advanced")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.advanced = !this.advanced;
                                        cx.notify();
                                    })),
                            )
                            .when(self.advanced, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .pl_5()
                                        .child(FieldList::section(&self.args, "Arguments", cx))
                                        .child(row(
                                            "Debug arguments",
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    Switch::new("inherit-debug")
                                                        .checked(self.inherit_debug)
                                                        .on_change(cx.listener(
                                                            |this, value: &bool, _, cx| {
                                                                this.inherit_debug = *value;
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .child("Same as Run"),
                                        ))
                                        .when(!self.inherit_debug, |d| {
                                            d.child(FieldList::section(
                                                &self.debug,
                                                "Debug overrides",
                                                cx,
                                            ))
                                        })
                                        .child(field("Working directory", &self.directory))
                                        .child(FieldList::section(
                                            &self.interpreter,
                                            "Interpreter arguments",
                                            cx,
                                        ))
                                        .child(FieldList::section(
                                            &self.env,
                                            "Environment variables",
                                            cx,
                                        ))
                                        .child(FieldList::section(
                                            &self.files,
                                            "Environment files",
                                            cx,
                                        )),
                                )
                            })
                            .children(
                                self.credential_error
                                    .clone()
                                    .map(|e| div().text_color(colors.red).child(e)),
                            )
                            .children(
                                self.error
                                    .clone()
                                    .map(|e| div().text_color(colors.red).child(e)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(colors.border)
                    .flex()
                    .px(pad)
                    .pb(pad)
                    .pt_3()
                    .gap_2()
                    .when(self.index.is_some(), |d| {
                        d.child(
                            Button::new("delete-profile")
                                .label("Delete")
                                .disabled(self.credential_error.is_some())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.save(true, window, cx)),
                                ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("cancel-profile")
                            .label("Cancel")
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .child(
                        Button::new("save-profile")
                            .primary()
                            .label("Save")
                            .disabled(self.credential_error.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save(false, window, cx)),
                            ),
                    ),
            );
        crate::workspace::dialog::fit(frame, window, cx, &self.height)
    }
}

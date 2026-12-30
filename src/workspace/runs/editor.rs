use super::{Profiles, Workspace, typography};
use crate::{
    project::runs::{CURRENT, Profile},
    settings::Settings,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions,
    div, prelude::FluentBuilder, px, size,
};
use gpui_component::{
    ActiveTheme, IndexPath, Root, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectState},
};

const TARGETS: [&str; 4] = [CURRENT, "Python script", "Python module", "Custom command"];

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
    let bounds = Bounds::centered(None, size(px(610.), px(525.)), cx);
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
    profiles: Entity<Profiles>,
    index: Option<usize>,
    original: Option<Profile>,
    kind: Entity<SelectState<SearchableVec<String>>>,
    name: Entity<InputState>,
    target: Entity<InputState>,
    args: Entity<InputState>,
    debug: Entity<InputState>,
    interpreter: Entity<InputState>,
    directory: Entity<InputState>,
    env: Entity<InputState>,
    files: Entity<InputState>,
    error: Option<String>,
}

fn join(args: &[String]) -> String {
    shlex::try_join(args.iter().map(String::as_str)).unwrap_or_default()
}

impl Form {
    fn new(
        profiles: Entity<Profiles>,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let original = index.and_then(|i| profiles.read(cx).run.get(i)).cloned();
        let profile = original.clone().unwrap_or_default();
        let (kind, target) = match (profile.script, profile.module, profile.command) {
            (Some(s), _, _) => (1, s),
            (_, Some(s), _) => (2, s),
            (_, _, Some(s)) => (3, s),
            _ => (0, String::new()),
        };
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
        let target = input(target, "Script path, module name or command");
        let args = input(join(&profile.arguments), "Optional");
        let debug = input(
            match profile.debug_arguments {
                None => String::new(),
                Some(v) if v.is_empty() => "[]".into(),
                Some(v) => join(&v),
            },
            "Same as Run",
        );
        let interpreter = input(join(&profile.interpreter_arguments), "-X dev");
        let directory = input(
            profile.working_directory.unwrap_or_default(),
            "Project root",
        );
        let env = input(
            join(
                &profile
                    .environment
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>(),
            ),
            "KEY=value OTHER='two words'",
        );
        let files = input(join(&profile.env_files), ".env .env.local");
        name.update(cx, |field, cx| field.focus(window, cx));
        Self {
            profiles,
            index,
            original,
            kind,
            name,
            target,
            args,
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
        let args = |field: &Entity<InputState>| {
            shlex::split(&text(field)).context("Unclosed quote or incomplete escape in arguments")
        };
        let mut p = Profile {
            name: text(&self.name),
            arguments: args(&self.args)?,
            debug_arguments: match text(&self.debug).as_str() {
                "" => None,
                "[]" => Some(vec![]),
                _ => Some(args(&self.debug)?),
            },
            interpreter_arguments: args(&self.interpreter)?,
            env_files: args(&self.files)?,
            ..Default::default()
        };
        let target = text(&self.target);
        match self.kind(cx) {
            1 => p.script = Some(target),
            2 => p.module = Some(target),
            3 => p.command = Some(target),
            _ => (),
        }
        let directory = text(&self.directory);
        if !directory.is_empty() {
            p.working_directory = Some(directory);
        }
        for assignment in args(&self.env)? {
            let (key, value) = assignment
                .split_once('=')
                .context("Use KEY=value for environment variables")?;
            ensure!(
                p.environment.insert(key.into(), value.into()).is_none(),
                "Duplicate variable: {key}"
            );
        }
        Ok(p)
    }

    fn save(&mut self, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        .child(div().w(px(162.)).flex_shrink_0().child(label))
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
        let frame = div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(typography::interface(cx));
        #[cfg(target_os = "macos")]
        let frame = frame.child(crate::workspace::title_bar("Run/Debug Configuration", cx));
        frame.child(div().id("run-options").flex_1().min_h_0().overflow_y_scroll().px(pad).py_4()
            .child(div().flex().flex_col().gap_2()
                .child(field("Name",&self.name))
                .child(row("Target",Select::new(&self.kind).small().w_full().accessibility_label("Target")))
                .when(kind!=0,|d|d.child(field(TARGETS[kind],&self.target)))
                .child(field("Arguments",&self.args))
                .child(field("Debug arguments",&self.debug))
                .child(div().text_size(typography::secondary(cx)).text_color(colors.muted_foreground).child("Leave Debug arguments blank to inherit Run arguments, or enter [] for none."))
                .child(field("Working directory",&self.directory))
                .child(field("Interpreter arguments",&self.interpreter))
                .child(field("Environment variables",&self.env))
                .child(field("Environment files",&self.files))
                .child(div().text_size(typography::secondary(cx)).text_color(colors.muted_foreground).child("Saved in .pyde/project.toml. Use local environment files for secrets."))
                .children(self.error.clone().map(|e|div().text_color(colors.red).child(e)))))
            .child(div().border_t_1().border_color(colors.border).flex().px(pad).pb(pad).pt_3().gap_2()
                .when(self.index.is_some(),|d|d.child(Button::new("delete-profile").label("Delete").on_click(cx.listener(|this,_,window,cx|this.save(true,window,cx)))))
                .child(div().flex_1())
                .child(Button::new("cancel-profile").label("Cancel").on_click(|_,window,_|window.remove_window()))
                .child(Button::new("save-profile").primary().label("Save").on_click(cx.listener(|this,_,window,cx|this.save(false,window,cx)))))
    }
}

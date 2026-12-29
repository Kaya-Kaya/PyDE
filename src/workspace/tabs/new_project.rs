use super::{Tabs, Workspace, typography};
use crate::{
    icons::Icon,
    project::{self, BACKENDS, KINDS, Options, Setup},
    settings::Settings,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Render, StatefulInteractiveElement, Styled, WeakEntity,
    Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use gpui_component::{
    ActiveTheme, Disableable, IndexPath, Root, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectState},
    switch::Switch,
};
use std::path::PathBuf;

type Picker = Entity<SelectState<SearchableVec<String>>>;

impl Tabs {
    pub(super) fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_project {
            return;
        }
        if let Some(handle) = self.project_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        self.opening_project = true;
        let parent = window.window_handle();
        let tabs = cx.weak_entity();
        let location = self
            .projects
            .location
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| dirs::document_dir().filter(|p| p.is_dir()))
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let bounds = Bounds::centered(None, size(px(570.), px(538.)), cx);
        #[cfg(target_os = "macos")]
        let options = gpui_component::TitleBar::window_options();
        #[cfg(not(target_os = "macos"))]
        let options = WindowOptions::default();
        let window_background = crate::theme::backdrop(cx.global::<Settings>());
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_background,
                is_resizable: false,
                ..options
            },
            move |window, cx| {
                crate::theme::follow_system(window, cx);
                window.set_window_title("New Project");
                let view = cx.new(|cx| Form::new(tabs, parent, location, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, _| {
                this.opening_project = false;
                match result {
                    Ok(handle) => this.project_window = Some(handle.into()),
                    Err(err) => eprintln!("New Project: {err}"),
                }
            });
        })
        .detach();
    }
}

struct Form {
    tabs: WeakEntity<Tabs>,
    parent: AnyWindowHandle,
    name: Entity<InputState>,
    location: Entity<InputState>,
    description: Entity<InputState>,
    version: Picker,
    kind: Picker,
    backend: Picker,
    interpreter: Picker,
    choices: Option<project::PythonChoices>,
    uv: bool,
    git: bool,
    advanced: bool,
    pin: bool,
    readme: bool,
    venv: bool,
    busy: bool,
    error: Option<String>,
}

fn picker(items: &[&str], window: &mut Window, cx: &mut Context<Form>) -> Picker {
    let items: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    let state = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(items),
            Some(IndexPath::new(0)),
            window,
            cx,
        )
    });
    cx.subscribe(
        &state,
        |this, _, _: &SelectEvent<SearchableVec<String>>, cx| this.changed(cx),
    )
    .detach();
    state
}

fn selected(state: &Picker, cx: &App) -> String {
    state.read(cx).selected_value().cloned().unwrap_or_default()
}

fn populate(picker: &Picker, values: Vec<String>, window: &mut Window, cx: &mut App) {
    picker.update(cx, |p, cx| {
        let index = (!values.is_empty()).then(|| IndexPath::new(0));
        p.set_items(SearchableVec::new(values), window, cx);
        p.set_selected_index(index, window, cx);
    });
}

impl Form {
    fn new(
        tabs: WeakEntity<Tabs>,
        parent: AnyWindowHandle,
        location: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("my-project"));
        let location =
            cx.new(|cx| InputState::new(window, cx).default_value(location.display().to_string()));
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("Optional"));
        for input in [&name, &location, &description] {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx)
                }
            })
            .detach();
        }
        name.update(cx, |input, cx| input.focus(window, cx));
        let handle = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            handle.upgrade().is_none_or(|form| !form.read(cx).busy)
        });
        cx.spawn_in(window, async move |this, cx| {
            let choices = cx
                .background_executor()
                .spawn(async { project::discover() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let versions = choices
                    .versions
                    .iter()
                    .map(|v| {
                        format!(
                            "{v}  ·  {}",
                            if choices.installed.contains(v) {
                                "Installed"
                            } else {
                                "Download on first use"
                            }
                        )
                    })
                    .collect();
                populate(&this.version, versions, window, cx);
                populate(&this.interpreter, choices.interpreters.clone(), window, cx);
                this.choices = Some(choices);
                cx.notify();
            });
        })
        .detach();
        Self {
            tabs,
            parent,
            name,
            location,
            description,
            version: picker(&["Detecting Python…"], window, cx),
            kind: picker(&KINDS, window, cx),
            backend: picker(&BACKENDS, window, cx),
            interpreter: picker(&["Detecting Python…"], window, cx),
            choices: None,
            uv: true,
            git: true,
            advanced: false,
            pin: true,
            readme: true,
            venv: true,
            busy: false,
            error: None,
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    fn browse(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Select".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let value = path.display().to_string();
            let _ = this.update_in(cx, |this, window, cx| {
                if folder {
                    this.location
                        .update(cx, |input, cx| input.set_value(value, window, cx));
                } else if let Some(choices) = &mut this.choices {
                    choices.interpreters.retain(|s| s != &value);
                    choices.interpreters.insert(0, value);
                    populate(&this.interpreter, choices.interpreters.clone(), window, cx);
                }
                this.changed(cx);
            });
        })
        .detach();
    }

    fn options(&self, cx: &App) -> Options {
        let location = self.location.read(cx).value();
        let location = location.trim();
        let location = location
            .strip_prefix("~/")
            .and_then(|rest| dirs::home_dir().map(|p| p.join(rest)))
            .unwrap_or_else(|| PathBuf::from(location));
        let setup = if self.uv {
            Setup::Uv {
                version: selected(&self.version, cx)
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .into(),
                kind: selected(&self.kind, cx),
                backend: selected(&self.backend, cx),
                pin: self.pin,
                readme: self.readme,
                description: self.description.read(cx).value().trim().into(),
            }
        } else {
            Setup::Python {
                interpreter: selected(&self.interpreter, cx).into(),
                venv: self.venv,
            }
        };
        Options {
            name: self.name.read(cx).value().trim().into(),
            location,
            git: self.git,
            setup,
        }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.choices.is_none() {
            return;
        }
        let options = self.options(cx);
        if self.uv && self.choices.as_ref().unwrap().versions.is_empty() {
            self.error = Some("No Python versions found. Install uv or turn off Use uv.".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { options.create() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok((project, doc)) => {
                        let _ = this.parent.update(cx, |_, parent, cx| {
                            let _ = this.tabs.update(cx, |tabs, cx| {
                                tabs.created_project(project, doc, parent, cx)
                            });
                            parent.activate_window();
                        });
                        window.remove_window();
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

fn row(label: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(164.)).flex_shrink_0().child(label))
        .child(div().flex_1().min_w_0().child(control))
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme();
        let inset = Workspace::window_inset(window);
        let padding = colors.font_size * 1.25 + inset;
        let options = self.options(cx);
        let path = options.location.join(&options.name).display().to_string();
        let switch = |label: &'static str, checked: bool, set: fn(&mut Self, bool)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(label)
                .child(Switch::new(label).checked(checked).on_change(cx.listener(
                    move |this, value: &bool, _, cx| {
                        set(this, *value);
                        this.changed(cx);
                    },
                )))
        };
        let browse = |id: &'static str, folder| {
            Button::new(id)
                .small()
                .label("Browse…")
                .on_click(cx.listener(move |this, _, window, cx| this.browse(folder, window, cx)))
        };
        let select = |label: &'static str, state: &Picker| {
            Select::new(state)
                .accessibility_label(label)
                .small()
                .w_full()
                .menu_max_h(px(180.))
        };
        let body = div()
            .id("project-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(padding)
            .py_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(row(
                        "Name",
                        Input::new(&self.name).small().aria_label("Project name"),
                    ))
                    .child(row(
                        "Location",
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.location)
                                        .small()
                                        .aria_label("Parent folder"),
                                ),
                            )
                            .child(browse("browse-location", true)),
                    ))
                    .child(
                        div()
                            .pt_3()
                            .border_t_1()
                            .border_color(colors.border)
                            .child(switch("Use uv", self.uv, |s, v| s.uv = v)),
                    )
                    .child(switch("Initialize Git repository", self.git, |s, v| {
                        s.git = v
                    }))
                    .when(self.uv, |body| {
                        body.child(row(
                            "Python version",
                            select("Python version", &self.version),
                        ))
                        .child(row("Project type", select("Project type", &self.kind)))
                        .child(
                            div()
                                .id("advanced")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::disclosure(self.advanced).at(12.))
                                .child("Advanced options")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.advanced = !this.advanced;
                                    cx.notify();
                                })),
                        )
                        .when(self.advanced, |body| {
                            body.child(switch("Pin Python version", self.pin, |s, v| s.pin = v))
                                .child(switch("Create README", self.readme, |s, v| s.readme = v))
                                .child(row(
                                    "Description",
                                    Input::new(&self.description)
                                        .small()
                                        .aria_label("Description"),
                                ))
                                .when(selected(&self.kind, cx) != KINDS[0], |body| {
                                    body.child(row(
                                        "Build backend",
                                        select("Build backend", &self.backend),
                                    ))
                                })
                        })
                    })
                    .when(!self.uv, |body| {
                        body.child(row(
                            "Interpreter",
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(select("Interpreter", &self.interpreter)),
                                )
                                .child(browse("browse-interpreter", false)),
                        ))
                        .child(switch(
                            "Create virtual environment",
                            self.venv,
                            |s, v| s.venv = v,
                        ))
                    }),
            );
        let frame = div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(typography::interface(cx));
        #[cfg(target_os = "macos")]
        let frame = frame.child(crate::workspace::title_bar("New Project", cx));
        frame
            .when(!self.busy, |d| d.child(body))
            .when(self.busy, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child("Creating project…"),
                )
            })
            .child(
                div()
                    .border_t_1()
                    .border_color(colors.border)
                    .px(padding)
                    .pt_3()
                    .pb(padding)
                    .child(
                        div()
                            .id("destination")
                            .text_size(typography::secondary(cx))
                            .text_color(colors.muted_foreground)
                            .max_h(px(52.))
                            .overflow_y_scroll()
                            .child(path),
                    )
                    .children(self.error.as_ref().map(|e| {
                        div()
                            .id("project-error")
                            .max_h(px(80.))
                            .overflow_y_scroll()
                            .text_size(typography::secondary(cx))
                            .text_color(colors.red)
                            .child(e.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .mt_3()
                            .gap_2()
                            .child(
                                Button::new("cancel-project")
                                    .label("Cancel")
                                    .disabled(self.busy)
                                    .on_click(|_, window, _| window.remove_window()),
                            )
                            .child(
                                Button::new("create-project")
                                    .primary()
                                    .label("Create")
                                    .disabled(self.busy || self.choices.is_none())
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.create(window, cx)),
                                    ),
                            ),
                    ),
            )
    }
}

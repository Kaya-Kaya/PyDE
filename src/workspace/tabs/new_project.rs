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
        self.open_form(None, window, cx);
    }
    pub(in crate::workspace) fn setup_environment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(root) = self.project.clone() {
            self.open_form(Some(root), window, cx);
        }
    }
    fn open_form(&mut self, setup: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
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
        let page = self.active_page(cx);
        let location = self
            .history
            .borrow()
            .last_project_location
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| dirs::document_dir().filter(|p| p.is_dir()))
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let bounds = Bounds::centered(
            None,
            size(px(570.), if setup.is_some() { px(340.) } else { px(460.) }),
            cx,
        );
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
                window.set_window_title(if setup.is_some() {
                    "Set Up Environment"
                } else {
                    "New Project"
                });
                let view = cx.new(|cx| Form::new(tabs, parent, location, setup, page, window, cx));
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
    page: Option<gpui::EntityId>,
    height: crate::workspace::dialog::Height,
    setup: Option<PathBuf>,
    detected: project::environment::Detection,
    install: bool,
    task: Option<gpui::Task<()>>,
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
    exact: bool,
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
        setup: Option<PathBuf>,
        page: Option<gpui::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let height = crate::workspace::dialog::watch(window, cx);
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
        let detected = setup
            .as_ref()
            .and_then(|root| project::environment::detect(root).ok())
            .unwrap_or_default();
        if setup.is_none() {
            name.update(cx, |input, cx| input.focus(window, cx));
        }
        let handle = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            handle.upgrade().is_none_or(|form| !form.read(cx).busy)
        });
        cx.spawn_in(window, async move |this, cx| {
            let mut choices = cx
                .background_executor()
                .spawn(async { project::discover() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(path) = this
                    .detected
                    .project
                    .as_ref()
                    .and_then(|p| p.interpreter())
                    .or(this.detected.base.clone())
                {
                    let path = path.display().to_string();
                    choices.interpreters.retain(|s| s != &path);
                    choices.interpreters.insert(0, path);
                }
                populate(&this.interpreter, choices.interpreters.clone(), window, cx);
                this.choices = Some(choices);
                this.update_versions(window, cx);
                cx.notify();
            });
        })
        .detach();
        Self {
            page,
            height,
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
            uv: setup.is_none() || detected.manager.as_deref() == Some("uv"),
            git: true,
            advanced: false,
            pin: true,
            exact: false,
            readme: true,
            venv: setup.is_none()
                || detected
                    .project
                    .as_ref()
                    .and_then(|p| p.interpreter())
                    .is_none(),
            setup,
            detected,
            install: false,
            task: None,
            busy: false,
            error: None,
        }
    }

    fn update_versions(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choices) = &self.choices else {
            return;
        };
        let current = selected(&self.version, cx);
        let current = current.split_whitespace().next().unwrap_or_default();
        let (versions, installed) = if self.pin && self.exact {
            (&choices.patches, &choices.installed_patches)
        } else {
            (&choices.versions, &choices.installed)
        };
        // Preserve the minor release, preferring an installed patch over a download.
        let minor = |v: &str| v.split('.').take(2).collect::<Vec<_>>().join(".");
        let series = minor(current);
        let index = versions
            .iter()
            .enumerate()
            .filter(|(_, v)| minor(v) == series)
            .min_by_key(|(_, v)| (v.as_str() != current, !installed.contains(v)))
            .map_or(0, |(i, _)| i);
        let labels: Vec<_> = versions
            .iter()
            .map(|v| {
                let status = if installed.contains(v) {
                    "Installed"
                } else {
                    "Download on first use"
                };
                format!("{v}  ·  {status}")
            })
            .collect();
        self.version.update(cx, |picker, cx| {
            let selected = (!labels.is_empty()).then(|| IndexPath::new(index));
            picker.set_items(SearchableVec::new(labels), window, cx);
            picker.set_selected_index(selected, window, cx);
        });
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
                pin: self.pin,
                exact: self.exact,
            }
        };
        Options {
            name: self.name.read(cx).value().trim().into(),
            location,
            git: self.git,
            setup,
        }
    }

    fn migration(&self) -> bool {
        self.setup.is_some() && self.uv && self.detected.manager.as_deref() != Some("uv")
    }

    fn apply_setup(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let uv = self.uv;
        let migrate = self.migration();
        let interpreter = PathBuf::from(selected(&self.interpreter, cx));
        let venv = self.venv;
        let install = self.install;
        let repair = self.detected.repair && (uv || venv);
        let confirm=(migrate || repair).then(||{
            let mut details=String::new();
            if repair {details.push_str("Move .venv to .venv-backup-… and create a new environment. ");}
            if migrate {details.push_str("Update pyproject.toml, generate uv.lock, sync .venv and change .pyde/project.toml. Original manifests and lockfiles will be backed up under .pyde/uv-backup-… . Sync can execute package build scripts.");}
            let label=if migrate{"Migrate to uv"}else{"Repair Environment"};
            window.prompt(gpui::PromptLevel::Warning,&format!("{label}?"),Some(&details),&["Cancel",label],cx)
        });
        self.busy = true;
        self.error = None;
        cx.notify();
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = confirm
                && answer.await.ok() != Some(1)
            {
                let _ = this.update(cx, |s, cx| {
                    s.busy = false;
                    cx.notify();
                });
                return;
            }
            let result = async {
                if repair {
                    project::setup::save_broken_environment(&root)?;
                }
                if uv {
                    project::setup::sync(&root, migrate).await
                } else {
                    project::setup::select(&root, interpreter, venv, install).await
                }
            }
            .await;
            let _ = this.update_in(cx, |s, window, cx| {
                s.busy = false;
                if let Err(e) = result {
                    s.error = Some(format!("{e:#}"));
                    cx.notify();
                    return;
                }
                let _ = s.parent.update(cx, |_, parent, cx| {
                    let _ = s.tabs.update(cx, |tabs, cx| {
                        if tabs.project.as_ref() == Some(&root) {
                            tabs.refresh_setup_files(parent, cx);
                            if let Some(profiles) = &tabs.profiles {
                                match project::runs::Profiles::load_for_session(
                                    &root,
                                    tabs.session.clone(),
                                ) {
                                    Ok(updated) => profiles.update(cx, |state, cx| {
                                        *state = updated;
                                        cx.notify();
                                    }),
                                    Err(err) => {
                                        eprintln!("Cannot reload run configurations: {err:#}")
                                    }
                                }
                            }
                            tabs.reload_environment(cx);
                        }
                    });
                    parent.activate_window();
                });
                window.remove_window();
            });
        }));
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.choices.is_none() {
            return;
        }
        if let Some(root) = self.setup.clone() {
            self.apply_setup(root, window, cx);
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
                                tabs.created_project(project, doc, this.page, parent, cx)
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
        let setup = self.setup.is_some();
        let path = self
            .setup
            .clone()
            .unwrap_or_else(|| options.location.join(&options.name))
            .display()
            .to_string();
        let switch = |label: &'static str, checked: bool, set: fn(&mut Self, bool)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(label)
                .child(Switch::new(label).checked(checked).on_change(cx.listener(
                    move |this, value: &bool, window, cx| {
                        let was_exact = this.pin && this.exact;
                        set(this, *value);
                        if was_exact != (this.pin && this.exact) {
                            this.update_versions(window, cx);
                        }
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
            .min_h_0()
            .overflow_y_scroll()
            .px(padding)
            .py_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(setup,|body|body.child(format!("Detected: {}",self.detected.manager.as_deref().unwrap_or("Python")))
                        .children(self.detected.requirement.as_ref().map(|spec|format!("Requires Python {spec}")))
                        .when(!self.detected.dependencies.is_empty(),|b|b.child(format!("Dependencies: {}",self.detected.dependencies.join(", ")))))
                    .when(!setup,|body|body.child(row(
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
                    )))
                    .child(
                        div()
                            .pt_3()
                            .border_t_1()
                            .border_color(colors.border)
                            .child(switch("Use uv", self.uv, |s, v| s.uv = v)),
                    )
                    .when(self.migration(),|body|body.child(format!("Migration updates pyproject.toml, uv.lock and {} settings. Existing requirements files stay intact. Backups are saved in .pyde/uv-backup-… before syncing .venv.", crate::APP_TITLE)))
                    .when(self.detected.repair && (self.uv || self.venv),|body|body.child("Repair will move the incompatible .venv to a backup before creating a new one."))
                    .when(setup && self.uv,|body|body.child("uv sync may download Python, install dependencies and run package build scripts."))
                    .when(!setup,|body|body.child(switch("Initialize Git repository", self.git, |s, v| {
                        s.git = v
                    })))
                    .when(self.uv && !setup, |body| {
                        body.child(row(
                            "Python version",
                            select("Python version", &self.version),
                        ))
                        .child(row("Project type", select("Project type", &self.kind)))
                    })
                    .when(!self.uv,|body|body
                        .child(row("Interpreter",div().flex().gap_2().child(div().flex_1().min_w_0().child(select("Interpreter",&self.interpreter))).child(browse("browse-interpreter",false))))
                        .child(switch("Create virtual environment",self.venv,|s,v|s.venv=v)))
                    .when(setup && !self.uv && self.detected.dependencies.iter().any(|p|matches!(p.as_str(),"requirements.txt"|"requirements-dev.txt")),|body|body.child(switch("Install requirements with pip",self.install,|s,v|s.install=v)))
                    .when(!setup,|body|body.child(switch("Pin Python version",self.pin,|s,v|s.pin=v)))
                    .when(!setup && (self.uv || self.pin),|body|body.child(
                            div()
                                .id("advanced")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::disclosure(self.advanced).compact())
                                .child("Advanced options")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.advanced = !this.advanced;
                                    cx.notify();
                                })),
                        )
                        .when(self.advanced, |body| {
                            body.child(div().flex().flex_col().gap_3().pl_5()
                                .when(self.pin, |body| {
                                    body.child(switch("Pin exact version", self.exact, |s, v| {
                                        s.exact = v
                                    }))
                                })
                                .when(self.uv,|body|body.child(switch("Create README", self.readme, |s, v| s.readme = v))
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
                                })))
                        })
                    ),
            );
        let frame = div().flex().flex_col().text_size(typography::interface(cx));
        #[cfg(target_os = "macos")]
        let frame = frame.child(crate::workspace::title_bar(
            if setup {
                "Set Up Environment"
            } else {
                "New Project"
            },
            cx,
        ));
        // Keep the current height while the short-lived progress view is shown.
        let frame = frame
            .when(self.busy, |frame| frame.h(window.viewport_size().height))
            .when(!self.busy, |d| d.child(body))
            .when(self.busy, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if setup {
                            "Setting up environment…"
                        } else {
                            "Creating project…"
                        }),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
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
                                    .label(if setup && self.busy { "Stop" } else { "Cancel" })
                                    .disabled(self.busy && !setup)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.busy {
                                            this.task = None;
                                            this.busy = false;
                                            cx.notify();
                                        } else {
                                            window.remove_window();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("create-project")
                                    .primary()
                                    .label(if !setup {
                                        "Create"
                                    } else if self.migration() {
                                        "Migrate to uv"
                                    } else if self.uv {
                                        "Sync Dependencies"
                                    } else {
                                        "Select Interpreter"
                                    })
                                    .disabled(self.busy || self.choices.is_none())
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.create(window, cx)),
                                    ),
                            ),
                    ),
            );
        crate::workspace::dialog::fit(frame, window, cx, &self.height)
    }
}

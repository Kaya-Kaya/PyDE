use super::{Tabs, pins::SwitchPinnedTab};
use gpui::{Action, App, Context, Window};

pub(super) struct Command {
    pub label: String,
    pub shortcut: String,
    pub action: Operation,
}

#[derive(Clone)]
pub(super) enum Operation {
    Bound(std::rc::Rc<dyn Action>),
    Explorer,
    NewProject,
    Run { debug: bool, stop: bool },
}

impl Tabs {
    pub(super) fn commands(&self, window: &Window, cx: &App) -> Vec<Command> {
        let mut commands = Vec::new();
        for (label, shortcut, action) in crate::settings::palette_bindings(window, cx) {
            if action
                .as_any()
                .downcast_ref::<SwitchPinnedTab>()
                .is_some_and(|pin| pin.0 > self.pin_count)
                || (action.name() == "pyde::CloseProject" && self.project.is_none())
                || (action.name() == "pyde::CloseTab" && self.files.is_empty())
            {
                continue;
            }
            commands.push(Command {
                label,
                shortcut,
                action: Operation::Bound(action.into()),
            });
        }
        let mut add = |label: &str, action| {
            commands.push(Command {
                label: label.into(),
                shortcut: String::new(),
                action,
            })
        };
        add("File Explorer", Operation::Explorer);
        add("New Project", Operation::NewProject);
        if let Some(tab) = self.files.get(self.active) {
            let workspace = tab.workspace.read(cx);
            if workspace.run_task.is_some() {
                add(
                    "Stop",
                    Operation::Run {
                        debug: false,
                        stop: true,
                    },
                );
            } else if workspace.can_run(cx) {
                add(
                    "Run",
                    Operation::Run {
                        debug: false,
                        stop: false,
                    },
                );
                add(
                    "Debug",
                    Operation::Run {
                        debug: true,
                        stop: false,
                    },
                );
            }
        }
        commands.sort_by(|a, b| a.label.cmp(&b.label));
        commands.dedup_by(|a, b| a.label == b.label);
        commands
    }

    pub(super) fn execute(
        &mut self,
        action: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            Operation::Bound(action) => window.dispatch_action(action.boxed_clone(), cx),
            Operation::Explorer => self.toggle_explorer(window, cx),
            Operation::NewProject => self.new_project(window, cx),
            Operation::Run { debug, stop } => {
                if let Some(tab) = self.files.get(self.active) {
                    tab.workspace.update(cx, |workspace, cx| {
                        if workspace.run_task.is_some() == stop && workspace.can_run(cx) {
                            workspace.toggle_run(debug, window, cx);
                        }
                    });
                }
            }
        }
    }
}

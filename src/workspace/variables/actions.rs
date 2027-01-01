use super::Workspace;
use crate::icons::Icon;
use crate::python::{DebugCommand, Variable, Variables};
use crate::workspace::typography;
use gpui::{
    AppContext, ClipboardItem, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
    relative,
};
use gpui_component::{
    ActiveTheme,
    input::{Escape, Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
};

pub(crate) struct Inspector {
    input: Entity<InputState>,
    entry: Option<Entry>,
    pending: Option<DebugCommand>,
    generation: u64,
}

enum Entry {
    Watch,
    Edit { row: usize, original: String },
}

impl Inspector {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Python expression"));
        cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::Blur)
                && matches!(this.inspector.entry, Some(Entry::Edit { .. }))
            {
                this.inspector.entry = None;
                cx.notify();
                return;
            }
            if !matches!(event, InputEvent::PressEnter { .. }) {
                return;
            }
            let expression = input.read(cx).value().trim().to_owned();
            if expression.is_empty() {
                return;
            }
            let command = match this.inspector.entry.take() {
                Some(Entry::Watch) => DebugCommand::Watch { expression },
                Some(Entry::Edit { row, original }) => {
                    // Re-evaluating an unchanged repr could replace the object or run code.
                    if expression == original.trim() {
                        this.cancel_entry(window, cx);
                        return;
                    }
                    DebugCommand::Edit { row, expression }
                }
                None => return,
            };
            this.inspect(command, cx);
            this.document_focus(cx).focus(window, cx);
        })
        .detach();
        Self {
            input,
            entry: None,
            pending: None,
            generation: 0,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.generation += 1;
        self.pending = None;
        self.entry = None;
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(in crate::workspace) fn adding_watch(&self) -> bool {
        matches!(self.entry, Some(Entry::Watch))
    }
}

impl Workspace {
    pub(in crate::workspace) fn receive_variables(
        &mut self,
        mut variables: Variables,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.inspector.pending, Some(DebugCommand::Copy { .. }))
            && let Some(value) = variables.clipboard.take()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(value));
        }
        let edit = match self.inspector.pending {
            Some(DebugCommand::BeginEdit { row })
                if variables.rows.get(row).is_some_and(|v| v.editable) =>
            {
                variables
                    .edit_value
                    .take()
                    .map(|original| Entry::Edit { row, original })
            }
            _ => None,
        };
        self.inspector.reset();
        self.variables = Some(variables);
        if let Some(entry) = edit {
            self.open_entry(entry, window, cx);
        }
    }

    pub(in crate::workspace) fn inspect(&mut self, command: DebugCommand, cx: &mut Context<Self>) {
        // Row handles refer to the current snapshot, so serialize UI requests.
        if self.variables.is_none() || self.inspector.busy() || self.inspector.entry.is_some() {
            return;
        }
        if let Some(book) = &self.notebook {
            if !book.update(cx, |book, _| book.inspect(&command)) {
                return;
            }
        } else {
            let Some(sender) = &self.debug_commands else {
                return;
            };
            if sender.try_send(command.clone()).is_err() {
                return;
            }
            if let Some(root) = &self.folder
                && matches!(
                    command,
                    DebugCommand::Watch { .. } | DebugCommand::RemoveWatch { .. }
                )
            {
                let result = crate::project::metadata::update_workspace(root, |state| {
                    let mut watches = state
                        .get("watches")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    match &command {
                        DebugCommand::Watch { expression } => {
                            let value = serde_json::json!(expression);
                            if !watches.contains(&value) {
                                watches.push(value);
                            }
                        }
                        DebugCommand::RemoveWatch { row } => {
                            if let Some(var) =
                                self.variables.as_ref().and_then(|v| v.rows.get(*row))
                            {
                                watches.retain(|v| v != &var.name);
                            }
                        }
                        _ => (),
                    }
                    state.insert("watches".into(), watches.into());
                });
                if let Err(err) = result {
                    eprintln!("Cannot save watches: {err}");
                }
            }
        }
        self.inspector.pending = Some(command);
        cx.notify();
    }

    fn open_entry(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        if self.variables.is_none() || self.inspector.busy() {
            return;
        }
        let value = match &entry {
            Entry::Watch => "",
            Entry::Edit { original, .. } => original.as_str(),
        };
        self.inspector.input.update(cx, |input, cx| {
            input.set_value(value.to_owned(), window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.inspector.entry = Some(entry);
        cx.notify();
    }

    fn cancel_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inspector.entry = None;
        self.document_focus(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn editing_value(&self, index: usize) -> bool {
        matches!(self.inspector.entry, Some(Entry::Edit { row, .. }) if row == index)
    }

    pub(super) fn value_editor(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("edit-value")
            .debug_selector(|| "edit-value".into())
            .aria_label("Edit Value")
            .w(relative(0.36))
            .min_w_0()
            .h(typography::secondary(cx) * 1.5 + px(3.))
            .flex()
            .px_1()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().blue)
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                // Cancel before the clicked control runs, without consuming its press.
                if matches!(this.inspector.entry, Some(Entry::Edit { .. })) {
                    this.inspector.entry = None;
                    if this.inspector.input.focus_handle(cx).is_focused(window) {
                        window.blur(cx);
                    }
                    cx.notify();
                }
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.cancel_entry(window, cx);
            }))
            .child(self.inspector.input.clone())
    }

    pub(in crate::workspace) fn variable_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .px_1()
            .py_1();
        if matches!(self.inspector.entry, Some(Entry::Watch)) {
            bar = bar
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.cancel_entry(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child("Watch")
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.inspector.input)
                            .text_size(typography::secondary(cx))
                            .aria_label("Watch expression"),
                    ),
                )
                .child(
                    div()
                        .id("cancel-expression")
                        .cursor_pointer()
                        .aria_label("Cancel expression")
                        .child(Icon::Close.compact())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_entry(window, cx);
                        })),
                );
        } else {
            bar =
                bar.children(self.variables.is_some().then(|| {
                    div()
                        .id("add-watch")
                        .debug_selector(|| "add-watch".into())
                        .cursor_pointer()
                        .rounded_md()
                        .px_1()
                        .py_1()
                        .bg(cx.theme().secondary)
                        .aria_label("Add watch")
                        .tooltip(|window, cx| {
                            gpui_component::tooltip::Tooltip::new("Add watch").build(window, cx)
                        })
                        .child(Icon::Watch.normal())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_entry(Entry::Watch, window, cx)
                        }))
                }));
        }
        bar
    }

    pub(super) fn variable_menu(
        &self,
        row: usize,
        var: &Variable,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let workspace = cx.weak_entity();
        let generation = self.inspector.generation;
        let name = var.name.clone();
        let (editable, watch) = (var.editable, var.watch);
        move |menu, _, _| {
            let name = name.clone();
            let handle = workspace.clone();
            let edit_handle = workspace.clone();
            let remove_handle = workspace.clone();
            let item = |label: &'static str| {
                PopupMenuItem::element(move |_, cx| {
                    div().text_size(typography::secondary(cx)).child(label)
                })
                .accessibility_label(label)
            };
            menu.item(item("Copy Name").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }))
            .item(item("Copy Value").on_click(move |_, _, cx| {
                let _ = handle.update(cx, |this, cx| {
                    if this.inspector.generation == generation {
                        this.inspect(DebugCommand::Copy { row }, cx);
                    }
                });
            }))
            .when(editable, |menu| {
                menu.item(item("Edit Value").on_click(move |_, _, cx| {
                    let _ = edit_handle.update(cx, |this, cx| {
                        if this.inspector.generation == generation {
                            this.inspect(DebugCommand::BeginEdit { row }, cx);
                        }
                    });
                }))
            })
            .when(watch, |menu| {
                menu.item(item("Remove Watch").on_click(move |_, _, cx| {
                    let _ = remove_handle.update(cx, |this, cx| {
                        if this.inspector.generation == generation {
                            this.inspect(DebugCommand::RemoveWatch { row }, cx);
                        }
                    });
                }))
            })
        }
    }
}

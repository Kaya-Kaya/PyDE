use super::{Cell, Notebook, output::Output};
use crate::notebook::kernel;
use gpui::{App, AppContext, Context, Focusable, Task, Window};
use gpui_component::input::{CompletionProvider, InputEvent, InputState, Rope, RopeExt};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionResponse, CompletionTextEdit, TextEdit,
};
use serde_json::{Value, json};
use smol::channel::{self, Sender};
use std::{cell::RefCell, time::Duration};

#[derive(Default)]
pub(super) struct Completions {
    sender: RefCell<Option<Sender<Value>>>,
    request: RefCell<Option<(u64, Sender<Value>)>>,
    serial: std::cell::Cell<u64>,
}
impl CompletionProvider for Completions {
    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted == "."
    }
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let empty = CompletionResponse::Array(vec![]);
        let Some(sender) = self.sender.borrow().clone() else {
            return Task::ready(Ok(empty));
        };
        let source = text.to_string();
        let cursor = source[..offset].chars().count();
        let id = self.serial.get() + 1;
        self.serial.set(id);
        let (tx, rx) = channel::bounded(1);
        self.request.replace(Some((id, tx)));
        let _ = sender.try_send(json!({"op":"complete","id":id,"source":source,"cursor":cursor}));
        let text = text.clone();
        cx.background_spawn(async move {
            let Some(reply) = smol::future::race(async { rx.recv().await.ok() }, async {
                smol::Timer::after(Duration::from_secs(3)).await;
                None
            })
            .await
            else {
                return Ok(empty);
            };
            let start = reply["start"].as_u64().unwrap_or_default() as usize;
            let byte = source
                .char_indices()
                .nth(start)
                .map_or(offset, |(i, _)| i)
                .min(offset);
            let range = lsp_types::Range::new(
                text.offset_to_position(byte),
                text.offset_to_position(offset),
            );
            let items = reply["matches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|s| CompletionItem {
                    label: s.to_owned(),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(range, s.into()))),
                    ..Default::default()
                })
                .collect();
            Ok(CompletionResponse::Array(items))
        })
    }
}

#[derive(Clone, Copy)]
pub(in crate::workspace) enum Control {
    RunAll,
    Restart,
    Interrupt,
}

impl Cell {
    pub(super) fn clear(&mut self) {
        self.data["outputs"] = json!([]);
        self.data["execution_count"] = Value::Null;
        self.outputs = None;
        self.display_ids.clear();
        self.collapsed = false;
    }
}

impl Notebook {
    pub(in crate::workspace) fn control(
        &mut self,
        control: Control,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match control {
            Control::RunAll => {
                if self.busy() {
                    return;
                }
                for cell in &mut self.cells {
                    cell.rendered = cell.data["cell_type"] == "markdown";
                }
                if self.editing && self.cells[self.active].rendered {
                    self.editing = false;
                    self.focus_active(window, cx);
                }
                self.queue = self
                    .cells
                    .iter()
                    .filter(|c| c.code())
                    .map(Cell::id)
                    .collect();
                self.advance(window, cx);
            }
            Control::Interrupt => {
                self.queue.clear();
                if self.running.is_some() || self.inspecting {
                    self.send(json!({"op":"interrupt"}));
                } else if self.version.is_empty() {
                    self.disconnect(cx);
                }
                self.prompt = None;
            }
            Control::Restart => {
                self.disconnect(cx);
                self.start(window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.listener = None;
        if let Some(tx) = self.kernel.take() {
            tx.close();
        }
        self.completions.sender.take();
        self.completions.request.take();
        self.version.clear();
        self.clear_variables(cx);
        self.prompt = None;
        self.running = None;
        self.queue.clear();
        self.error = None;
        for cell in &mut self.cells {
            cell.display_ids.fill(None);
        }
    }

    fn clear_variables(&mut self, cx: &mut Context<Self>) {
        self.inspecting = false;
        let _ = self.owner.update(cx, |workspace, cx| {
            workspace.variables = None;
            workspace.inspector.reset();
            cx.notify();
        });
    }

    pub(in crate::workspace) fn inspect(&mut self, command: &crate::python::DebugCommand) -> bool {
        if self.busy() || self.inspecting {
            return false;
        }
        self.inspecting = self.kernel.as_ref().is_some_and(|tx| {
            tx.try_send(json!({"op":"inspect","command":command}))
                .is_ok()
        });
        self.inspecting
    }

    fn receive_variables(&mut self, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.inspecting = false;
        let variables = serde_json::from_value(value).unwrap_or_default();
        let _ = self.owner.update(cx, |workspace, cx| {
            workspace.receive_variables(variables, window, cx);
            cx.notify();
        });
    }

    fn send(&self, msg: Value) {
        if let Some(tx) = &self.kernel {
            let _ = tx.try_send(msg);
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let workspace = owner.read(cx);
        let directory = workspace
            .document
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(ToOwned::to_owned)
            .or_else(|| workspace.folder.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| ".".into());
        let launch = kernel::Launch {
            directory,
            project: workspace.environment.clone(),
            interpreter: self.interpreter.clone(),
        };
        let (tx, rx) = kernel::start(launch);
        self.kernel = Some(tx);
        self.error = None;
        self.listener = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let failed = msg["event"] == "failure";
                if this
                    .update_in(cx, |this, window, cx| this.event(msg, window, cx))
                    .is_err()
                    || failed
                {
                    return;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.event(
                    json!({"event":"failure","message":"Kernel stopped"}),
                    window,
                    cx,
                )
            });
        }));
        cx.notify();
    }

    pub(super) fn enqueue(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.cells.get(index).filter(|c| c.code()) else {
            return;
        };
        if self.running != Some(cell.id()) && !self.queue.contains(&cell.id()) {
            self.queue.push_back(cell.id());
        }
        self.advance(window, cx);
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || self.inspecting || self.queue.is_empty() {
            return;
        }
        if self.kernel.is_none() {
            self.start(window, cx);
            return;
        }
        if self.version.is_empty() {
            return;
        }
        while let Some(id) = self.queue.pop_front() {
            let Some(cell) = self.cells.iter_mut().find(|c| c.id() == id && c.code()) else {
                continue;
            };
            let source = cell.source(cx);
            cell.clear();
            self.running = Some(id);
            self.modified = true;
            self.send(json!({"op":"run","source":source}));
            break;
        }
        cx.notify();
    }

    fn event(&mut self, mut msg: Value, window: &mut Window, cx: &mut Context<Self>) {
        match msg["event"].as_str().unwrap_or_default() {
            "ready" => {
                self.kernel_interpreter(msg["python"].as_str().map(Into::into), cx);
                self.version = msg["version"].as_str().unwrap_or("Python").into();
                self.completions.sender.replace(self.kernel.clone());
                self.advance(window, cx);
            }
            "failure" => {
                self.kernel = None;
                self.completions.sender.take();
                self.running = None;
                self.queue.clear();
                self.prompt = None;
                self.version.clear();
                self.clear_variables(cx);
                self.error = Some(msg["message"].as_str().unwrap_or("Kernel stopped").into());
            }
            "complete" => {
                let mut pending = self.completions.request.borrow_mut();
                if pending.as_ref().is_some_and(|(id, _)| msg["id"] == *id)
                    && let Some((_, tx)) = pending.take()
                {
                    let _ = tx.try_send(msg);
                }
                return;
            }
            "input" => {
                let field =
                    cx.new(|cx| InputState::new(window, cx).masked(msg["password"] == true));
                cx.subscribe_in(
                    &field,
                    window,
                    |this, field, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.send(
                                json!({"op":"input","value":field.read(cx).value().as_ref()}),
                            );
                            this.prompt = None;
                            this.focus_active(window, cx);
                            cx.notify();
                        }
                    },
                )
                .detach();
                if self.focus.contains_focused(window, cx) {
                    if let Some(index) =
                        self.cells.iter().position(|c| Some(c.id()) == self.running)
                    {
                        self.reveal(index);
                    }
                    field.focus_handle(cx).focus(window, cx);
                }
                self.prompt = Some((msg["prompt"].as_str().unwrap_or_default().into(), field));
            }
            "variables" => {
                self.receive_variables(msg["variables"].take(), window, cx);
                self.advance(window, cx);
            }
            "done" => {
                if let Some(cell) = self.cells.iter_mut().find(|c| Some(c.id()) == self.running) {
                    cell.data["execution_count"] = msg["count"].take();
                }
                self.running = None;
                self.prompt = None;
                self.modified = true;
                self.receive_variables(msg["variables"].take(), window, cx);
                if msg["ok"] != true {
                    self.queue.clear();
                }
                self.advance(window, cx);
            }
            "output" | "clear" => {
                let display = msg["display_id"].as_str().map(str::to_owned);
                if msg["update"] == true && display.is_some() {
                    for cell in &mut self.cells {
                        for (index, id) in cell.display_ids.iter().enumerate() {
                            if *id == display {
                                cell.data["outputs"][index] = msg["output"].clone();
                                if let Some(outputs) = &mut cell.outputs {
                                    outputs[index] = Output::new(&msg["output"], cx);
                                }
                            }
                        }
                    }
                } else if let Some(cell) =
                    self.cells.iter_mut().find(|c| Some(c.id()) == self.running)
                {
                    if msg["event"] == "clear" {
                        cell.clear();
                    } else {
                        let output = msg["output"].take();
                        if let Some(outputs) = &mut cell.outputs {
                            outputs.push(Output::new(&output, cx));
                        }
                        cell.display_ids.push(display);
                        cell.data["outputs"].as_array_mut().unwrap().push(output);
                    }
                }
                self.modified = true;
            }
            _ => return,
        }
        cx.notify();
    }
}

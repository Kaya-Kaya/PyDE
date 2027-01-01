//! Python interaction state belongs to one buffer, whether a file or a cell.
use super::{ToggleComment, code_actions, completion_popup, hover_popup, typography};
use crate::{
    language::{Actions, Signature, Ty, notebook::CellProvider},
    snippets::Session,
};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Task, Window, div,
};
use gpui_component::input::{
    Backspace, Editor, EditorState, Enter, IndentInline, InputEvent, MoveDown, MoveUp,
    OutdentInline, Rope,
};
use std::rc::Rc;

pub(super) struct PythonEditor {
    pub(super) editor: Entity<EditorState>,
    notebook_scroll: Option<gpui::ListState>,
    pub(super) client: Option<Ty>,
    pub(super) cell: Option<Rc<CellProvider>>,
    pub(super) actions: Rc<Actions>,
    pub(super) action_menu: Option<code_actions::Menu>,
    pub(super) completion: Option<completion_popup::Menu>,
    pub(super) hover: Option<hover_popup::HoverPopup>,
    pub(super) snippet: Option<Session>,
    pub(super) method_name: Rc<std::cell::Cell<Option<usize>>>,
    pub(super) signature: Signature,
    pub(super) signature_task: Task<()>,
}

impl PythonEditor {
    // Deferred overlays escape the list's clip. Resolve the current viewport
    // during prepaint, after scrolling and toolbar layout have settled.
    pub(super) fn overlay_area(
        &self,
        input: gpui::Bounds<gpui::Pixels>,
        top: gpui::Pixels,
        bottom: gpui::Pixels,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let mut area = input;
        if let Some(scroll) = &self.notebook_scroll {
            let viewport = scroll.viewport_bounds();
            area.origin.y = viewport.top();
            area.size.height = viewport.size.height;
        }
        (top >= area.top()
            && bottom <= area.bottom()
            && top >= input.top()
            && bottom <= input.bottom())
        .then_some(area)
    }

    pub(super) fn new(
        editor: &Entity<EditorState>,
        notebook_scroll: Option<gpui::ListState>,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            Self::track_snippets(editor, window, cx);
            Self::track_hover(editor, cx);
            Self::track_actions(editor, cx);
            Self::track_completions(editor, cx);
            let mut cursor = editor.read(cx).cursor();
            cx.observe(editor, move |this, editor, cx| {
                if editor.read(cx).diagnostic_popover().is_some() {
                    editor.update(cx, |e, cx| e.clear_diagnostic_popover(cx));
                }
                let next = editor.read(cx).cursor();
                if cursor != next {
                    cursor = next;
                    this.refresh_signature(cx);
                    cx.notify();
                }
            })
            .detach();
            cx.subscribe(editor, |this, _, event: &InputEvent, cx| {
                this.dismiss_hover(cx);
                if matches!(event, InputEvent::Change | InputEvent::Focus) {
                    this.refresh_signature(cx);
                }
                if matches!(event, InputEvent::Blur) {
                    this.signature_task = Task::ready(());
                    this.signature = Signature::default();
                }
                cx.notify();
            })
            .detach();
            Self {
                editor: editor.clone(),
                notebook_scroll,
                client: None,
                cell: None,
                actions: Default::default(),
                action_menu: None,
                completion: None,
                hover: None,
                snippet: None,
                method_name: Default::default(),
                signature: Default::default(),
                signature_task: Task::ready(()),
            }
        })
    }

    pub(super) fn source(editor: &EditorState, cell: Option<&CellProvider>) -> (Rope, usize) {
        if let Some(cell) = cell
            && let Some((span, text)) = cell.document(editor.text())
        {
            return (text, span.byte + editor.cursor());
        }
        (editor.text().clone(), editor.cursor())
    }

    fn refresh_signature(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.client.clone() {
            self.signature_help(&client, cx);
        }
    }

    pub(super) fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        let menu = self.completion.take().is_some() || self.action_menu.take().is_some();
        if !menu {
            self.dismiss_hover(cx);
            self.snippet = None;
            self.method_name.set(None);
            self.signature_task = Task::ready(());
            self.signature = Signature::default();
        }
        cx.notify();
        menu
    }

    pub(super) fn set_actions(&mut self, actions: Actions, cx: &mut Context<Self>) {
        self.actions = Rc::new(actions);
        self.editor.update(cx, |editor, _| {
            editor.lsp_mut().code_action_providers = vec![self.actions.clone()]
        });
        cx.notify();
    }
}

impl Render for PythonEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.clone();
        div()
            .relative()
            .size_full()
            .capture_any_mouse_down(move |event, window, cx| {
                crate::editor::definition_click(&editor, event, window, cx)
            })
            .on_action(cx.listener(|this, _: &ToggleComment, window, cx| {
                this.editor
                    .update(cx, |e, cx| crate::editor::toggle_comment(e, window, cx))
            }))
            .capture_action(cx.listener(|this, _: &Backspace, _, cx| {
                this.editor.update(cx, crate::editor::select_soft_indent)
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if !this.move_completion(false, cx) {
                    this.move_action(false, cx)
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if !this.move_completion(true, cx) {
                    this.move_action(true, cx)
                }
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if action.secondary {
                    return;
                }
                if let Some(menu) = &this.completion {
                    cx.stop_propagation();
                    this.choose_completion(menu.selected, false, window, cx);
                } else if let Some(menu) = &this.action_menu {
                    cx.stop_propagation();
                    this.choose_action(menu.selected, window, cx);
                } else if this
                    .editor
                    .update(cx, |e, cx| crate::editor::split_before_block(e, window, cx))
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, _, cx| {
                this.navigate_snippet(true, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if (this.completion.is_none() || this.method_name.get().is_none())
                    && this.navigate_snippet(false, cx)
                {
                    return;
                }
                if let Some(menu) = &this.completion {
                    cx.stop_propagation();
                    this.choose_completion(menu.selected, true, window, cx);
                }
            }))
            .child(
                Editor::new(&self.editor)
                    .text_size(typography::editor(cx))
                    .h_full()
                    .appearance(false),
            )
            .children(self.code_action_button(cx))
            .children(
                self.completion
                    .as_ref()
                    .map(|menu| menu.popup(self.editor.clone(), cx)),
            )
            .children(
                self.action_menu
                    .as_ref()
                    .map(|menu| menu.popup(self.editor.clone(), cx)),
            )
            .children(
                (self.completion.is_none()
                    && self.action_menu.is_none()
                    && !self.signature.label.is_empty())
                .then(|| self.signature_popup(cx)),
            )
            .children(
                self.hover
                    .as_ref()
                    .map(|hover| hover.popup(self.editor.clone(), cx)),
            )
    }
}

use super::{Document, Tabs};
use crate::project::session::Session;
use gpui::{App, Context, Window};

impl Tabs {
    pub(in crate::workspace) fn runs_trusted(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.borrow().runs_trusted())
    }

    pub(in crate::workspace) fn trust_runs(
        &mut self,
        root: &std::path::Path,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.project.as_deref() == Some(root),
            "The active folder changed"
        );
        self.session
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Workspace storage is unavailable"))?
            .borrow_mut()
            .trust_runs()
    }

    pub(in crate::workspace) fn has_pins(&self) -> bool {
        self.pin_count != 0
    }
    pub(in crate::workspace) fn save_pins(&mut self, cx: &App) {
        let Some(session) = &mut self.session else {
            return;
        };
        let paths = self.files[..self.pin_count]
            .iter()
            .filter_map(|tab| tab.workspace.read(cx).document.path.clone())
            .collect();
        if let Err(err) = session.borrow_mut().pins(paths) {
            eprintln!("Cannot save pinned tabs: {err}");
        }
    }

    pub(super) fn restore_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.project.clone() else {
            return;
        };
        self.history.borrow_mut().opened(&root);
        self.reload_environment(cx);
        self.session = Session::open(&root)
            .map_err(|e| eprintln!("Cannot load workspace: {e}"))
            .ok()
            .map(|s| std::rc::Rc::new(std::cell::RefCell::new(s)));
        self.load_profiles(cx);
        if let Some(paths) = self.session.as_ref().map(|s| s.borrow().paths()) {
            for path in paths {
                if let Ok(doc) = Document::open(&path) {
                    self.add(doc, window, cx);
                }
            }
            self.pin_count = self.files.len();
        }
    }
}

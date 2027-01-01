//! One search bar drives the individual editors' native match and undo state.
use super::Notebook;
use gpui::{App, Context, EntityId, Window};
use gpui_component::{ActiveTheme, input::RangeDecoration};

pub(super) struct Search {
    query: String,
    insensitive: bool,
    whole: bool,
    current: Option<EntityId>,
}

impl Notebook {
    pub(in crate::workspace) fn selected_text(&self, cx: &App) -> String {
        self.cells
            .get(self.active)
            .filter(|_| self.editing)
            .map(|cell| cell.editor.read(cx).selected_text().to_string())
            .unwrap_or_default()
    }

    pub(in crate::workspace) fn search_label(&self, cx: &App) -> String {
        let mut total = 0;
        let mut current = 0;
        for cell in &self.cells {
            let matcher = &cell.editor.read(cx).search_session().matcher;
            if self.search.as_ref().and_then(|s| s.current) == Some(cell.id()) {
                current = total + matcher.current_match_index() + 1;
            }
            total += matcher.len();
        }
        format!("{current}/{total}")
    }

    pub(in crate::workspace) fn search(
        &mut self,
        query: String,
        insensitive: bool,
        whole: bool,
        cx: &mut Context<Self>,
    ) {
        self.search = Some(Search {
            query,
            insensitive,
            whole,
            current: None,
        });
        self.sync_search(cx);
    }

    pub(super) fn sync_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else { return };
        for cell in &self.cells {
            cell.editor.update(cx, |editor, cx| {
                editor.set_search_whole_word(search.whole, cx);
                editor.set_search_query(search.query.clone(), search.insensitive, cx);
            });
        }
        self.refresh_search(cx);
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let has_matches =
            |cell: &super::Cell| !cell.editor.read(cx).search_session().matcher.is_empty();
        let current = self
            .cells
            .iter()
            .position(|c| Some(c.id()) == search.current && has_matches(c))
            .or_else(|| self.cells.iter().position(has_matches));
        search.current = current.map(|i| self.cells[i].id());
        for (i, cell) in self.cells.iter().enumerate() {
            if Some(i) != current {
                cell.search_outline.clear(cx);
                continue;
            }
            let matcher = &cell.editor.read(cx).search_session().matcher;
            let range = matcher.matched_ranges()[matcher.current_match_index()].clone();
            cell.search_outline.set(
                vec![RangeDecoration::new(range).with_color(cx.theme().primary)],
                cx,
            );
            self.scroll.scroll_to_item(i);
        }
        cx.notify();
    }

    pub(super) fn show_source(&self, index: usize) -> bool {
        self.search.as_ref().and_then(|s| s.current) == Some(self.cells[index].id())
    }

    pub(in crate::workspace) fn navigate_match(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let Some(index) = self
            .cells
            .iter()
            .position(|c| Some(c.id()) == search.current)
        else {
            return;
        };
        let editor = &self.cells[index].editor;
        let matcher = &editor.read(cx).search_session().matcher;
        let boundary = if backwards {
            matcher.current_match_index() == 0
        } else {
            matcher.current_match_index() + 1 == matcher.len()
        };
        // Wrap the local cursor before leaving the cell. This makes the next
        // traversal enter at its first (or last) match, even after reversing.
        editor.update(cx, |e, cx| {
            if backwards {
                e.previous_search_match(cx)
            } else {
                e.next_search_match(cx)
            }
        });
        if boundary {
            let n = self.cells.len();
            for step in 1..n {
                let i = (index + if backwards { n - step } else { step }) % n;
                let cell = &self.cells[i];
                let m = &cell.editor.read(cx).search_session().matcher;
                if m.is_empty() {
                    continue;
                }
                let target = if backwards { m.len() - 1 } else { 0 };
                cell.editor.update(cx, |e, cx| {
                    while e.search_session().matcher.current_match_index() != target {
                        if backwards {
                            e.previous_search_match(cx);
                        } else {
                            e.next_search_match(cx);
                        }
                    }
                });
                search.current = Some(cell.id());
                break;
            }
        }
        self.refresh_search(cx);
    }

    pub(in crate::workspace) fn replace_matches(
        &mut self,
        all: bool,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = &mut self.search else {
            return;
        };
        let Some(index) = self
            .cells
            .iter()
            .position(|c| Some(c.id()) == search.current)
        else {
            return;
        };
        if all {
            for cell in &self.cells {
                cell.editor
                    .update(cx, |e, cx| e.replace_all_search_matches(value, window, cx));
            }
        } else {
            let editor = &self.cells[index].editor;
            let matcher = &editor.read(cx).search_session().matcher;
            let last = matcher.current_match_index() + 1 == matcher.len();
            editor.update(cx, |e, cx| {
                e.replace_current_search_match(value, window, cx)
            });
            if last {
                search.current = self.cells[index + 1..]
                    .iter()
                    .chain(&self.cells[..=index])
                    .find(|c| !c.editor.read(cx).search_session().matcher.is_empty())
                    .map(super::Cell::id);
            }
        }
        self.refresh_search(cx);
    }

    pub(in crate::workspace) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search = None;
        for cell in &self.cells {
            cell.editor.update(cx, |e, cx| e.close_search(cx));
            cell.search_outline.clear(cx);
        }
        cx.notify();
    }
}

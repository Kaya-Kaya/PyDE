//! A Python-only view of a notebook. Cell boundaries and LSP positions are
//! line based; byte offsets are translated separately for GPUI providers.
use super::{Completions, Ty, actions::Fix, hover::identifier_at};
use gpui::{App, AppContext, Task, Window};
use gpui_component::input::{
    CompletionProvider, DefinitionProvider, HoverProvider, Rope, RopeExt, TabSize,
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionResponse, CompletionTextEdit, Hover, Position,
    Range,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub index: usize,
    pub start: u32,
    pub byte: usize,
    end: Position,
}

impl Span {
    pub fn local(self, p: Position) -> Option<Position> {
        (p.line >= self.start && p <= self.end)
            .then(|| Position::new(p.line - self.start, p.character))
    }

    fn range(self, range: Range) -> Option<Range> {
        Some(Range::new(self.local(range.start)?, self.local(range.end)?))
    }

    fn fix(self, mut fix: Fix) -> Option<Fix> {
        fix.range = self.range(fix.range)?;
        for edit in &mut fix.edits {
            // Ruff may delete the line ending we supplied after the last line.
            if edit.range.end == Position::new(self.end.line + 1, 0) && edit.new_text.is_empty() {
                edit.range.end = self.end;
            }
            edit.range = self.range(edit.range)?;
        }
        Some(fix)
    }

    fn completion(self, item: &mut CompletionItem) -> Option<()> {
        match &mut item.text_edit {
            Some(CompletionTextEdit::Edit(e)) => e.range = self.range(e.range)?,
            Some(CompletionTextEdit::InsertAndReplace(e)) => {
                e.insert = self.range(e.insert)?;
                e.replace = self.range(e.replace)?;
            }
            None => (),
        }
        for edit in item.additional_text_edits.iter_mut().flatten() {
            // An auto-import at the top of the virtual file belongs at the
            // top of the requesting cell. Never replace another cell's code.
            let insertion = edit.new_text.trim_start();
            if edit.range.start.line < self.start
                && edit.range.start == edit.range.end
                && (insertion.starts_with("import ") || insertion.starts_with("from "))
            {
                edit.range = Range::default();
            } else {
                edit.range = self.range(edit.range)?;
            }
        }
        Some(())
    }
}

#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub text: Rope,
    pub spans: Vec<Span>,
    cells: Vec<Rope>,
    masked: Vec<u32>,
}

impl Snapshot {
    // Ordinary edits only need to re-mask one cell. The surrounding rope
    // remains shared with any in-flight language requests.
    pub fn update_cell(&mut self, index: usize, text: Rope) {
        let Ok(i) = self.spans.binary_search_by_key(&index, |s| s.index) else {
            return;
        };
        let old = self.spans[i];
        let replacement = Self::new([(index, text)]);
        let old_len = self.cells[i].len() + 2;
        let new_len = replacement.text.len();
        self.text
            .replace(old.byte..old.byte + old_len, &replacement.text.to_string());
        self.cells[i] = replacement.cells.into_iter().next().unwrap();
        let mut end = replacement.spans[0].end;
        end.line += old.start;
        self.spans[i].end = end;
        let first = self.masked.partition_point(|&line| line < old.start);
        let last = self.masked.partition_point(|&line| line <= old.end.line);
        for line in &mut self.masked[last..] {
            *line = *line - old.end.line + end.line;
        }
        self.masked.splice(
            first..last,
            replacement.masked.into_iter().map(|line| old.start + line),
        );
        for span in &mut self.spans[i + 1..] {
            span.byte = span.byte - old_len + new_len;
            span.start = span.start - old.end.line + end.line;
            span.end.line = span.end.line - old.end.line + end.line;
        }
    }

    pub fn new(cells: impl IntoIterator<Item = (usize, Rope)>) -> Self {
        let mut source = String::new();
        let mut spans = Vec::new();
        let mut masked = Vec::new();
        let mut start = 0;
        let mut originals = Vec::new();
        for (index, text) in cells {
            let byte = source.len();
            let mut end = text.offset_to_position(text.len());
            end.line += start;
            spans.push(Span {
                index,
                start,
                byte,
                end,
            });
            let code = text.to_string();
            let cell_magic = code.trim_start().starts_with("%%");
            for (row, line) in code.split('\n').enumerate() {
                let trimmed = line.trim_start();
                if cell_magic
                    || trimmed.starts_with(['%', '!', '?'])
                    || (trimmed.ends_with('?') && !trimmed.contains('#'))
                {
                    masked.push(start + row as u32);
                    // Preserve byte offsets for requests on subsequent lines.
                    if !line.is_empty() {
                        source.push('#');
                        source.extend(std::iter::repeat_n(' ', line.len() - 1));
                    }
                } else {
                    source.push_str(line);
                }
                source.push('\n');
            }
            source.push('\n');
            start = end.line + 2;
            originals.push(text);
        }
        Self {
            text: Rope::from(source.as_str()),
            spans,
            masked,
            cells: originals,
        }
    }

    pub(super) fn ruff_input(&self) -> String {
        let cells:Vec<_>=self.cells.iter().map(|text|serde_json::json!({"cell_type":"code","source":text.to_string(),"metadata":{},"outputs":[],"execution_count":null})).collect();
        serde_json::json!({"nbformat":4,"nbformat_minor":4,"metadata":{},"cells":cells}).to_string()
    }

    pub async fn diagnostics(
        &self,
        client: &Ty,
        path: Option<&std::path::Path>,
    ) -> (
        Vec<lsp_types::Diagnostic>,
        super::DiagnosticStatus,
        Vec<Fix>,
    ) {
        super::diagnostics::collect_source(Some(client), path, &self.text, Some(self)).await
    }

    pub fn locate(&self, pos: Position) -> Option<(Span, Position)> {
        if self.masked.binary_search(&pos.line).is_ok() {
            return None;
        }
        let i = self
            .spans
            .partition_point(|s| s.start <= pos.line)
            .checked_sub(1)?;
        let span = self.spans[i];
        Some((span, span.local(pos)?))
    }

    pub fn local_fix(&self, fix: Fix) -> Option<(usize, Fix)> {
        let (span, _) = self.locate(fix.range.start)?;
        Some((span.index, span.fix(fix)?))
    }
}

// The editor may request completions before its Change event reaches the
// notebook. Build the prefix from the last snapshot plus the live cell text.
pub(crate) struct CellProvider {
    pub snapshot: Rc<RefCell<Rc<Snapshot>>>,
    pub index: usize,
    pub client: Option<Ty>,
    pub tab: TabSize,
    pub kernel: Rc<dyn CompletionProvider>,
    pub method_name: Rc<std::cell::Cell<Option<usize>>>,
}

impl CellProvider {
    pub(crate) fn document(&self, text: &Rope) -> Option<(Span, Rope)> {
        let snapshot = self.snapshot.borrow();
        let i = snapshot
            .spans
            .binary_search_by_key(&self.index, |span| span.index)
            .ok()?;
        let mut span = snapshot.spans[i];
        let mut prefix = snapshot.text.clone();
        prefix.remove(span.byte..);
        prefix.insert(span.byte, &text.to_string());
        span.end = text.offset_to_position(text.len());
        span.end.line += span.start;
        Some((span, prefix))
    }
}

fn items(response: anyhow::Result<CompletionResponse>) -> Vec<CompletionItem> {
    match response {
        Ok(CompletionResponse::List(list)) => list.items,
        Ok(CompletionResponse::Array(items)) => items,
        Err(_) => vec![],
    }
}

impl CompletionProvider for CellProvider {
    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted.chars().count() == 1
            && inserted.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | ' '))
    }
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let runtime = self
            .kernel
            .completions(text, offset, trigger.clone(), window, cx);
        let Some((span, document)) = self.document(text) else {
            return runtime;
        };
        let python = Completions {
            client: self.client.clone(),
            tab: self.tab,
            method_name: Rc::new(std::cell::Cell::new(
                self.method_name.get().map(|offset| offset + span.byte),
            )),
        };
        let static_items = python.completions(&document, span.byte + offset, trigger, window, cx);
        let prefix = text
            .chars_at(offset)
            .reversed()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .map(char::len_utf8)
            .sum::<usize>();
        let replacement = Range::new(
            text.offset_to_position(offset - prefix),
            text.offset_to_position(offset),
        );
        cx.background_spawn(async move {
            let mut result = items(static_items.await);
            result.retain_mut(|item| span.completion(item).is_some());
            for item in &mut result {
                if item.text_edit.is_none() {
                    let name = item
                        .insert_text
                        .take()
                        .unwrap_or_else(|| item.label.clone());
                    item.text_edit = Some(CompletionTextEdit::Edit(lsp_types::TextEdit::new(
                        replacement,
                        name,
                    )));
                }
            }
            let mut labels = result
                .iter()
                .map(|i| i.label.clone())
                .collect::<std::collections::HashSet<_>>();
            let runtime = smol::future::race(async { items(runtime.await) }, async {
                smol::Timer::after(Duration::from_millis(if result.is_empty() {
                    800
                } else {
                    60
                }))
                .await;
                Vec::new()
            })
            .await;
            result.extend(
                runtime
                    .into_iter()
                    .filter(|item| labels.insert(item.label.clone())),
            );
            Ok(CompletionResponse::Array(result))
        })
    }
}

impl HoverProvider for CellProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<Hover>>> {
        let (Some(client), Some((span, document))) = (self.client.clone(), self.document(text))
        else {
            return Task::ready(Ok(None));
        };
        let cell = text.clone();
        cx.background_spawn(async move {
            let Some(range) = identifier_at(&cell.to_string(), offset) else {
                return Ok(None);
            };
            let mut hover = client
                .documented_hover(document, span.byte + range.start)
                .await?;
            if let Some(hover) = &mut hover {
                hover.range = Some(Range::new(
                    cell.offset_to_position(range.start),
                    cell.offset_to_position(range.end),
                ));
            }
            Ok(hover)
        })
    }
}

// GPUI's pointer-hover target must belong to this editor. Actual jumps are
// handled by Notebook, which can also activate a different cell.
impl DefinitionProvider for CellProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let (Some(client), Some((span, document))) = (&self.client, self.document(text)) else {
            return Task::ready(Ok(vec![]));
        };
        let request = client.definitions(&document, span.byte + offset, window, cx);
        cx.background_spawn(async move {
            let mut links = request.await?;
            links.retain_mut(|link| {
                let Some(selection) = span.range(link.target_selection_range) else {
                    return false;
                };
                link.target_selection_range = selection;
                link.target_range = span.range(link.target_range).unwrap_or(selection);
                link.origin_selection_range =
                    link.origin_selection_range.and_then(|r| span.range(r));
                true
            });
            Ok(links)
        })
    }
}

#[test]
fn incremental_notebook_edits_match_a_full_snapshot() {
    let mut cells = [
        (0, Rope::from("!first\nπ = 10")),
        (2, Rope::from("a = 1")),
        (3, Rope::from("%time a\nprint(a)")),
    ];
    let mut snapshot = Snapshot::new(cells.clone());
    for (i, source) in [
        (1, "!echo こんにちは\n\nprint(π)\n"),
        (0, ""),
        (2, "x"),
        (1, "%time x"),
    ] {
        cells[i].1 = Rope::from(source);
        snapshot.update_cell(cells[i].0, cells[i].1.clone());
        let full = Snapshot::new(cells.clone());
        assert_eq!(snapshot.text, full.text);
        assert_eq!(snapshot.masked, full.masked);
        assert_eq!(snapshot.ruff_input(), full.ruff_input());
        for (a, b) in snapshot.spans.iter().zip(full.spans) {
            assert_eq!((a.byte, a.start, a.end), (b.byte, b.start, b.end));
        }
    }
}

#[test]
fn notebook_positions_respect_unicode_magics_and_cell_boundaries() {
    let notebook = Snapshot::new([
        (1, Rope::from("!echo π\nvalue = '😀'\n")),
        (4, Rope::from("π = value.up")),
    ]);
    let span = notebook.spans[1];
    assert_eq!(span.start, 4);
    assert_eq!(
        notebook.text.offset_to_position(span.byte + "π = ".len()),
        Position::new(4, 4)
    );
    assert!(notebook.locate(Position::default()).is_none());
    assert!(notebook.locate(Position::new(3, 0)).is_none());
    let range = Range::new(Position::new(4, 10), Position::new(4, 12));
    let mut item = CompletionItem {
        text_edit: Some(CompletionTextEdit::Edit(lsp_types::TextEdit::new(
            range,
            "upper".into(),
        ))),
        ..Default::default()
    };
    span.completion(&mut item).unwrap();
    let Some(CompletionTextEdit::Edit(edit)) = item.text_edit else {
        panic!()
    };
    assert_eq!(
        edit.range,
        Range::new(Position::new(0, 10), Position::new(0, 12))
    );
    assert!(
        span.fix(Fix {
            range,
            title: String::new(),
            preferred: false,
            edits: vec![lsp_types::TextEdit::new(
                Range::new(Position::new(1, 0), range.end),
                String::new()
            )]
        })
        .is_none()
    );
}

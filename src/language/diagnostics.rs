use super::{
    Ty,
    actions::{Fix, ty_fixes},
    ruff,
};
use gpui_component::input::Rope;
use lsp_types::{Diagnostic, DiagnosticSeverity};
use serde::Deserialize;
use std::{path::Path, time::Duration};

#[derive(Deserialize)]
pub(super) struct Report {
    pub(super) items: Vec<Diagnostic>,
}

#[derive(Default)]
pub(crate) struct DiagnosticStatus {
    pub message: String,
    pub errors: usize,
    pub warnings: usize,
    pub info: usize,
}

pub(crate) async fn collect(
    client: Option<&Ty>,
    path: Option<&Path>,
    text: &Rope,
) -> (Vec<Diagnostic>, DiagnosticStatus, Vec<Fix>) {
    collect_source(client, path, text, None).await
}

pub(super) async fn collect_source(
    client: Option<&Ty>,
    path: Option<&Path>,
    text: &Rope,
    notebook: Option<&super::notebook::Snapshot>,
) -> (Vec<Diagnostic>, DiagnosticStatus, Vec<Fix>) {
    // Spawn from the UI thread: macOS dispatch workers mask SIGCHLD,
    // which can leave uvx waiting forever after Ruff exits.
    let source = text.to_string();
    let lint = smol::future::race(ruff::check_source(path, &source, notebook), async {
        smol::Timer::after(Duration::from_secs(10)).await;
        anyhow::bail!("Ruff timed out")
    });
    let report = async {
        let client = client.ok_or_else(|| anyhow::anyhow!("Invalid project path"))?;
        let report = client
            .request::<Report>("textDocument/diagnostic", text.clone(), None)
            .await?;
        let fixes = ty_fixes(client, text, &report.items)
            .await
            .unwrap_or_else(|err| {
                eprintln!("ty code actions: {err:#}");
                vec![]
            });
        Ok((report.items, fixes))
    };
    let (report, lint) = smol::future::zip(report, lint).await;
    let mut status = Vec::new();
    let mut fallback = |name, err: anyhow::Error| {
        eprintln!("{name}: {err:#}");
        status.push(format!("{name} unavailable"));
        (Vec::new(), Vec::new())
    };
    let (types, mut fixes) = report.unwrap_or_else(|err| fallback("ty", err));
    let (lint, lint_fixes) = lint.unwrap_or_else(|err| fallback("Ruff", err));
    let mut items = ruff::merge(types, lint);
    fixes.extend(lint_fixes);
    deduplicate(&mut items);
    if let Some(book) = notebook {
        items.retain(|item| book.locate(item.range.start).is_some());
    }
    let count = |severity| {
        items
            .iter()
            .filter(|d| d.severity == Some(severity))
            .count()
    };
    let status = DiagnosticStatus {
        message: status.join(" · "),
        errors: count(DiagnosticSeverity::ERROR),
        warnings: count(DiagnosticSeverity::WARNING),
        info: count(DiagnosticSeverity::INFORMATION),
    };
    (items, status, fixes)
}

fn deduplicate(items: &mut Vec<Diagnostic>) {
    // ruff::merge sorts by start position. Compare all findings at that
    // position, since another error can appear between two copies.
    let mut kept = Vec::<Diagnostic>::with_capacity(items.len());
    for item in items.drain(..) {
        let duplicate = kept
            .iter()
            .rev()
            .take_while(|d| d.range.start == item.range.start)
            .any(|d| {
                d.range.end == item.range.end
                    && d.severity == item.severity
                    && d.code == item.code
                    && d.source == item.source
                    && d.message == item.message
            });
        if !duplicate {
            kept.push(item);
        }
    }
    *items = kept;
}

#[test]
fn repeated_findings_are_removed_without_losing_overlapping_errors() {
    use lsp_types::{NumberOrString, Position, Range};

    let missing = Diagnostic {
        range: Range::new(Position::new(0, 4), Position::new(0, 8)),
        severity: Some(DiagnosticSeverity::ERROR),
        code: Some(NumberOrString::String("empty-body".into())),
        source: Some("ty".into()),
        message: "Missing return statement".into(),
        ..Default::default()
    };
    let mut other = missing.clone();
    other.message = "Incompatible override".into();
    other.code = Some(NumberOrString::String("override".into()));
    let mut elsewhere = missing.clone();
    elsewhere.range = Range::new(Position::new(3, 4), Position::new(3, 8));
    let mut items = vec![
        missing.clone(),
        other.clone(),
        missing.clone(),
        elsewhere.clone(),
    ];
    deduplicate(&mut items);
    assert_eq!(items, [missing, other, elsewhere]);
}

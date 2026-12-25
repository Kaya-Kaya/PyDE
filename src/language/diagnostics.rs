use super::{Zuban, ruff};
use gpui_component::input::Rope;
use lsp_types::{Diagnostic, DiagnosticSeverity};
use serde::Deserialize;
use std::{path::Path, time::Duration};

#[derive(Deserialize)]
pub(super) struct Report {
    pub(super) items: Vec<Diagnostic>,
}

pub(crate) async fn collect(
    client: Option<&Zuban>,
    path: Option<&Path>,
    text: &Rope,
) -> (Vec<Diagnostic>, String) {
    // Spawn from the UI thread: macOS dispatch workers mask SIGCHLD,
    // which can leave uvx waiting forever after Ruff exits.
    let source = text.to_string();
    let lint = smol::future::race(ruff::check(path, &source), async {
        smol::Timer::after(Duration::from_secs(10)).await;
        anyhow::bail!("Ruff timed out")
    });
    let report = async {
        let client = client.ok_or_else(|| anyhow::anyhow!("Invalid project path"))?;
        client
            .request::<Report>("textDocument/diagnostic", text.clone(), None)
            .await
    };
    let (report, lint) = smol::future::zip(report, lint).await;
    let mut status = Vec::new();
    let mut fallback = |name, err: anyhow::Error| {
        eprintln!("{name}: {err:#}");
        status.push(format!("{name} unavailable"));
        Vec::new()
    };
    let items = ruff::merge(
        report
            .map(|r| r.items)
            .unwrap_or_else(|err| fallback("Zuban", err)),
        lint.unwrap_or_else(|err| fallback("Ruff", err)),
    );
    let count = |severity| {
        items
            .iter()
            .filter(|d| d.severity == Some(severity))
            .count()
    };
    status.push(format!(
        "Errors: {}   Warnings: {}",
        count(DiagnosticSeverity::ERROR),
        count(DiagnosticSeverity::WARNING)
    ));
    (items, status.join(" · "))
}

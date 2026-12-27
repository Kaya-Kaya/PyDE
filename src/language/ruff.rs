use std::{io::ErrorKind, path::Path, process::Stdio};

use anyhow::{Result, ensure};
use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range};
use serde::Deserialize;
use smol::{future, io::AsyncWriteExt, process::Command};

#[derive(Deserialize)]
struct Location {
    row: u32,
    column: u32,
}

impl Location {
    fn position(self) -> Position {
        // Ruff uses one-based Unicode columns; the editor uses zero-based UTF-32.
        Position::new(self.row.saturating_sub(1), self.column.saturating_sub(1))
    }
}

#[derive(Deserialize)]
struct Finding {
    code: Option<String>,
    message: String,
    location: Location,
    end_location: Location,
}

pub async fn check(path: Option<&Path>, source: &str) -> Result<Vec<Diagnostic>> {
    let launch = |cmd: &mut Command| {
        cmd.args([
            "check",
            "--no-cache",
            "--no-fix",
            "--output-format=json",
            "--extend-select=A,B,E501,F401,F841",
            "--stdin-filename",
        ])
        .arg(path.unwrap_or_else(|| Path::new("untitled.py")))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    };
    let mut child = match launch(&mut Command::new("ruff")) {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            launch(Command::new("uvx").arg("ruff==0.17.8"))?
        }
        result => result?,
    };
    let mut input = child.stdin.take().unwrap();
    let (written, output) = future::zip(
        async move { input.write_all(source.as_bytes()).await },
        child.output(),
    )
    .await;
    let output = output?;
    // Exit 1 means the check completed and found problems.
    ensure!(
        matches!(output.status.code(), Some(0 | 1)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    written?;
    let findings: Vec<Finding> = serde_json::from_slice(&output.stdout)?;
    Ok(findings
        .into_iter()
        .map(|finding| {
            let code = finding.code.unwrap_or_else(|| "invalid-syntax".into());
            let severity = match code.as_str() {
                "invalid-syntax" | "E999" | "F821" | "F823" => DiagnosticSeverity::ERROR,
                _ => DiagnosticSeverity::WARNING,
            };
            Diagnostic {
                range: Range::new(finding.location.position(), finding.end_location.position()),
                severity: Some(severity),
                source: Some("Ruff".into()),
                code: Some(NumberOrString::String(code)),
                message: finding.message,
                ..Default::default()
            }
        })
        .collect())
}

fn code(d: &Diagnostic) -> Option<&str> {
    match &d.code {
        Some(NumberOrString::String(code)) => Some(code.as_str()),
        _ => None,
    }
}

pub fn merge(mut types: Vec<Diagnostic>, mut lint: Vec<Diagnostic>) -> Vec<Diagnostic> {
    // ty's unnecessary-code hints are for dimming text, not Problems entries.
    types.retain(|d| d.severity != Some(lsp_types::DiagnosticSeverity::HINT));
    types.sort_by_key(|d| d.range.start);
    lint.retain(|finding| {
        // Prefer the type checker's explanation for the same name or syntax error.
        // Keep unrelated lint findings even if their ranges intersect.
        let line = finding.range.start.line;
        let start = types.partition_point(|d| d.range.start.line < line);
        !types[start..]
            .iter()
            .take_while(|d| d.range.start.line == line)
            .any(|d| match (code(finding), code(d)) {
                (Some("invalid-syntax" | "E999"), Some("invalid-syntax")) => true,
                (
                    Some("F821" | "F823"),
                    Some("unresolved-reference" | "possibly-unresolved-reference"),
                )
                | (Some("F811"), Some("conflicting-declarations")) => {
                    d.range.start == finding.range.start
                }
                _ => d.range == finding.range && d.message == finding.message,
            })
    });
    types.extend(lint);
    types.sort_by_key(|d| d.range.start);
    types
}

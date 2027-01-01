use std::{io::ErrorKind, path::Path, process::Stdio};

use super::actions::Fix;
use anyhow::{Result, ensure};
use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range, TextEdit};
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
    cell: Option<usize>,
    code: Option<String>,
    message: String,
    location: Location,
    end_location: Location,
    fix: Option<Suggestion>,
    noqa_row: Option<usize>,
}

#[derive(Deserialize)]
struct Suggestion {
    message: Option<String>,
    applicability: String,
    edits: Vec<Edit>,
}

#[derive(Deserialize)]
struct Edit {
    location: Location,
    end_location: Location,
    content: String,
}

fn suppression(
    line: &str,
    row: usize,
    code: &str,
    tree: &impl std::ops::Deref<Target = Option<tree_sitter::Tree>>,
) -> Option<TextEdit> {
    let line = line.trim_end();
    if line.ends_with('\\') {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let directive = lower.rfind("# noqa:").filter(|&column| {
        // A quoted '# noqa:' is program text, not an existing directive.
        let point = tree_sitter::Point::new(row, column);
        tree.as_ref()
            .and_then(|t| t.root_node().descendant_for_point_range(point, point))
            .is_some_and(|node| node.kind() == "comment")
    });
    let (offset, addition) = if let Some(column) = directive {
        // Insert before any existing codes or trailing explanation.
        (column + "# noqa:".len(), format!(" {code},"))
    } else {
        (line.len(), format!("  # noqa: {code}"))
    };
    let pos = Position::new(row as u32, line[..offset].chars().count() as u32);
    Some(TextEdit::new(Range::new(pos, pos), addition))
}

async fn run(args: &[&str], path: &Path, source: &str) -> Result<std::process::Output> {
    let launch = |cmd: &mut Command| {
        cmd.args(args)
            .arg("--stdin-filename")
            .arg(path)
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
    written?;
    Ok(output?)
}

pub(crate) async fn format(
    path: &Path,
    source: &str,
    width: Option<std::num::NonZeroU8>,
) -> Result<String> {
    let mut args = vec!["format", "--no-cache"];
    let indent;
    if let Some(width) = width {
        indent = format!("indent-width={width}");
        args.extend(["--config", &indent]);
    }
    let output = future::race(run(&args, path, source), async {
        smol::Timer::after(std::time::Duration::from_secs(5)).await;
        anyhow::bail!("Ruff formatting timed out")
    })
    .await?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let formatted = String::from_utf8(output.stdout)?;
    ensure!(
        !formatted.trim().is_empty() || source.trim().is_empty(),
        "Ruff returned no code"
    );
    Ok(formatted.replace("\r\n", "\n"))
}

#[cfg(test)]
pub(super) async fn check(
    path: Option<&Path>,
    source: &str,
) -> Result<(Vec<Diagnostic>, Vec<Fix>)> {
    check_source(path, source, None).await
}

pub(super) async fn check_source(
    path: Option<&Path>,
    source: &str,
    notebook: Option<&super::notebook::Snapshot>,
) -> Result<(Vec<Diagnostic>, Vec<Fix>)> {
    let notebook_json = notebook.map(|book| book.ruff_input());
    let notebook_path = notebook.map(|_| {
        path.unwrap_or_else(|| Path::new("untitled.ipynb.py"))
            .with_extension("")
    });
    let output = run(
        &[
            "check",
            "--no-cache",
            "--no-fix",
            "--output-format=json",
            "--extend-select=A,B,E501,F401,F841,I001",
        ],
        notebook_path
            .as_deref()
            .or(path)
            .unwrap_or_else(|| Path::new("untitled.py")),
        notebook_json.as_deref().unwrap_or(source),
    )
    .await?;
    // Exit 1 means the check completed and found problems.
    ensure!(
        matches!(output.status.code(), Some(0 | 1)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let findings: Vec<Finding> = serde_json::from_slice(&output.stdout)?;
    let lines: Vec<_> = source.lines().collect();
    let tree = std::cell::LazyCell::new(|| {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .ok()?;
        parser.parse(source, None)
    });
    let mut fixes = Vec::new();
    let diagnostics = findings
        .into_iter()
        .filter_map(|mut finding| {
            // Ruff reports cell-local, one-based rows for .ipynb input. Merge
            // in virtual-document coordinates before mapping back to editors.
            if let Some(book) = notebook {
                let base = book.spans.get(finding.cell?.checked_sub(1)?)?.start;
                finding.location.row += base;
                finding.end_location.row += base;
                if let Some(row) = &mut finding.noqa_row {
                    *row += base as usize;
                }
                if let Some(fix) = &mut finding.fix {
                    for edit in &mut fix.edits {
                        edit.location.row += base;
                        edit.end_location.row += base;
                    }
                }
            }
            let code = finding.code.unwrap_or_else(|| "invalid-syntax".into());
            let range = Range::new(finding.location.position(), finding.end_location.position());
            if let Some(fix) = finding.fix
                && !fix.edits.is_empty()
            {
                let safe = fix.applicability == "safe";
                let message = fix.message.unwrap_or_else(|| finding.message.clone());
                fixes.push(Fix {
                    range,
                    title: if safe {
                        format!("{message} ({code})")
                    } else {
                        format!("Unsafe: {message} ({code})")
                    },
                    preferred: safe,
                    edits: fix
                        .edits
                        .into_iter()
                        .map(|edit| {
                            TextEdit::new(
                                Range::new(edit.location.position(), edit.end_location.position()),
                                edit.content,
                            )
                        })
                        .collect(),
                });
            }
            if !matches!(code.as_str(), "invalid-syntax" | "E999")
                && let Some(row) = finding.noqa_row.and_then(|n| n.checked_sub(1))
                && let Some(line) = lines.get(row)
                && let Some(edit) = suppression(line, row, &code, &tree)
            {
                fixes.push(Fix {
                    range,
                    title: format!("Ignore {code}"),
                    preferred: false,
                    edits: vec![edit],
                });
            }
            let severity = match code.as_str() {
                "invalid-syntax" | "E999" | "F821" | "F823" => DiagnosticSeverity::ERROR,
                _ => DiagnosticSeverity::WARNING,
            };
            Some(Diagnostic {
                range,
                severity: Some(severity),
                source: Some("Ruff".into()),
                code: Some(NumberOrString::String(code)),
                message: finding.message,
                ..Default::default()
            })
        })
        .collect();
    Ok((diagnostics, fixes))
}

fn code(d: &Diagnostic) -> Option<&str> {
    match &d.code {
        Some(NumberOrString::String(code)) => Some(code.as_str()),
        _ => None,
    }
}

pub fn merge(mut types: Vec<Diagnostic>, mut lint: Vec<Diagnostic>) -> Vec<Diagnostic> {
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

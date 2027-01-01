use std::{fs, io::Write, path::PathBuf};

use anyhow::{Context, Result, ensure};
use gpui_component::input::Rope;
use tempfile::NamedTempFile;

#[derive(Clone, Copy, Default)]
pub(crate) enum FileKind {
    #[default]
    Python,
    Notebook,
    Markdown,
}

impl FileKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Python => "py",
            Self::Notebook => "ipynb",
            Self::Markdown => "md",
        }
    }
}

#[derive(Default)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub saved: Rope,
    crlf: bool,
    pub(crate) untitled_kind: FileKind,
}

impl Document {
    pub(crate) fn untitled(kind: FileKind) -> Self {
        let mut document = Self {
            untitled_kind: kind,
            ..Self::default()
        };
        if matches!(kind, FileKind::Notebook) {
            let notebook = serde_json::json!({
                "nbformat": 4, "nbformat_minor": 5,
                "metadata": {"kernelspec": {"name": "python3", "display_name": "Python 3", "language": "python"}},
                "cells": [{"id": uuid::Uuid::new_v4(), "cell_type": "code", "metadata": {},
                    "execution_count": null, "outputs": [], "source": []}]
            });
            document.saved = Rope::from(format!("{notebook:#}\n").as_str());
        }
        document
    }

    pub(crate) fn is_notebook(&self) -> bool {
        self.path
            .as_ref()
            .map_or(matches!(self.untitled_kind, FileKind::Notebook), |path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("ipynb"))
            })
    }

    pub fn is_python(&self) -> bool {
        self.path.as_deref().map_or(
            matches!(self.untitled_kind, FileKind::Python),
            Self::is_python_path,
        )
    }

    pub(crate) fn editor_language(&self) -> &'static str {
        if self.is_python() {
            return "python";
        }
        let markdown =
            self.path
                .as_ref()
                .map_or(matches!(self.untitled_kind, FileKind::Markdown), |path| {
                    path.extension().is_some_and(|ext| {
                        ["md", "markdown", "mdx"]
                            .iter()
                            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                    })
                });
        if markdown { "markdown" } else { "text" }
    }

    pub(crate) fn is_python_path(path: &std::path::Path) -> bool {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["py", "pyw", "pyi", "pyx", "pxd"]
                    .iter()
                    .any(|kind| ext.eq_ignore_ascii_case(kind))
            })
    }

    pub fn from_args() -> Result<(Option<PathBuf>, Vec<Self>)> {
        let mut folder = None;
        let mut files = Vec::new();
        for path in std::env::args_os().skip(1).map(PathBuf::from) {
            if path.is_dir() {
                ensure!(folder.is_none(), "Open one folder at a time");
                folder = Some(path.canonicalize()?);
            } else {
                files.push(
                    Self::open(&path).with_context(|| format!("Cannot open {}", path.display()))?,
                );
            }
        }
        Ok((folder, files))
    }

    pub fn open(path: &std::path::Path) -> Result<Self> {
        let path = path.canonicalize()?;
        ensure!(path.is_file(), "Expected a regular file");
        let text = fs::read_to_string(&path)?;
        Ok(Self {
            path: Some(path),
            crlf: text.contains("\r\n"),
            saved: Rope::from(text.replace("\r\n", "\n").as_str()),
            ..Self::default()
        })
    }

    pub fn is_dirty(&self, current: &Rope) -> bool {
        current != &self.saved
    }

    pub fn save(&mut self, path: PathBuf, current: &Rope) -> Result<()> {
        let mut text = current.to_string();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        // Only replace the original and advance the snapshot after a complete write.
        let mut file = NamedTempFile::new_in(path.parent().context("Invalid save path")?)?;
        file.write_all(text.as_bytes())?;
        if path.try_exists()? {
            let metadata = path.metadata()?;
            ensure!(
                metadata.is_file() && !metadata.permissions().readonly(),
                "File is not writable"
            );
            file.as_file().set_permissions(metadata.permissions())?;
        }
        file.persist(&path)?;
        self.path = Some(path);
        self.saved = current.clone();
        Ok(())
    }
}

#[test]
fn save_preserves_line_endings_and_only_commits_successful_writes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("my script.py");
    fs::write(&path, "x = 1\r\n")?;
    let mut doc = Document::open(&path)?;
    let edited = Rope::from("x = '🐍'\n");
    assert!(!doc.is_dirty(&Rope::from("x = 1\n")));
    assert!(
        doc.save(dir.path().join("missing/file.py"), &edited)
            .is_err()
    );
    assert!(doc.is_dirty(&edited));
    doc.save(path.clone(), &edited)?;
    assert!(!doc.is_dirty(&edited));
    assert_eq!(fs::read_to_string(path)?, "x = '🐍'\r\n");
    Ok(())
}

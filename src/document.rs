use std::{fs, io::Write, path::PathBuf};

use anyhow::{Context, Result, ensure};
use gpui_component::input::Rope;
use tempfile::NamedTempFile;

#[derive(Default)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub saved: Rope,
    crlf: bool,
}

impl Document {
    pub fn from_args() -> Result<Self> {
        let mut args = std::env::args_os().skip(1);
        let Some(path) = args.next() else {
            return Ok(Self::default());
        };
        ensure!(args.next().is_none(), "Usage: pyde [file.py]");
        let path = PathBuf::from(path);
        Self::open(&path).with_context(|| format!("Cannot open {}", path.display()))
    }

    pub fn open(path: &std::path::Path) -> Result<Self> {
        let path = path.canonicalize()?;
        ensure!(path.is_file(), "Expected a regular file");
        let text = fs::read_to_string(&path)?;
        Ok(Self {
            path: Some(path),
            crlf: text.contains("\r\n"),
            saved: Rope::from(text.replace("\r\n", "\n").as_str()),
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

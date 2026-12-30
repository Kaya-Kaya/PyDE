//! Personal workspace identity and machine-local editor state.
use super::metadata::{read, update_workspace, workspace, write};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    last_known_path: PathBuf,
    pinned_tabs: Vec<PathBuf>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

pub(crate) fn key(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

pub(crate) struct Session {
    root: PathBuf,
    directory: PathBuf,
    id: Option<Uuid>,
    data: Stored,
}

impl Session {
    pub fn open(root: &Path) -> Result<Self> {
        let directory = dirs::config_dir()
            .ok_or_else(|| anyhow::anyhow!("Missing configuration directory"))?
            .join("pyde/workspaces");
        Self::at(root, directory)
    }

    fn at(root: &Path, directory: PathBuf) -> Result<Self> {
        let state = workspace(root)?;
        let mut session = Self {
            root: root.to_owned(),
            directory,
            id: None,
            data: Stored::default(),
        };
        if let Some(id) = state.get("id") {
            if let Some(id) = id.as_str().and_then(|s| Uuid::parse_str(s).ok()) {
                let source = read(&session.directory.join(format!("{id}.json")))?;
                if !source.is_empty() {
                    session.data = serde_json::from_str(&source)?;
                    if session.data.last_known_path == root {
                        session.id = Some(id);
                    }
                }
            }
            if session.id.is_none() {
                session.save()?;
            }
        }
        Ok(session)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.data
            .pinned_tabs
            .iter()
            .map(|p| self.root.join(p))
            .collect()
    }
    pub fn pins(&mut self, paths: Vec<PathBuf>) -> Result<()> {
        if paths.is_empty() && self.data.pinned_tabs.is_empty() {
            return Ok(());
        }
        let mut next: Vec<_> = paths
            .iter()
            .map(|p| p.strip_prefix(&self.root).unwrap_or(p).to_owned())
            .collect();
        for (index, path) in self.data.pinned_tabs.iter().enumerate() {
            if !next.contains(path) && !self.root.join(path).is_file() {
                next.insert(index.min(next.len()), path.clone());
            }
        }
        self.data.pinned_tabs = next;
        self.save()
    }
    fn save(&mut self) -> Result<()> {
        let id = self.id.unwrap_or_else(Uuid::new_v4);
        self.data.last_known_path = self.root.clone();
        write(
            &self.directory.join(format!("{id}.json")),
            &serde_json::to_string_pretty(&self.data)?,
        )?;
        if self.id.is_none() {
            update_workspace(&self.root, |state| {
                state.insert("id".into(), id.to_string().into());
            })?;
            self.id = Some(id);
        }
        Ok(())
    }
}

#[test]
fn copied_and_moved_roots_get_independent_sessions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("state");
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let mut first = Session::at(&a, dir.clone())?;
    assert!(!a.exists());
    first.pins(vec![a.join("code.py")])?;
    write(
        &b.join(".pyde/workspace.json"),
        &read(&a.join(".pyde/workspace.json"))?,
    )?;
    let copy = Session::at(&b, dir.clone())?;
    assert_ne!(first.id, copy.id);
    assert_eq!(copy.paths(), [b.join("code.py")]);
    let c = tmp.path().join("c");
    std::fs::rename(&b, &c)?;
    let moved = Session::at(&c, dir)?;
    assert_ne!(copy.id, moved.id);
    assert_eq!(moved.paths(), [c.join("code.py")]);
    Ok(())
}

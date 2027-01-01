//! Personal workspace identity and machine-local editor state.
use super::{
    credentials::{Credential, Variables},
    metadata::{read, update_workspace, workspace, write},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};
use uuid::Uuid;

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    last_known_path: PathBuf,
    pinned_tabs: Vec<PathBuf>,
    #[serde(default)]
    trusted_runs: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    credentials: BTreeMap<String, Uuid>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

pub(crate) fn key(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

pub(crate) type SharedSession = Rc<RefCell<Session>>;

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

    pub(super) fn at(root: &Path, directory: PathBuf) -> Result<Self> {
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
                    // Do not silently discard or re-save plaintext secrets.
                    ensure!(
                        !session.data.extra.contains_key("private_environment"),
                        "Workspace contains plaintext private variables. Secure them and remove the private_environment field before using this workspace."
                    );
                    if session.data.last_known_path == root {
                        session.id = Some(id);
                    } else {
                        // A copy or move inherits editor state, not execution permission.
                        session.data.trusted_runs = false;
                        session.data.credentials.clear();
                    }
                }
            }
            if session.id.is_none() {
                session.save()?;
            }
        }
        Ok(session)
    }

    pub fn runs_trusted(&self) -> bool {
        self.data.trusted_runs
    }

    pub(super) fn credential(&self, name: &str) -> Option<Credential> {
        Some(Credential(self.id?, *self.data.credentials.get(name)?))
    }

    pub(super) fn edit_environment(
        &mut self,
        old: Option<&str>,
        new: Option<(&str, &Variables)>,
        write_project: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let existing = old.and_then(|name| self.credential(name));
        if let Some((name, _)) = new {
            ensure!(
                old == Some(name) || !self.data.credentials.contains_key(name),
                "Another configuration already owns private variables with this name"
            );
        }
        let new = new.filter(|(_, vars)| !vars.is_empty());
        if existing.is_none() && new.is_none() {
            return write_project();
        }
        if self.id.is_none() {
            self.save()?;
        }
        let workspace_id = self.id.context("Workspace ID is unavailable")?;
        let credential = existing.unwrap_or_else(|| Credential(workspace_id, Uuid::new_v4()));
        let previous = existing.map(Credential::read).transpose()?;
        let changed = previous.as_ref() != new.map(|(_, vars)| vars);
        if changed {
            match new {
                Some((_, vars)) => credential.write(vars)?,
                None => credential.delete()?,
            }
        }
        let before = self.data.credentials.clone();
        if let Some(name) = old {
            self.data.credentials.remove(name);
        }
        if let Some((name, _)) = new {
            self.data.credentials.insert(name.to_owned(), credential.1);
        }
        let update = before != self.data.credentials;
        let saved = if update { self.save() } else { Ok(()) };
        let restore_file = update && saved.is_ok();
        if let Err(error) = saved.and_then(|_| write_project()) {
            self.data.credentials = before;
            let rollback = if !changed {
                Ok(())
            } else if let Some(vars) = previous {
                credential.write(&vars)
            } else {
                credential.delete()
            };
            if restore_file {
                self.save()
                    .context("Cannot restore workspace credential references")?;
            }
            rollback.context("Cannot restore the previous OS credential")?;
            return Err(error);
        }
        Ok(())
    }

    pub fn trust_runs(&mut self) -> Result<()> {
        if self.data.trusted_runs {
            return Ok(());
        }
        self.data.trusted_runs = true;
        if let Err(error) = self.save() {
            self.data.trusted_runs = false;
            return Err(error);
        }
        Ok(())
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
fn credential_failures_do_not_publish_partial_changes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    let directory = tmp.path().join("workspaces");
    let mut session = Session::at(&root, directory.clone())?;
    let original = Variables::from([("TOKEN".into(), "original".into())]);
    session.edit_environment(None, Some(("Demo", &original)), || Ok(()))?;
    let credential = session.credential("Demo").unwrap();
    let changed = Variables::from([("TOKEN".into(), "replacement".into())]);
    assert!(
        session
            .edit_environment(Some("Demo"), Some(("Renamed", &changed)), || anyhow::bail!(
                "read-only project"
            ))
            .is_err()
    );
    let mut session = Session::at(&root, directory.clone())?;
    assert!(session.credential("Renamed").is_none());
    assert_eq!(session.credential("Demo").unwrap().read()?, original);
    credential.delete()?;
    let mut published = false;
    assert!(
        session
            .edit_environment(Some("Demo"), Some(("Demo", &changed)), || {
                published = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!published);
    assert!(
        Session::at(&root, directory)?
            .credential("Demo")
            .unwrap()
            .read()
            .is_err()
    );
    Ok(())
}

#[test]
fn copied_and_moved_roots_get_independent_sessions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("state");
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let mut first = Session::at(&a, dir.clone())?;
    assert!(!a.exists());
    assert!(!first.runs_trusted());
    first.trust_runs()?;
    first.pins(vec![a.join("code.py")])?;
    assert!(Session::at(&a, dir.clone())?.runs_trusted());
    assert!(!workspace(&a)?.contains_key("trusted_runs"));
    write(
        &b.join(".pyde/workspace.json"),
        &read(&a.join(".pyde/workspace.json"))?,
    )?;
    let mut copy = Session::at(&b, dir.clone())?;
    assert!(!copy.runs_trusted());
    copy.trust_runs()?;
    assert_ne!(first.id, copy.id);
    assert_eq!(copy.paths(), [b.join("code.py")]);
    let c = tmp.path().join("c");
    std::fs::rename(&b, &c)?;
    let moved = Session::at(&c, dir)?;
    assert!(!moved.runs_trusted());
    assert_ne!(copy.id, moved.id);
    assert_eq!(moved.paths(), [c.join("code.py")]);
    Ok(())
}

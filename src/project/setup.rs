//! Explicit setup. Convert manifests in isolation, then publish only the new
//! pyproject and let uv resolve it in the original project directory.
use super::{
    Project, Runtime,
    environment::{self, Detection, checked},
    metadata, venv_python,
};
use anyhow::{Context, Result, bail, ensure};
use smol::process::Command;
use std::{
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, value};

const INPUTS: &[&str] = &[
    "pyproject.toml",
    "uv.lock",
    ".python-version",
    "requirements.txt",
    "requirements-dev.txt",
    "requirements.in",
    "requirements-dev.in",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    ".pyde/project.toml",
    ".pyde/workspace.json",
];

struct Backup {
    root: PathBuf,
    dir: PathBuf,
    restore: Vec<&'static str>,
}

impl Backup {
    fn new(root: &Path) -> Result<Self> {
        ensure!(
            !root.join(".pyde").is_symlink(),
            "Cannot back up linked metadata"
        );
        let dir = root.join(format!(".pyde/uv-backup-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join(".pyde"))?;
        fs::write(dir.join(".gitignore"), "*\n")?;
        for name in INPUTS {
            let path = root.join(name);
            ensure!(!path.is_symlink(), "Cannot migrate linked {name}");
            if path.try_exists()? {
                fs::copy(path, dir.join(name))?;
            }
        }
        Ok(Self {
            root: root.into(),
            dir,
            restore: vec![],
        })
    }
}
impl Drop for Backup {
    fn drop(&mut self) {
        for name in &self.restore {
            let path = self.root.join(name);
            let saved = self.dir.join(name);
            let result = if saved.exists() {
                fs::copy(saved, path).map(|_| ())
            } else if path.exists() {
                fs::remove_file(path)
            } else {
                Ok(())
            };
            if let Err(e) = result {
                eprintln!("Restore {name} from {}: {e}", self.dir.display());
            }
        }
    }
}

async fn convert(root: &Path, state: &Detection) -> Result<String> {
    let temp = tempfile::tempdir()?;
    let name = root.file_name().context("Select a project folder")?;
    let stage = temp.path().join(name);
    fs::create_dir(&stage)?;
    for name in INPUTS.iter().filter(|n| !n.starts_with(".pyde/")) {
        if root.join(name).is_file() {
            fs::copy(root.join(name), stage.join(name))?;
        }
    }
    let manifest = stage.join("pyproject.toml");
    let original = metadata::read(&manifest)?.parse::<DocumentMut>()?;
    let source = if stage.join("poetry.lock").exists()
        || original.get("tool").and_then(|t| t.get("poetry")).is_some()
    {
        Some("poetry")
    } else if stage.join("Pipfile").exists() {
        Some("pipenv")
    } else if stage.join("requirements.in").exists() || stage.join("requirements-dev.in").exists() {
        Some("pip-tools")
    } else if stage.join("requirements.txt").exists() || stage.join("requirements-dev.txt").exists()
    {
        Some("pip")
    } else {
        None
    };
    if let Some(manager) = source {
        // The converter treats an existing dependency array as authoritative.
        // Collect its imports separately so neither source wins by accident.
        let mut staged = original.clone();
        if let Some(project) = staged
            .get_mut("project")
            .and_then(|v| v.as_table_like_mut())
        {
            project.remove("dependencies");
        }
        if let Some(groups) = staged
            .get_mut("dependency-groups")
            .and_then(|v| v.as_table_like_mut())
        {
            groups.remove("dev");
        }
        if manifest.exists() {
            fs::write(&manifest, staged.to_string())?;
        }
        let mut cmd = Command::new("uvx");
        cmd.current_dir(&stage).args([
            "migrate-to-uv==0.12.0",
            "--skip-lock",
            "--keep-current-data",
            "--keep-current-build-backend",
            "--package-manager",
            manager,
        ]);
        if manager == "pip-tools" {
            cmd.args([
                "--requirements-file",
                "requirements.in",
                "--dev-requirements-file",
                "requirements-dev.in",
            ]);
        }
        checked(&mut cmd).await.context("Converting dependencies")?;
    }
    let mut doc = metadata::read(&manifest)?.parse::<DocumentMut>()?;
    for (section, key) in [("project", "dependencies"), ("dependency-groups", "dev")] {
        if let Some(previous) = original
            .get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_array())
        {
            let mut merged = previous.clone();
            if let Some(imports) = doc
                .get(section)
                .and_then(|s| s.get(key))
                .and_then(|v| v.as_array())
            {
                for item in imports {
                    if !merged.iter().any(|v| v.as_str() == item.as_str()) {
                        merged.push_formatted(item.clone());
                    }
                }
            }
            doc[section][key] = value(merged);
        }
    }
    if !doc.contains_key("project") {
        let name = name
            .to_string_lossy()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let name = name.trim_matches('-');
        doc["project"]["name"] = value(if name.is_empty() { "project" } else { name });
        doc["project"]["version"] = value("0.1.0");
    }
    if let Some(spec) = &state.requirement {
        doc["project"]["requires-python"] = value(spec.as_str());
    }
    if let Some(build) = original.get("build-system") {
        doc["build-system"] = build.clone();
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Python 3"]
    fn switching_from_uv_persists_the_shared_manager_and_personal_interpreter() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let path = root.join(".pyde/project.toml");
        metadata::write(
            &path,
            "[environment]\nmanager = 'uv'\n\n[[run]]\nname = 'Demo'\n",
        )?;
        fs::write(root.join("uv.lock"), "")?;
        fs::write(
            root.join("pyproject.toml"),
            "[project]\nrequires-python = '>=3'\n",
        )?;
        let python = PathBuf::from(smol::block_on(checked(Command::new("python3").args([
            "-I",
            "-c",
            "import sys; print(sys.executable)",
        ])))?);
        smol::block_on(select(root, python.clone(), false, false))?;

        let config = metadata::read(&path)?.parse::<toml::Table>()?;
        assert_eq!(config["environment"]["manager"].as_str(), Some("python"));
        assert_eq!(
            config["environment"]["requires-python"].as_str(),
            Some(">=3")
        );
        assert_eq!(config["run"][0]["name"].as_str(), Some("Demo"));
        let reopened = environment::detect(root)?;
        assert_eq!(reopened.manager.as_deref(), Some("python"));
        assert_eq!(reopened.project.unwrap().interpreter(), Some(python));
        Ok(())
    }

    #[test]
    #[ignore = "requires uvx and migrate-to-uv"]
    fn migration_imports_both_groups_without_touching_sources() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("example");
        fs::create_dir(&root)?;
        fs::write(root.join("requirements.txt"), "requests>=2\n")?;
        fs::write(root.join("requirements-dev.txt"), "pytest\n")?;
        let original = "[project]\nname='example'\nversion='2.0'\ndependencies=['idna']\n[tool.ruff]\nline-length=100\n";
        fs::write(root.join("pyproject.toml"), original)?;
        let state = environment::detect(&root)?;
        let converted = smol::block_on(convert(&root, &state))?;
        let result = converted.parse::<toml::Table>()?;
        assert_eq!(result["project"]["version"].as_str(), Some("2.0"));
        assert_eq!(
            result["tool"]["ruff"]["line-length"].as_integer(),
            Some(100)
        );
        for package in ["requests", "idna"] {
            assert!(
                result["project"]["dependencies"]
                    .to_string()
                    .contains(package),
                "{converted}"
            );
        }
        assert!(
            result["dependency-groups"]["dev"]
                .to_string()
                .contains("pytest")
        );
        assert_eq!(fs::read_to_string(root.join("pyproject.toml"))?, original);
        assert_eq!(
            fs::read_to_string(root.join("requirements.txt"))?,
            "requests>=2\n"
        );
        Ok(())
    }

    #[test]
    fn abandoned_migration_restores_previous_manifest_and_missing_lock() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        fs::write(root.join("pyproject.toml"), "# original")?;
        let mut backup = Backup::new(root)?;
        backup.restore.extend(["pyproject.toml", "uv.lock"]);
        fs::write(root.join("pyproject.toml"), "# converted")?;
        fs::write(root.join("uv.lock"), "partial")?;
        drop(backup);
        assert_eq!(
            fs::read_to_string(root.join("pyproject.toml"))?,
            "# original"
        );
        assert!(!root.join("uv.lock").exists());
        Ok(())
    }
}

pub fn migration_blocker(root: &Path) -> Option<&'static str> {
    let py = metadata::read(&root.join("pyproject.toml"))
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    let tool = |k: &str| py.get("tool").and_then(|v| v.get(k)).is_some();
    let has = |name: &str| root.join(name).is_file();
    if has("environment.yml") || has("environment.yaml") || has("pdm.lock") || tool("pdm") {
        return Some("Conda and PDM projects require a manually selected interpreter.");
    }
    if (has("Pipfile") || has("Pipfile.lock")) && (has("poetry.lock") || tool("poetry")) {
        return Some("Resolve conflicting Poetry and Pipenv metadata before migration.");
    }
    None
}

pub fn save_broken_environment(root: &Path) -> Result<()> {
    ensure!(
        environment::detect(root)?.repair,
        "The environment changed. Reopen setup to review it."
    );
    let path = root.join(".venv");
    ensure!(
        path.is_dir() && !path.is_symlink(),
        "Move the linked or invalid .venv manually before repair."
    );
    fs::rename(
        path,
        root.join(format!(".venv-backup-{}", uuid::Uuid::new_v4())),
    )?;
    Ok(())
}

pub async fn sync(root: &Path, migrate: bool) -> Result<()> {
    let state = environment::detect(root)?;
    let project = Project {
        root: root.into(),
        runtime: Runtime::Uv,
    };
    environment::prepare(&project).await?;
    ensure!(
        migrate || state.manager.as_deref() == Some("uv"),
        "Project changed. Review migration first."
    );
    let mut backup = if migrate {
        if let Some(message) = migration_blocker(root) {
            bail!(message);
        }
        let mut backup = Backup::new(root)?;
        let converted = convert(root, &state).await?;
        metadata::write(&root.join("pyproject.toml"), &converted)?;
        backup.restore.extend(["pyproject.toml", "uv.lock"]);
        Some(backup)
    } else {
        None
    };
    checked(Command::new("uv").current_dir(root).arg("sync"))
        .await
        .context("Syncing dependencies")?;
    if let Some(b) = &mut backup {
        b.restore
            .extend([".pyde/project.toml", ".pyde/workspace.json"]);
    }
    metadata::configure(&project, None, None)?;
    if let Some(b) = &mut backup {
        b.restore.clear();
    }
    Ok(())
}

pub async fn select(root: &Path, python: PathBuf, venv: bool, install: bool) -> Result<()> {
    let state = environment::detect(root)?;
    let version = environment::version(&python).await?;
    if let Some(spec) = &state.requirement {
        ensure!(
            spec.parse::<pep440_rs::VersionSpecifiers>()?
                .contains(&version),
            "Python {version} does not satisfy {spec}"
        );
    }
    let target = if venv {
        venv_python(root)
    } else {
        python.clone()
    };
    let project = Project {
        root: root.into(),
        runtime: Runtime::Python(target.clone()),
    };
    if venv {
        if root.join(".venv").try_exists()? {
            environment::prepare(&Project {
                root: root.into(),
                runtime: Runtime::Uv,
            })
            .await?;
        } else {
            environment::create_venv(root, &python).await?;
        }
    }
    if install {
        let mut cmd = Command::new(&target);
        cmd.current_dir(root).args(["-m", "pip", "install"]);
        for name in ["requirements.txt", "requirements-dev.txt"] {
            if root.join(name).is_file() {
                cmd.args(["-r", name]);
            }
        }
        checked(&mut cmd).await?;
    }
    metadata::configure(
        &project,
        state.requirement.as_deref(),
        venv.then_some(python.as_path()),
    )
}

//! Inspect metadata without running project code. Only explicit setup or execution
//! may create an environment, install packages, or change a dependency manifest.
use super::{Project, Runtime, metadata, venv_python};
use anyhow::{Result, bail, ensure};
use pep440_rs::{Version, VersionSpecifiers};
use smol::process::Command;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct Detection {
    pub manager: Option<String>,
    pub requirement: Option<String>,
    pub pin: Option<String>,
    pub dependencies: Vec<String>,
    pub project: Option<Project>,
    pub notice: Option<String>,
    pub base: Option<PathBuf>,
    pub python_project: bool,
    pub needs_choice: bool,
    pub repair: bool,
    pub version: Option<String>,
}

pub fn requirement(version: &Version, pin: bool, exact: bool) -> String {
    let minor = version.release()[1];
    if !pin {
        format!(">=3.{minor}")
    } else if exact {
        format!("=={version}")
    } else {
        format!("==3.{minor}.*")
    }
}

pub async fn version(python: &Path) -> Result<Version> {
    let mut command = Command::new(python);
    command
        .args([
            "-I",
            "-S",
            "-c",
            "import sys; print('.'.join(map(str,sys.version_info[:3])))",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::null());
    let output = smol::future::race(
        async { Ok::<_, anyhow::Error>(command.output().await?) },
        async {
            smol::Timer::after(Duration::from_secs(5)).await;
            bail!("Interpreter timed out")
        },
    )
    .await?;
    ensure!(
        output.status.success(),
        "Invalid Python interpreter: {}",
        python.display()
    );
    let v: Version = std::str::from_utf8(&output.stdout)?.trim().parse()?;
    ensure!(
        v.release().len() >= 3 && v.release()[0] == 3,
        "Select a Python 3 interpreter"
    );
    Ok(v)
}

fn compatible(v: &Version, spec: Option<&str>) -> Result<bool> {
    Ok(match spec {
        Some(s) => s.parse::<VersionSpecifiers>()?.contains(v),
        None => true,
    })
}

fn installed_version(path: &Path) -> Option<Version> {
    let cfg = fs::read_to_string(path.parent()?.parent()?.join("pyvenv.cfg")).ok()?;
    cfg.lines().find_map(|line| {
        let (key, val) = line.split_once('=')?;
        matches!(key.trim(), "version" | "version_info")
            .then(|| val.trim().parse().ok())
            .flatten()
    })
}

pub fn detect(root: &Path) -> Result<Detection> {
    let config = metadata::read(&root.join(".pyde/project.toml"))?.parse::<toml::Table>()?;
    let env = config.get("environment");
    let workspace = metadata::workspace(root)?;
    let path = |key: &str| {
        workspace
            .get(key)
            .and_then(|v| v.as_str())
            .map(|p| root.join(p))
    };
    let chosen = path("interpreter");
    let base = path("base_interpreter");
    let explicit = env.and_then(|v| v.get("manager")).and_then(|v| v.as_str());
    let py = metadata::read(&root.join("pyproject.toml"))?.parse::<toml::Table>()?;
    let project = py.get("project");
    let tool = |k: &str| py.get("tool").and_then(|t| t.get(k)).is_some();
    let exists = |p: &str| root.join(p).is_file();
    let pin = metadata::read(&root.join(".python-version"))?
        .lines()
        .map(str::trim)
        .find(|v| !v.is_empty() && !v.starts_with('#'))
        .map(str::to_owned);
    let requirement = env
        .and_then(|v| v.get("requires-python"))
        .or_else(|| project.and_then(|p| p.get("requires-python")))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    if let Some(spec) = &requirement {
        spec.parse::<VersionSpecifiers>()?;
    }
    let mut managers = Vec::new();
    for (name, found) in [
        ("uv", exists("uv.lock") || tool("uv")),
        ("poetry", exists("poetry.lock") || tool("poetry")),
        ("pipenv", exists("Pipfile") || exists("Pipfile.lock")),
        ("pdm", exists("pdm.lock") || tool("pdm")),
        (
            "conda",
            exists("environment.yml") || exists("environment.yaml"),
        ),
    ] {
        if found {
            managers.push(name);
        }
    }
    let mut dependencies: Vec<_> = [
        "requirements.txt",
        "requirements-dev.txt",
        "requirements.in",
        "requirements-dev.in",
        "Pipfile",
        "poetry.lock",
        "pdm.lock",
        "environment.yml",
        "environment.yaml",
        "uv.lock",
    ]
    .into_iter()
    .filter(|p| exists(p))
    .map(str::to_owned)
    .collect();
    if project
        .and_then(|p| p.get("dependencies"))
        .and_then(|v| v.as_array())
        .is_some_and(|v| !v.is_empty())
        || py.contains_key("dependency-groups")
        || tool("poetry")
        || py.contains_key("build-system")
    {
        dependencies.push("pyproject.toml".into());
    }
    if managers.is_empty() {
        if exists("requirements.in") || exists("requirements-dev.in") {
            managers.push("pip-tools");
        } else if exists("requirements.txt") || exists("requirements-dev.txt") {
            managers.push("pip");
        }
    }
    let manager = explicit.or_else(|| {
        if managers.len() == 1 {
            Some(managers[0])
        } else {
            None
        }
    });
    let local = venv_python(root);
    let usable = |p: &Path| {
        p.is_file()
            && installed_version(p)
                .is_none_or(|v| compatible(&v, requirement.as_deref()).unwrap_or(false))
    };
    let working = chosen.as_ref().filter(|p| usable(p));
    let found = working
        .cloned()
        .or_else(|| usable(&local).then_some(local.clone()));
    let mut state = Detection {
        manager: manager.map(str::to_owned),
        requirement: requirement.clone(),
        pin,
        dependencies,
        base,
        python_project: project.is_some()
            || explicit.is_some()
            || !managers.is_empty()
            || exists(".python-version")
            || exists("pyproject.toml")
            || found.is_some()
            || root.join(".venv").exists(),
        version: found
            .as_deref()
            .and_then(installed_version)
            .map(|v| format!("3.{}", v.release().get(1).unwrap_or(&0))),
        ..Default::default()
    };
    if !state.python_project
        && let Ok(mut files) = fs::read_dir(root)
    {
        state.python_project = files.any(|f| {
            f.is_ok_and(|f| {
                f.path()
                    .extension()
                    .is_some_and(|s| s == "py" || s == "pyw")
                    && f.path().is_file()
            })
        });
    }
    let runtime = if let Some(p) = working {
        Some(Runtime::Python(p.clone()))
    } else if explicit == Some("uv") {
        Some(Runtime::Uv)
    } else if let Some(p) = found {
        Some(Runtime::Python(p))
    } else if manager == Some("uv") {
        Some(Runtime::Uv)
    } else if explicit == Some("python") && state.base.is_some() {
        Some(Runtime::Python(local.clone()))
    } else {
        None
    };
    state.project = runtime.map(|runtime| Project {
        root: root.to_owned(),
        runtime,
    });
    state.repair = root.join(".venv").exists()
        && (!usable(&local)
            || (manager == Some("uv")
                && state
                    .pin
                    .as_ref()
                    .and_then(|p| p.parse::<Version>().ok())
                    .zip(installed_version(&local))
                    .is_some_and(|(pin, actual)| !actual.release().starts_with(pin.release()))));
    state.needs_choice = state.python_project
        && (state.project.is_none()
            || (state.repair && working.is_none())
            || (explicit.is_none() && managers.len() > 1 && working.is_none()));
    state.notice = if chosen.is_some()
        && working.is_none()
        && !(chosen.as_ref() == Some(&local)
            && state.base.is_some()
            && !root.join(".venv").exists())
    {
        Some("Selected Python interpreter missing or incompatible".into())
    } else if state.repair && working.is_none() {
        Some("Virtual environment is broken or incompatible".into())
    } else if state.needs_choice {
        Some(
            if managers.len() > 1 {
                "Multiple dependency managers detected"
            } else {
                "Python environment not configured"
            }
            .into(),
        )
    } else if !state.dependencies.is_empty()
        && !usable(&local)
        && working.is_none()
        && !(explicit == Some("uv")
            && !exists("uv.lock")
            && state.dependencies == ["pyproject.toml"]
            && project
                .and_then(|p| p.get("dependencies"))
                .and_then(|v| v.as_array())
                .is_none_or(Vec::is_empty)
            && !py.contains_key("dependency-groups"))
    {
        Some("Project dependencies are not initialized".into())
    } else {
        None
    };
    Ok(state)
}

pub async fn checked(command: &mut Command) -> Result<String> {
    let out = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(3000)
            .collect::<String>()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn create_venv(root: &Path, base: &Path) -> Result<PathBuf> {
    ensure!(
        !root.join(".venv").try_exists()? && !root.join(".venv").is_symlink(),
        "Existing .venv will not be replaced. Select a working interpreter or move the environment first."
    );
    checked(
        Command::new(base)
            .args(["-I", "-m", "venv"])
            .arg(root.join(".venv")),
    )
    .await?;
    Ok(venv_python(root))
}

pub async fn prepare(project: &Project) -> Result<Project> {
    let root = &project.root;
    let state = detect(root)?;
    let local = venv_python(root);
    let valid = async |p: &Path| match version(p).await {
        Ok(v) => compatible(&v, state.requirement.as_deref()).unwrap_or(false),
        Err(_) => false,
    };
    if project.runtime == Runtime::Uv {
        ensure!(
            !root.join(".venv").is_symlink(),
            "Choose an interpreter directly for a linked .venv"
        );
        if root.join(".venv").try_exists()? {
            ensure!(
                valid(&local).await,
                "The current .venv is incompatible. Select a different environment before running."
            );
            if let Some(pin) = &state.pin
                && let Ok(request) = pin.parse::<Version>()
            {
                ensure!(
                    version(&local)
                        .await?
                        .release()
                        .starts_with(request.release()),
                    "The existing .venv does not match .python-version. Move it or choose another interpreter."
                );
            }
        }
        return Ok(project.clone());
    }
    let Runtime::Python(selected) = &project.runtime else {
        unreachable!()
    };
    for candidate in [selected, &local] {
        if candidate.is_file() && valid(candidate).await {
            return Ok(Project {
                root: root.clone(),
                runtime: Runtime::Python(candidate.clone()),
            });
        }
    }
    let mut candidates = state.base.into_iter().collect::<Vec<_>>();
    let create = selected == &local && !candidates.is_empty();
    if let Some(base) = candidates.first()
        && valid(base).await
    {
        let python = if create {
            create_venv(root, base).await?
        } else {
            base.clone()
        };
        return Ok(Project {
            root: root.clone(),
            runtime: Runtime::Python(python),
        });
    }
    candidates = smol::unblock(super::discover)
        .await
        .interpreters
        .into_iter()
        .map(PathBuf::from)
        .collect();
    for base in candidates {
        if !valid(&base).await {
            continue;
        }
        let python = if create {
            create_venv(root, &base).await?
        } else {
            base
        };
        return Ok(Project {
            root: root.clone(),
            runtime: Runtime::Python(python),
        });
    }
    bail!("No compatible Python found. Select an interpreter using Set Up Environment.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detection_is_read_only_and_keeps_manager_and_interpreter_separate() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        assert!(!detect(root)?.python_project);
        fs::write(root.join(".python-version"), "3.14")?;
        fs::write(
            root.join("pyproject.toml"),
            "[project]\nrequires-python='>=3.14, <3.16'",
        )?;
        let state = detect(root)?;
        assert!(state.needs_choice && state.manager.is_none());
        assert!(!root.join(".pyde").exists() && !root.join(".venv").exists());
        fs::write(root.join("uv.lock"), "")?;
        assert_eq!(detect(root)?.project.unwrap().runtime, Runtime::Uv);
        let path = venv_python(root);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, "")?;
        fs::write(root.join(".venv/pyvenv.cfg"), "version = 3.14.7")?;
        let state = detect(root)?;
        assert_eq!(state.manager.as_deref(), Some("uv"));
        assert_eq!(state.project.unwrap().runtime, Runtime::Python(path));
        fs::write(root.join(".venv/pyvenv.cfg"), "version = 3.13.1")?;
        assert!(detect(root)?.notice.unwrap().contains("incompatible"));
        fs::write(root.join("Pipfile"), "")?;
        assert!(detect(root)?.needs_choice);
        Ok(())
    }
}

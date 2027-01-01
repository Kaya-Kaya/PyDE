//! Project scaffolding and interpreter selection, independent of the UI.
mod credentials;
pub(crate) mod environment;
pub(crate) mod metadata;
pub(crate) mod runs;
pub(crate) mod session;
pub(crate) mod setup;
use crate::document::Document;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) enum Runtime {
    Uv,
    Python(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Project {
    pub root: PathBuf,
    pub runtime: Runtime,
}

fn venv_python(root: &Path) -> PathBuf {
    root.join(if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    })
}

impl Project {
    pub fn interpreter(&self) -> Option<PathBuf> {
        match &self.runtime {
            Runtime::Python(path) => path.is_file().then(|| path.clone()),
            Runtime::Uv => {
                let python = venv_python(&self.root);
                python.is_file().then_some(python)
            }
        }
    }
}

pub(crate) const KINDS: [&str; 3] = ["Application", "Packaged application", "Library"];
pub(crate) const BACKENDS: [&str; 6] = ["uv", "hatch", "flit", "pdm", "poetry", "setuptools"];

pub(crate) struct Options {
    pub name: String,
    pub location: PathBuf,
    pub git: bool,
    pub setup: Setup,
}
pub(crate) enum Setup {
    Uv {
        version: String,
        kind: String,
        pin: bool,
        readme: bool,
        description: String,
        backend: String,
    },
    Python {
        interpreter: PathBuf,
        venv: bool,
        pin: bool,
        exact: bool,
    },
}

fn run(command: &mut Command) -> Result<()> {
    let tool = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("Cannot start {tool}"))?;
    ensure!(
        output.status.success(),
        "{tool}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

impl Options {
    pub fn destination(&self) -> Result<PathBuf> {
        ensure!(
            !self.name.is_empty()
                && self.name != "."
                && self.name != ".."
                && !self.name.contains(['/', '\\', '\0']),
            "Enter a valid project name."
        );
        if matches!(self.setup, Setup::Uv { .. }) {
            ensure!(
                self.name.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && self.name.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && self
                        .name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
                "Use letters, numbers, hyphens, underscores or dots; start and end with a letter or number."
            );
        }
        ensure!(
            self.location.is_absolute() && self.location.is_dir(),
            "Choose an existing parent folder."
        );
        let path = self.location.join(&self.name);
        ensure!(!path.try_exists()?, "That destination already exists.");
        Ok(path)
    }

    pub fn create(self) -> Result<(Project, Document)> {
        let path = self.destination()?;
        if self.git {
            run(Command::new("git").arg("--version"))?;
        }
        let mut requirement = None;
        let mut base = None;
        match &self.setup {
            Setup::Uv { .. } => run(Command::new("uv").arg("--version"))?,
            Setup::Python {
                interpreter,
                pin,
                exact,
                venv,
            } => {
                ensure!(
                    interpreter.is_absolute() && interpreter.is_file(),
                    "Select a Python interpreter."
                );
                let version = smol::block_on(environment::version(interpreter))?;
                requirement = Some(environment::requirement(&version, *pin, *exact));
                if *venv {
                    base = Some(interpreter.clone());
                }
            }
        }
        fs::create_dir(&path)?;
        let root = path.canonicalize()?;
        let (runtime, entry) = match self.setup {
            Setup::Uv {
                version,
                kind,
                pin,
                readme,
                description,
                backend,
            } => {
                let mut cmd = Command::new("uv");
                cmd.args([
                    "init",
                    "--no-workspace",
                    "--vcs",
                    "none",
                    "--no-python-downloads",
                ]);
                if !version.is_empty() {
                    cmd.args(["--python", &version]);
                }
                if kind == KINDS[0] {
                    cmd.args(["--app", "--no-package"]);
                } else {
                    if kind == KINDS[2] {
                        cmd.arg("--lib");
                    } else {
                        cmd.args(["--app", "--package"]);
                    }
                    cmd.args(["--build-backend", &backend]);
                }
                if !pin {
                    cmd.arg("--no-pin-python");
                }
                if !readme {
                    cmd.arg("--no-readme");
                }
                if description.is_empty() {
                    cmd.arg("--no-description");
                } else {
                    cmd.arg("--description").arg(description);
                }
                run(cmd.arg(&root))?;
                let entry = if kind == KINDS[0] {
                    fs::create_dir(root.join("src"))?;
                    let entry = root.join("src/main.py");
                    fs::rename(root.join("main.py"), &entry)?;
                    entry
                } else {
                    fs::read_dir(root.join("src"))?
                        .filter_map(Result::ok)
                        .map(|e| e.path().join("__init__.py"))
                        .find(|p| p.is_file())
                        .context("Missing package entry point")?
                };
                (Runtime::Uv, entry)
            }
            Setup::Python {
                interpreter, venv, ..
            } => {
                let python = if venv {
                    venv_python(&root)
                } else {
                    interpreter
                };
                fs::create_dir(root.join("src"))?;
                let entry = root.join("src/main.py");
                fs::File::create_new(&entry)?;
                (Runtime::Python(python), entry)
            }
        };
        if self.git {
            run(Command::new("git").arg("init").arg(&root))?;
            fs::write(
                root.join(".gitignore"),
                ".venv/\n__pycache__/\n*.py[cod]\n*.egg-info/\nbuild/\ndist/\n.pytest_cache/\n.ruff_cache/\n",
            )?;
        }
        let project = Project { root, runtime };
        metadata::configure(&project, requirement.as_deref(), base.as_deref())?;
        runs::initialize_default(&project.root, &entry)?;
        Ok((project, Document::open(&entry)?))
    }
}

#[derive(Default)]
pub(crate) struct PythonChoices {
    pub versions: Vec<String>,
    pub installed: Vec<String>,
    pub patches: Vec<String>,
    pub installed_patches: Vec<String>,
    pub interpreters: Vec<String>,
}

pub(crate) fn discover() -> PythonChoices {
    let mut choices = PythonChoices::default();
    let mut versions = BTreeMap::new();
    let mut patches = BTreeMap::new();
    if let Ok(out) = Command::new("uv")
        .args([
            "python",
            "list",
            "--offline",
            "--all-versions",
            "--output-format",
            "json",
        ])
        .output()
        && let Ok(rows) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout)
    {
        for row in rows {
            if let Some(path) = row["path"].as_str() {
                choices.interpreters.push(path.to_owned());
            }
            if row["implementation"] != "cpython" || row["variant"] != "default" {
                continue;
            }
            let Some(version) = row["version"].as_str() else {
                continue;
            };
            let Ok(parts) = version
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            if let [3, minor, patch] = parts.as_slice() {
                let v = format!("3.{minor}");
                versions.insert(*minor, v.clone());
                patches.insert((*minor, *patch), version.to_owned());
                if row["path"].is_string() {
                    choices.installed.push(v);
                    choices.installed_patches.push(version.to_owned());
                }
            }
        }
    }
    choices.versions = versions.into_values().rev().collect();
    choices.patches = patches.into_values().rev().collect();
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths).filter(|d| d.is_absolute()) {
            for name in ["python3", "python"] {
                let p = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
                if p.is_file() {
                    choices.interpreters.push(p.display().to_string());
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    choices.interpreters.retain(|p| seen.insert(p.clone()));
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::python::{DebugCommand, DebugSession, run_in};

    #[test]
    fn project_destinations_are_new_children_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut options = Options {
            name: "demo".into(),
            location: dir.path().into(),
            git: false,
            setup: Setup::Python {
                interpreter: PathBuf::new(),
                venv: false,
                pin: false,
                exact: false,
            },
        };
        fs::create_dir(options.destination()?)?;
        for name in ["demo", "../sibling", ".", "..", ""] {
            options.name = name.into();
            assert!(options.destination().is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires uv, Git and installed Python"]
    fn uv_is_lazy_and_debug_uses_the_project_environment() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let version = discover()
            .installed_patches
            .into_iter()
            .next()
            .context("No installed Python")?;
        for (index, kind) in KINDS.into_iter().enumerate() {
            let (project, entry) = Options {
                name: format!("demo-{index}"),
                location: dir.path().into(),
                git: index == 0,
                setup: Setup::Uv {
                    version: version.clone(),
                    kind: kind.into(),
                    pin: index == 0,
                    readme: index == 0,
                    description: "Example".into(),
                    backend: "uv".into(),
                },
            }
            .create()?;
            let entry = entry.path.unwrap();
            assert!(entry.is_file() && entry.starts_with(project.root.join("src")));
            let profiles = runs::Profiles::load(&project.root)?;
            assert_eq!(profiles.run.len(), 1);
            let launch = profiles.current().unwrap().launch(&project.root, false)?;
            if index == 1 {
                assert!(launch.entry_point.is_some());
            } else {
                assert_eq!(launch.script, Some(entry));
            }
            assert_eq!(
                metadata::load(&project.root)?,
                Some(project.runtime.clone())
            );
            assert!(project.root.join(".pyde/workspace.json").is_file());
            assert!(project.root.join(".pyde/.gitignore").is_file());
            assert!(!project.root.join(".venv").exists());
            assert!(!project.root.join("uv.lock").exists());
            for path in [".git", ".gitignore", "README.md", ".python-version"] {
                assert_eq!(project.root.join(path).exists(), index == 0, "{path}");
            }
            if index != 0 {
                continue;
            }
            for (name, ignored) in [
                ("workspace.json", true),
                ("settings.toml", true),
                ("project.toml", false),
                (".gitignore", false),
            ] {
                let status = Command::new("git")
                    .current_dir(&project.root)
                    .args(["check-ignore", "-q"])
                    .arg(format!(".pyde/{name}"))
                    .status()?;
                assert_eq!(status.code(), Some(if ignored { 0 } else { 1 }), "{name}");
            }
            assert_eq!(
                fs::read_to_string(project.root.join(".python-version"))?.trim(),
                version
            );
            let (tx, commands) = smol::channel::bounded(1);
            let mut paused = false;
            let mut output = String::new();
            let session = DebugSession {
                commands,
                breakpoints: vec![2],
            };
            let run = run_in(
                Some(&project),
                "import sys\nprint(sys.prefix)",
                smol::channel::bounded(1).1,
                Some(session),
                |text, pause| {
                    if pause.is_some() {
                        paused = true;
                        tx.try_send(DebugCommand::resume("continue", vec![]))
                            .unwrap();
                    }
                    output = text;
                },
            );
            let status = smol::block_on(smol::future::race(run, async {
                smol::Timer::after(std::time::Duration::from_secs(20)).await;
                anyhow::bail!("uv debug timed out")
            }))?;
            assert!(paused, "{status}: {output}");
            assert!(
                output.contains(&project.root.join(".venv").display().to_string()),
                "{output}"
            );
            assert!(project.interpreter().is_some());
        }
        Ok(())
    }
}

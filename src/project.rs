//! Project scaffolding and interpreter selection, independent of the UI.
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
            Runtime::Python(path) => Some(path.clone()),
            Runtime::Uv => {
                let python = venv_python(&self.root);
                python.is_file().then_some(python)
            }
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Projects {
    pub location: Option<PathBuf>,
    environments: BTreeMap<PathBuf, Runtime>,
}

impl Projects {
    fn path() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context("No configuration directory")?
            .join("pyde/projects.json"))
    }
    pub fn load() -> Self {
        Self::path()
            .ok()
            .and_then(|p| fs::read(p).ok())
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default()
    }
    pub fn remember(&mut self, project: Project) -> Result<()> {
        self.location = project.root.parent().map(Path::to_owned);
        self.environments.insert(project.root, project.runtime);
        let path = Self::path()?;
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&file, self)?;
        file.persist(path)?;
        Ok(())
    }
    pub fn find(&self, path: &Path) -> Option<Project> {
        path.ancestors().find_map(|root| {
            self.environments.get(root).map(|runtime| Project {
                root: root.to_owned(),
                runtime: runtime.clone(),
            })
        })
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
        match &self.setup {
            Setup::Uv { .. } => run(Command::new("uv").arg("--version"))?,
            Setup::Python { interpreter, .. } => {
                ensure!(
                    interpreter.is_absolute() && interpreter.is_file(),
                    "Select a Python interpreter."
                );
                run(Command::new(interpreter).args([
                    "-I",
                    "-c",
                    "import sys; assert sys.version_info.major == 3",
                ]))?;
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
                    "--python",
                    &version,
                ]);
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
                    root.join("main.py")
                } else {
                    fs::read_dir(root.join("src"))?
                        .filter_map(Result::ok)
                        .map(|e| e.path().join("__init__.py"))
                        .find(|p| p.is_file())
                        .context("Missing package entry point")?
                };
                (Runtime::Uv, entry)
            }
            Setup::Python { interpreter, venv } => {
                let python = if venv {
                    run(Command::new(interpreter)
                        .args(["-m", "venv"])
                        .arg(root.join(".venv")))?;
                    venv_python(&root)
                } else {
                    interpreter
                };
                let entry = root.join("main.py");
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
        Ok((Project { root, runtime }, Document::open(&entry)?))
    }
}

#[derive(Default)]
pub(crate) struct PythonChoices {
    pub versions: Vec<String>,
    pub installed: Vec<String>,
    pub interpreters: Vec<String>,
}

pub(crate) fn discover() -> PythonChoices {
    let mut choices = PythonChoices::default();
    let mut versions = BTreeMap::new();
    if let Ok(out) = Command::new("uv")
        .args(["python", "list", "--offline", "--output-format", "json"])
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
            if let [3, minor, _] = parts.as_slice() {
                let v = format!("3.{minor}");
                versions.insert(*minor, v.clone());
                if row["path"].is_string() {
                    choices.installed.push(v);
                }
            }
        }
    }
    choices.versions = versions.into_values().rev().collect();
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
            .installed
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
            assert!(entry.path.unwrap().is_file());
            assert!(!project.root.join(".venv").exists());
            assert!(!project.root.join("uv.lock").exists());
            for path in [".git", ".gitignore", "README.md", ".python-version"] {
                assert_eq!(project.root.join(path).exists(), index == 0, "{path}");
            }
            if index != 0 {
                continue;
            }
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

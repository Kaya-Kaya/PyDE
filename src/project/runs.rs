//! Shared launch definitions and the personal selection. No command is run on load.
use super::metadata::{read, write};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

pub(crate) const CURRENT: &str = "Current File";

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Profile {
    pub name: String,
    pub script: Option<String>,
    pub module: Option<String>,
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<String>,
    pub debug_arguments: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub interpreter_arguments: Vec<String>,
    pub working_directory: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env_files: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub environment: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
pub(crate) struct Profiles {
    #[serde(default)]
    pub run: Vec<Profile>,
    #[serde(skip)]
    pub active: Option<String>,
    #[serde(skip)]
    pub root: PathBuf,
    #[serde(skip)]
    source: String,
    #[serde(skip)]
    pub trusted: bool,
}

impl Profiles {
    pub fn load(root: &Path) -> Result<Self> {
        let dir = root.join(".pyde");
        let source = read(&dir.join("project.toml"))?;
        let mut profiles: Self =
            toml_edit::de::from_str(&source).context("Invalid .pyde/project.toml")?;
        for (index, item) in profiles.run.iter().enumerate() {
            profiles.validate(item, Some(index))?;
        }
        let personal = read(&dir.join("workspace.json"))?;
        profiles.active = serde_json::from_str::<serde_json::Value>(&personal)
            .ok()
            .and_then(|v| v["active_configuration"].as_str().map(str::to_owned))
            .filter(|name| profiles.run.iter().any(|p| &p.name == name));
        profiles.source = source;
        profiles.root = root.to_owned();
        Ok(profiles)
    }

    pub fn current(&self) -> Option<&Profile> {
        self.run
            .iter()
            .find(|p| Some(&p.name) == self.active.as_ref())
    }

    fn validate(&self, profile: &Profile, index: Option<usize>) -> Result<()> {
        ensure!(
            !profile.name.trim().is_empty() && profile.name != CURRENT,
            "Choose a configuration name other than Current File"
        );
        ensure!(
            !self
                .run
                .iter()
                .enumerate()
                .any(|(i, p)| Some(i) != index && p.name == profile.name),
            "Configuration name already exists"
        );
        let targets = [&profile.script, &profile.module, &profile.command];
        ensure!(
            targets.iter().filter(|t| t.is_some()).count() <= 1
                && targets.into_iter().flatten().all(|t| !t.trim().is_empty()),
            "Specify only one nonempty script, module or command"
        );
        ensure!(
            profile
                .environment
                .keys()
                .all(|k| !k.is_empty() && !k.contains(['=', '\0'])),
            "Invalid environment variable name"
        );
        Ok(())
    }

    pub fn select(&mut self, name: Option<String>) -> Result<()> {
        super::metadata::update_workspace(&self.root, |state| {
            if let Some(name) = &name {
                state.insert("active_configuration".into(), name.clone().into());
            } else {
                state.remove("active_configuration");
            }
        })?;
        self.active = name;
        Ok(())
    }

    pub fn edit(&mut self, index: Option<usize>, profile: Option<Profile>) -> Result<()> {
        let path = self.root.join(".pyde/project.toml");
        ensure!(
            read(&path)? == self.source,
            "project.toml changed on disk. Reopen the project before editing configurations."
        );
        let mut doc = self.source.parse::<DocumentMut>()?;
        if !doc.contains_key("run") {
            doc["run"] = toml_edit::Item::ArrayOfTables(Default::default());
        }
        let rows = doc["run"]
            .as_array_of_tables_mut()
            .context("Use [[run]] tables for configurations")?;
        let mut next = self.run.clone();
        let mut active = self.active.clone();
        if let Some(p) = profile {
            self.validate(&p, index)?;
            let table = toml_edit::ser::to_document(&p)?.into_table();
            active = Some(p.name.clone());
            if let Some(i) = index {
                let existing = rows.get_mut(i).context("Configuration no longer exists")?;
                for key in [
                    "script",
                    "module",
                    "command",
                    "arguments",
                    "debug_arguments",
                    "interpreter_arguments",
                    "working_directory",
                    "env_files",
                    "environment",
                ] {
                    existing.remove(key);
                }
                for (key, value) in table.iter() {
                    existing.insert(key, value.clone());
                }
                next[i] = p;
            } else {
                rows.push(table);
                next.push(p);
            }
        } else if let Some(i) = index {
            ensure!(i < next.len(), "Configuration no longer exists");
            if Some(&next[i].name) == active.as_ref() {
                active = None;
            }
            rows.remove(i);
            next.remove(i);
        }
        let source = doc.to_string();
        let _: Self = toml_edit::de::from_str(&source)?;
        write(&path, &source)?;
        self.source = source;
        self.run = next;
        self.trusted = false;
        self.select(active)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Launch {
    pub watches: Vec<String>,
    pub active_file: Option<PathBuf>,
    pub script: Option<PathBuf>,
    pub module: Option<String>,
    pub shell: Option<String>,
    pub launcher: Vec<String>,
    pub arguments: Vec<String>,
    pub interpreter_arguments: Vec<String>,
    pub directory: Option<PathBuf>,
    pub env_files: Vec<PathBuf>,
    pub environment: BTreeMap<String, String>,
}

impl Profile {
    pub fn launch(&self, root: &Path, debug: bool) -> Result<Launch> {
        let cwd = root.join(self.working_directory.as_deref().unwrap_or("."));
        let mut launch = Launch {
            script: self.script.as_ref().map(|s| root.join(s)),
            module: self.module.clone(),
            interpreter_arguments: self.interpreter_arguments.clone(),
            directory: Some(cwd.clone()),
            environment: self.environment.clone(),
            env_files: self.env_files.iter().map(|p| root.join(p)).collect(),
            ..Default::default()
        };
        if let Some(command) = &self.command {
            if !launch.parse_python(command, &cwd) {
                if debug {
                    bail!(
                        "Cannot debug this command. Use a Python script, module, or a direct Python launch command."
                    );
                }
                ensure!(
                    self.interpreter_arguments.is_empty(),
                    "Interpreter arguments require a Python target"
                );
                launch.shell = Some(command.clone());
            }
        }
        launch.arguments.extend(self.arguments.clone());
        if debug && let Some(args) = &self.debug_arguments {
            launch.arguments.clone_from(args);
        }
        Ok(launch)
    }
}

impl Launch {
    // Recognize only direct invocations. Shell expressions must keep their shell semantics.
    fn parse_python(&mut self, cmd: &str, cwd: &Path) -> bool {
        if cmd.contains(['|', ';', '&', '<', '>', '$', '`', '\n', '*', '?', '(', ')']) {
            return false;
        }
        let Some(words) = shlex::split(cmd) else {
            return false;
        };
        let mut i = match words.first().map(String::as_str) {
            Some("uv" | "poetry" | "pipenv" | "pdm" | "conda")
                if words.get(1).is_some_and(|s| s == "run") =>
            {
                2
            }
            _ => 0,
        };
        if i == 2
            && words[0] == "conda"
            && words
                .get(i)
                .is_some_and(|s| matches!(s.as_str(), "-n" | "-p" | "--name" | "--prefix"))
        {
            i += 2;
        }
        if i == 2 && words.get(i).is_some_and(|s| s == "--") {
            i += 1;
        }
        let Some(exe) = words
            .get(i)
            .and_then(|s| Path::new(s).file_name())
            .and_then(|n| n.to_str())
        else {
            return false;
        };
        let Some(suffix) = exe.trim_end_matches(".exe").strip_prefix("python") else {
            return false;
        };
        if !suffix.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return false;
        }
        let start = i + 1;
        i = start;
        while let Some(arg) = words.get(i) {
            if !arg.starts_with('-') || arg == "-m" {
                break;
            }
            if arg == "-" || arg.starts_with("-c") {
                return false;
            }
            i += if arg == "-X" || arg == "-W" { 2 } else { 1 };
        }
        let module = words.get(i).is_some_and(|s| s == "-m");
        let target = i + usize::from(module);
        let Some(name) = words.get(target) else {
            return false;
        };
        if module {
            self.module = Some(name.clone());
        } else {
            self.script = Some(cwd.join(name));
        }
        self.launcher = words[..start].to_vec();
        if self.launcher[0] == "conda" {
            // Conda otherwise buffers the debugger's pause messages until exit.
            self.launcher.insert(2, "--no-capture-output".into());
        }
        self.interpreter_arguments
            .extend_from_slice(&words[start..i]);
        self.arguments = words[target + 1..].to_vec();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn shared_profiles_and_private_selection_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join(".pyde"))?;
        let file = root.join(".pyde/project.toml");
        fs::write(&file, "# keep\n[environment]\nmanager = 'uv'\n")?;
        fs::write(root.join(".pyde/workspace.json"), r#"{"id":"existing"}"#)?;
        let mut profiles = Profiles::load(root)?;
        let mut p = Profile {
            name: "Server".into(),
            module: Some("demo".into()),
            arguments: vec!["--reload".into()],
            environment: BTreeMap::from([("PORT".into(), "8000".into())]),
            ..Default::default()
        };
        profiles.edit(None, Some(p.clone()))?;
        let loaded = Profiles::load(root)?;
        assert_eq!(loaded.current(), Some(&p));
        assert_eq!(p.launch(root, true)?.arguments, ["--reload"]);
        p.debug_arguments = Some(vec![]);
        profiles.edit(Some(0), Some(p.clone()))?;
        let loaded = Profiles::load(root)?;
        assert_eq!(loaded.current(), Some(&p));
        assert!(
            loaded
                .current()
                .unwrap()
                .launch(root, true)?
                .arguments
                .is_empty()
        );
        assert_eq!(p.launch(root, false)?.arguments, ["--reload"]);
        assert!(fs::read_to_string(&file)?.contains("# keep"));
        assert!(fs::read_to_string(root.join(".pyde/workspace.json"))?.contains("existing"));
        profiles.edit(Some(0), None)?;
        assert!(Profiles::load(root)?.run.is_empty());
        Ok(())
    }

    #[test]
    fn commands_distinguish_python_launchers_from_shell_expressions() -> Result<()> {
        let root = std::env::current_dir()?;
        for cmd in [
            "python main.py",
            "poetry run python main.py",
            "uv run python3 main.py",
            "conda run -n env python main.py",
        ] {
            let p = Profile {
                command: Some(format!("{cmd} 'two words'")),
                debug_arguments: Some(vec!["debug".into()]),
                ..Default::default()
            };
            assert_eq!(p.launch(&root, false)?.arguments, ["two words"]);
            let debug = p.launch(&root, true)?;
            assert_eq!(debug.script, Some(root.join("main.py")));
            assert_eq!(debug.arguments, ["debug"]);
        }
        let shell = Profile {
            command: Some("make run".into()),
            ..Default::default()
        };
        assert!(shell.launch(&root, true).is_err());
        assert!(shell.launch(&root, false)?.shell.is_some());
        Ok(())
    }
}

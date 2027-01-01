//! Project settings shared through Git and private, machine-local workspace state.
use super::{Project, Runtime};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value};
use std::{fs, io::Write, path::Path};
use toml_edit::{DocumentMut, Item, Table, value};

pub(crate) fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| path.display().to_string()),
    }
}

pub(crate) fn write(path: &Path, contents: &str) -> Result<()> {
    let dir = path.parent().context("Missing project directory")?;
    fs::create_dir_all(dir)?;
    ensure!(
        !dir.is_symlink() && !path.is_symlink(),
        "Refusing to overwrite a linked configuration"
    );
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(contents.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn workspace(root: &Path) -> Result<Map<String, Value>> {
    let contents = read(&root.join(".pyde/workspace.json"))?;
    if contents.is_empty() {
        return Ok(Map::new());
    }
    Ok(serde_json::from_str(&contents)?)
}

pub(crate) fn update_workspace(
    root: &Path,
    update: impl FnOnce(&mut Map<String, Value>),
) -> Result<()> {
    let dir = root.join(".pyde");
    let mut state = workspace(root)?;
    state
        .entry("id")
        .or_insert_with(|| uuid::Uuid::new_v4().to_string().into());
    update(&mut state);
    ensure_ignore(root)?;
    write(
        &dir.join("workspace.json"),
        &serde_json::to_string_pretty(&state)?,
    )
}

pub(crate) fn ensure_ignore(root: &Path) -> Result<()> {
    let dir = root.join(".pyde");
    let ignore = dir.join(".gitignore");
    let mut rules = read(&ignore)?;
    let before = rules.len();
    for rule in ["/settings.toml", "/workspace.json"] {
        if !rules.lines().any(|line| line == rule) {
            if !rules.is_empty() && !rules.ends_with('\n') {
                rules.push('\n');
            }
            rules.push_str(rule);
            rules.push('\n');
        }
    }
    if rules.len() != before {
        write(&ignore, &rules)?;
    }
    Ok(())
}

pub(crate) fn configure(
    project: &Project,
    requirement: Option<&str>,
    base: Option<&Path>,
) -> Result<()> {
    let path = project.root.join(".pyde/project.toml");
    let mut config = read(&path)?.parse::<DocumentMut>()?;
    if !config.contains_key("environment") {
        config["environment"] = Item::Table(Table::new());
    }
    let env = config["environment"]
        .as_table_like_mut()
        .context("Invalid [environment] table")?;
    let manager = match project.runtime {
        Runtime::Uv => "uv",
        Runtime::Python(_) => "python",
    };
    env.insert("manager", value(manager));
    if let Some(spec) = requirement {
        env.insert("requires-python", value(spec));
    } else {
        env.remove("requires-python");
    }
    super::runs::import_scripts(&project.root, &mut config)?;
    update_workspace(&project.root, |state| {
        state.remove("interpreter");
        state.remove("base_interpreter");
        if let Some(base) = base {
            state.insert(
                "base_interpreter".into(),
                super::session::key(&project.root, base).into(),
            );
        }
        if let Runtime::Python(python) = &project.runtime {
            let relative = python.strip_prefix(&project.root).unwrap_or(python);
            state
                .entry("interpreter")
                .or_insert_with(|| relative.to_string_lossy().into_owned().into());
        }
    })?;
    write(&path, &config.to_string())
}

#[cfg(test)]
pub(crate) fn load(root: &Path) -> Result<Option<Runtime>> {
    Ok(super::environment::detect(root)?.project.map(|p| p.runtime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{runs::Profiles, venv_python};

    #[test]
    fn project_preserves_profiles_and_personal_state() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("original");
        let python = venv_python(&root);
        fs::create_dir_all(python.parent().unwrap())?;
        fs::File::create(&python)?;
        let config = root.join(".pyde/project.toml");
        write(&config, "[[run]]\nname = 'Demo'\nscript = 'main.py'\n")?;
        write(
            &root.join(".pyde/workspace.json"),
            r#"{"active_configuration":"Demo"}"#,
        )?;
        let project = Project {
            root: root.clone(),
            runtime: Runtime::Python(python),
        };
        configure(&project, None, None)?;
        let state = workspace(&root)?;
        uuid::Uuid::parse_str(state["id"].as_str().unwrap())?;
        assert_eq!(
            state["interpreter"],
            venv_python(Path::new("")).to_str().unwrap()
        );
        assert_eq!(Profiles::load(&root)?.current().unwrap().name, "Demo");
        configure(&project, None, None)?;
        assert_eq!(workspace(&root)?, state);
        let moved = dir.path().join("renamed");
        fs::rename(&root, &moved)?;
        assert_eq!(load(&moved)?, Some(Runtime::Python(venv_python(&moved))));
        Ok(())
    }
}

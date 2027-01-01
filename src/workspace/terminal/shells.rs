//! Discover shell types without starting them. Keep the default first and
//! prefer PATH over system copies when several versions are installed.
use std::{
    collections::HashSet,
    env,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub(crate) struct Shell {
    pub key: String,
    pub name: String,
    pub path: PathBuf,
}

impl Shell {
    pub(in crate::workspace) fn icon(&self) -> crate::icons::Icon {
        use crate::icons::Icon;
        match self.key.as_str() {
            "shell_zsh" => Icon::Zsh,
            "shell_bash" if self.name == "Git Bash" => Icon::GitBash,
            "shell_bash" => Icon::Bash,
            "shell_fish" => Icon::Fish,
            "shell_pwsh" | "shell_powershell" => Icon::PowerShell,
            "shell_cmd" => Icon::CommandPrompt,
            "shell_wsl" => Icon::LinuxTerminal,
            _ => Icon::Terminal,
        }
    }
}

#[derive(Default)]
pub(crate) struct Shells(pub Vec<Shell>);
impl gpui::Global for Shells {}

impl Shells {
    pub fn available(cx: &gpui::App) -> &[Shell] {
        cx.try_global::<Self>().map_or(&[], |shells| &shells.0)
    }
}

fn executable(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(info) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    info.is_file()
}

pub(in crate::workspace) fn discover() -> Vec<Shell> {
    let mut shells = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |path: PathBuf| {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            return;
        };
        let key = stem.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "false" | "true" | "nologin" | "sync" | "shutdown" | "halt" | "reboot"
        ) || seen.contains(&key)
            || !executable(&path)
        {
            return;
        }
        // sh and bash can be the same binary but have different invocation modes.
        let name = match key.as_str() {
            "bash"
                if cfg!(windows)
                    && path
                        .components()
                        .any(|p| p.as_os_str().eq_ignore_ascii_case("Git")) =>
            {
                "Git Bash"
            }
            "bash" => "Bash",
            "zsh" => "Zsh",
            "fish" => "Fish",
            "nu" => "Nushell",
            "sh" => "Sh",
            "pwsh" => "PowerShell",
            "powershell" => "Windows PowerShell",
            "cmd" => "Command Prompt",
            "wsl" => "WSL",
            "dash" => "Dash",
            "ksh" => "Ksh",
            "csh" => "Csh",
            "tcsh" => "Tcsh",
            _ => stem,
        }
        .to_owned();
        seen.insert(key.clone());
        shells.push(Shell {
            key: format!("shell_{key}"),
            name,
            path,
        });
    };
    if let Some(default) = env::var_os(if cfg!(windows) { "COMSPEC" } else { "SHELL" }) {
        add(default.into());
    }
    let paths = env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = env::split_paths(&paths)
        .filter(|d| d.is_absolute())
        .collect();
    #[cfg(windows)]
    {
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = env::var_os(key) {
                let dir = PathBuf::from(dir);
                add(dir.join("Git/bin/bash.exe"));
                dirs.push(dir.join("PowerShell/7"));
            }
        }
        if let Some(dir) = env::var_os("SystemRoot") {
            let system = PathBuf::from(dir).join("System32");
            dirs.push(system.join("WindowsPowerShell/v1.0"));
            dirs.push(system);
        }
    }
    #[cfg(unix)]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    for name in [
        "zsh",
        "bash",
        "fish",
        "nu",
        "pwsh",
        "sh",
        "dash",
        "ksh",
        "mksh",
        "csh",
        "tcsh",
        "ash",
        "elvish",
        "xonsh",
        "yash",
        "ion",
        "osh",
        "bsh",
        "rc",
        "eshell",
        "hush",
        #[cfg(windows)]
        "powershell",
        #[cfg(windows)]
        "cmd",
        #[cfg(windows)]
        "wsl",
    ] {
        let program = format!("{name}{}", env::consts::EXE_SUFFIX);
        if let Some(path) = dirs
            .iter()
            .map(|d| d.join(&program))
            .find(|p| executable(p))
        {
            add(path);
        }
    }
    #[cfg(unix)]
    if let Ok(text) = std::fs::read_to_string("/etc/shells") {
        for path in text
            .lines()
            .filter_map(|line| line.split('#').next()?.split_whitespace().next())
        {
            add(path.into());
        }
    }
    shells
}

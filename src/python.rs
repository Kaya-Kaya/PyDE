use std::{cell::RefCell, io, process::Stdio, time::Instant};

use anyhow::{Context, Result};
use smol::{
    Unblock,
    channel::Receiver,
    future,
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

#[cfg(test)]
mod inspector_tests;
mod pause;
pub(crate) use pause::{CallStack, Pause, Variable, Variables};

#[derive(Clone, Debug, serde::Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DebugCommand {
    SelectFrame {
        index: usize,
    },
    Resume {
        command: &'static str,
        breakpoints: Vec<usize>,
    },
    Toggle {
        row: usize,
    },
    Watch {
        expression: String,
    },
    RemoveWatch {
        row: usize,
    },
    Copy {
        row: usize,
    },
    BeginEdit {
        row: usize,
    },
    Edit {
        row: usize,
        expression: String,
    },
}

impl DebugCommand {
    pub fn resume(command: &'static str, breakpoints: Vec<usize>) -> Self {
        Self::Resume {
            command,
            breakpoints,
        }
    }
}

pub struct DebugSession {
    pub commands: Receiver<DebugCommand>,
    pub breakpoints: Vec<usize>,
}

// Consume exactly the source bytes so the rest of stdin belongs to the program.
// In debug mode fd 2 initially carries commands. Save it for pdb, then restore
// stderr to the merged output stream before running any user code.
const RUNNER: &str = concat!(
    r#"
import os, sys, linecache, types
debug = sys.argv[2] == 'debug'
if debug:
    commands = os.fdopen(os.dup(2), 'r', encoding='utf-8')
    os.dup2(1, 2)
    import json
    breakpoints = json.loads(sys.argv[3])
source = sys.stdin.buffer.read(int(sys.argv[1])).decode('utf-8')
script, module, active = sys.argv[4:7]
filename = script or ('<untitled.py>' if debug else '<stdin>')
watches = json.loads(sys.argv[7]) if debug else []
entry = sys.argv[8]
sys.argv = [filename if debug or script else '-', *sys.argv[9:]]
main = sys.modules['__main__'] = types.ModuleType('__main__')
namespace = vars(main)
if entry:
    import json
    from importlib.metadata import EntryPoint
    name, target = json.loads(entry)
    sys.argv[0] = name
    filename = '<project script>'
    namespace['_entry'] = EntryPoint(name=name, value=target, group='console_scripts')
    code = compile('raise SystemExit(_entry.load()())', filename, 'exec')
elif module:
    import runpy
    _, spec, code = runpy._get_module_details(module)
    filename = sys.argv[0] = spec.origin
    namespace.update(__spec__=spec, __package__=spec.parent, __loader__=spec.loader, __cached__=spec.cached)
else:
    if script and not getattr(sys.flags, 'safe_path', sys.flags.isolated):
        sys.path[0] = os.path.dirname(script)
    linecache.cache[filename] = (len(source), None, source.splitlines(True), filename)
    code = compile(source, filename, 'exec')
main.__file__ = filename
if debug:
    exec(r'''"#,
    include_str!("python/inspector.py"),
    r#"''')
    exec(r'''"#,
    include_str!("python/debugger.py"),
    r#"''')
    run_debugger(code, namespace, commands, breakpoints, active or filename, watches)
else:
    exec(code, namespace)
"#
);

#[cfg(test)]
async fn run(
    source: &str,
    input: Receiver<String>,
    session: Option<DebugSession>,
    show: impl FnMut(String, Option<Pause>),
) -> Result<String> {
    run_in(None, source, input, session, show).await
}

#[cfg(test)]
pub async fn run_in(
    environment: Option<&crate::project::Project>,
    source: &str,
    input: Receiver<String>,
    session: Option<DebugSession>,
    show: impl FnMut(String, Option<Pause>),
) -> Result<String> {
    launch(
        environment,
        Default::default(),
        source,
        input,
        session,
        show,
    )
    .await
}

pub(crate) async fn launch(
    environment: Option<&crate::project::Project>,
    config: crate::project::runs::Launch,
    source: &str,
    input: Receiver<String>,
    session: Option<DebugSession>,
    mut show: impl FnMut(String, Option<Pause>),
) -> Result<String> {
    // Share a pipe so tracebacks and prints appear in the order Python wrote them.
    let (reader, writer) = io::pipe()?;
    let breakpoints = session
        .as_ref()
        .map(|s| s.breakpoints.as_slice())
        .unwrap_or_default();
    let breakpoints = serde_json::to_string(breakpoints)?;
    let (stderr, mut debugger) = if let Some(session) = session {
        let (read, write) = io::pipe()?;
        (
            Stdio::from(read),
            Some((session.commands, Unblock::new(write))),
        )
    } else {
        (Stdio::from(writer.try_clone()?), None)
    };
    let mut started = Instant::now();
    let mut command = if let Some(shell) = &config.shell {
        anyhow::ensure!(debugger.is_none(), "Cannot debug a shell command");
        #[cfg(unix)]
        let mut command = {
            let mut cmd = Command::new("/bin/sh");
            let script = if config.arguments.is_empty() {
                shell.clone()
            } else {
                format!("{shell} \"$@\"")
            };
            cmd.arg("-c").arg(script).arg("pyde");
            cmd
        };
        #[cfg(windows)]
        let mut command = {
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/D", "/C", shell]);
            cmd
        };
        command.args(&config.arguments);
        command
    } else {
        let mut command = if let Some((program, args)) = config.launcher.split_first() {
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        } else {
            match environment {
                Some(project) => {
                    let mut command = match &project.runtime {
                        crate::project::Runtime::Uv => {
                            let mut uv = Command::new("uv");
                            uv.args(["run", "--quiet", "--project"])
                                .arg(&project.root)
                                .args(["--", "python"]);
                            uv
                        }
                        crate::project::Runtime::Python(path) => Command::new(path),
                    };
                    command.current_dir(&project.root);
                    command
                }
                None => Command::new("python3"),
            }
        };
        command
            .args(&config.interpreter_arguments)
            .args(["-u", "-c", RUNNER])
            .arg(source.len().to_string())
            .arg(if debugger.is_some() { "debug" } else { "run" })
            .arg(breakpoints)
            .arg(
                config
                    .script
                    .as_deref()
                    .unwrap_or_else(|| std::path::Path::new("")),
            )
            .arg(config.module.as_deref().unwrap_or_default())
            .arg(
                config
                    .active_file
                    .as_deref()
                    .unwrap_or_else(|| std::path::Path::new("")),
            )
            .arg(serde_json::to_string(&config.watches)?)
            .arg(
                config
                    .entry_point
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?
                    .unwrap_or_default(),
            )
            .args(&config.arguments)
            .env("PYTHONIOENCODING", "utf-8");
        command
    };
    if let Some(dir) = &config.directory {
        command.current_dir(dir);
    }
    for file in &config.env_files {
        for pair in dotenvy::from_path_iter(file)
            .with_context(|| format!("Cannot read {}", file.display()))?
        {
            let (key, value) = pair?;
            command.env(key, value);
        }
    }
    let mut child = command
        .envs(&config.environment)
        .stdin(Stdio::piped())
        .stdout(writer)
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn()
        .context("Could not start the configured process")?;
    // Release the parent's copies of the pipe writers so exit delivers EOF.
    drop(command);
    let mut stdin = child.stdin.take().unwrap();
    if config.shell.is_none() && config.module.is_none() && config.entry_point.is_none() {
        stdin.write_all(source.as_bytes()).await?;
    }

    // Both futures run on the same task. Echo submitted lines in the same
    // transcript as the prompts, without feeding them to the debugger.
    let mut bytes = Vec::new();
    let transcript = RefCell::new(|data: &[u8], pause: Option<Pause>| {
        if bytes.len() + data.len() > 256 * 1024 {
            return false;
        }
        bytes.extend_from_slice(data);
        show(String::from_utf8_lossy(&bytes).into_owned(), pause);
        true
    });
    let transcript = &transcript;
    const LIMIT: &str = "Stopped · output limit reached";

    // Drain output concurrently even when a large input line fills the pipe.
    // Dropping the sender closes stdin; program exit cancels a pending receive.
    let send_input = async move {
        while let Ok(line) = input.recv().await {
            if !transcript.borrow_mut()(line.as_bytes(), None) {
                return Ok(LIMIT.into());
            }
            if let Err(err) = stdin.write_all(line.as_bytes()).await {
                if err.kind() != io::ErrorKind::BrokenPipe {
                    return Err(err.into());
                }
                break;
            }
        }
        drop(stdin);
        future::pending().await
    };

    let read_output = async {
        let mut output = Unblock::new(reader);
        let mut chunk = [0; 8192];
        let mut decoder = pause::Decoder::default();
        loop {
            let n = output.read(&mut chunk).await?;
            if n == 0 {
                if !decoder.pending.is_empty() {
                    transcript.borrow_mut()(&decoder.pending, None);
                }
                break;
            }
            if debugger.is_some() {
                decoder.push(&chunk[..n]);
            } else if !transcript.borrow_mut()(&chunk[..n], None) {
                return Ok(LIMIT.into());
            }
            while let Some((data, pause)) = decoder.next_event()? {
                let is_paused = pause.is_some();
                if !transcript.borrow_mut()(&data, pause) {
                    return Ok(LIMIT.into());
                }
                if !is_paused {
                    continue;
                }
                let Some((commands, control)) = &mut debugger else {
                    unreachable!()
                };
                let paused = Instant::now();
                let command = commands.recv().await?;
                started += paused.elapsed();
                let mut message = serde_json::to_vec(&command)?;
                message.push(b'\n');
                control.write_all(&message).await?;
                control.flush().await?;
            }
        }
        let status = child.status().await?;
        Ok(if status.success() {
            let elapsed = started.elapsed();
            if elapsed.as_secs() == 0 {
                format!("Ran in {} ms", elapsed.as_millis())
            } else {
                format!("Ran in {:.2} s", elapsed.as_secs_f64())
            }
        } else {
            status.to_string()
        })
    };
    future::or(read_output, send_input).await
}

#[test]
#[cfg(unix)]
fn custom_command_preserves_arguments_and_working_directory() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let profile = crate::project::runs::Profile {
        command: Some("printf '%s\\n' \"$PWD\"".into()),
        arguments: vec!["two words".into(), "$HOME".into()],
        ..Default::default()
    };
    let mut output = String::new();
    let launch = launch(
        None,
        profile.launch(&root, false)?,
        "",
        smol::channel::bounded(1).1,
        None,
        |text, _| output = text,
    );
    smol::block_on(launch)?;
    assert_eq!(output, format!("{}\ntwo words\n$HOME\n", root.display()));
    Ok(())
}

#[test]
fn project_script_calls_function_with_arguments_and_stops_at_breakpoint() -> Result<()> {
    use crate::project::runs::Profile;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let script = root.join("cli_example.py");
    std::fs::write(
        &script,
        "def main():\n    import os, sys\n    print(sys.argv, os.environ['MODE'])\n    return 0\n",
    )?;
    std::fs::write(
        root.join("pyproject.toml"),
        "[project.scripts]\nmy-cli='cli_example:main'\n",
    )?;
    let profile = Profile {
        entry_point: Some("my-cli".into()),
        arguments: vec!["two words".into()],
        debug_arguments: Some(vec!["debug".into()]),
        environment: std::collections::BTreeMap::from([("MODE".into(), "test".into())]),
        ..Default::default()
    };
    for debug in [false, true] {
        let mut config = profile.launch(&root, debug)?;
        config.active_file = Some(script.clone());
        let (tx, commands) = smol::channel::bounded(1);
        let session = debug.then_some(DebugSession {
            commands,
            breakpoints: vec![3],
        });
        let mut output = String::new();
        let mut stops = vec![];
        let task = launch(
            None,
            config,
            "",
            smol::channel::bounded(1).1,
            session,
            |text, pause| {
                output = text;
                if let Some(p) = pause {
                    stops.push(p.line);
                    tx.try_send(DebugCommand::resume("continue", vec![]))
                        .unwrap();
                }
            },
        );
        smol::block_on(future::race(task, async {
            smol::Timer::after(std::time::Duration::from_secs(8)).await;
            anyhow::bail!("entry point timed out")
        }))?;
        assert_eq!(
            output.trim(),
            if debug {
                "['my-cli', 'debug'] test"
            } else {
                "['my-cli', 'two words'] test"
            }
        );
        assert_eq!(stops, if debug { vec![Some(3)] } else { vec![] });
    }
    Ok(())
}

#[test]
fn configured_module_runs_and_debugs_with_different_arguments() -> Result<()> {
    use crate::project::runs::Profile;
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let script = root.join("example.py");
    std::fs::write(
        &script,
        "import os,sys\nprint(sys.argv[1:], os.environ['FROM_FILE'],os.environ['EXPLICIT'])\n",
    )?;
    std::fs::write(root.join(".env"), "FROM_FILE=loaded\nEXPLICIT=old\n")?;
    let profile = Profile {
        module: Some("example".into()),
        arguments: vec!["run value".into()],
        debug_arguments: Some(vec!["debug".into()]),
        env_files: vec![".env".into()],
        environment: std::collections::BTreeMap::from([("EXPLICIT".into(), "new".into())]),
        ..Default::default()
    };
    for debug in [false, true] {
        let mut config = profile.launch(&root, debug)?;
        config.active_file = Some(script.clone());
        let (tx, commands) = smol::channel::bounded(1);
        let mut output = String::new();
        let mut stops = vec![];
        let session = debug.then_some(DebugSession {
            commands,
            breakpoints: vec![2],
        });
        let task = launch(
            None,
            config,
            "",
            smol::channel::bounded(1).1,
            session,
            |text, pause| {
                output = text;
                if let Some(p) = pause {
                    stops.push(p.line);
                    tx.try_send(DebugCommand::resume("continue", vec![]))
                        .unwrap();
                }
            },
        );
        smol::block_on(future::race(task, async {
            smol::Timer::after(std::time::Duration::from_secs(8)).await;
            anyhow::bail!("launch timed out")
        }))?;
        assert_eq!(
            output.trim(),
            if debug {
                "['debug'] loaded new"
            } else {
                "['run value'] loaded new"
            }
        );
        assert_eq!(stops, if debug { vec![Some(2)] } else { vec![] });
    }
    Ok(())
}

#[test]
fn step_over_input_reaches_next_script_line_after_enter() {
    let (tx, input) = smol::channel::bounded(1);
    let (control, commands) = smol::channel::bounded(1);
    let mut stops = Vec::new();
    let mut output = String::new();
    let run = run(
        "count = 42\nname = input('Name: ')\nprint(name)",
        input,
        Some(DebugSession {
            commands,
            breakpoints: vec![2],
        }),
        |text, pause| {
            if let Some(pause) = pause {
                stops.push(pause.line);
                let command = if stops.len() == 1 { "step" } else { "continue" };
                control
                    .try_send(DebugCommand::resume(command, vec![2]))
                    .unwrap();
            } else if text == "Name: " {
                tx.try_send("Zoë\n".into()).unwrap();
            }
            output = text;
        },
    );
    let status = smol::block_on(future::or(run, async {
        smol::Timer::after(std::time::Duration::from_secs(5)).await;
        anyhow::bail!("Step stalled on input()")
    }))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{status}: {output}");
    assert_eq!(stops, [Some(2), Some(3)]);
    assert_eq!(output, "Name: Zoë\nZoë\n");
}

#[test]
fn prompts_accept_lines_and_eof_in_run_and_debug() {
    for debug in [false, true] {
        let (tx, input) = smol::channel::unbounded();
        let mut tx = Some(tx);
        let mut output = String::new();
        let source = "import sys\nname = input('Name: ')\nprint('Hi', name)\nprint('Lines:', list(sys.stdin))";
        let run = run(
            source,
            input,
            debug.then_some(DebugSession {
                commands: smol::channel::bounded(1).1,
                breakpoints: vec![],
            }),
            |text, paused| {
                assert!(paused.is_none(), "unexpected pause without breakpoints");
                if text.ends_with("Name: ")
                    && let Some(sender) = tx.take()
                {
                    sender.try_send("Zoë\n".to_string()).unwrap();
                    sender.try_send("\n".to_string()).unwrap();
                }
                output = text;
            },
        );
        let status = smol::block_on(future::or(run, async {
            smol::Timer::after(std::time::Duration::from_secs(5)).await;
            anyhow::bail!("Python blocked waiting for input")
        }))
        .unwrap();
        assert!(status.starts_with("Ran in "), "{status}: {output}");
        assert!(output.contains("Name: Zoë\n"), "{output}");
        assert!(output.ends_with("Hi Zoë\nLines: ['\\n']\n"), "{output}");
    }
}

#[test]
fn captures_prints_and_tracebacks_in_order() {
    let mut output = String::new();
    let status = smol::block_on(run(
        "print('hello 🐍')\n1/0",
        smol::channel::bounded(1).1,
        None,
        |s, _| output = s,
    ))
    .unwrap();
    assert!(output.starts_with("hello 🐍\nTraceback"));
    assert!(output.contains("ZeroDivisionError"));
    assert!(!status.starts_with("Ran in "));
}

#[test]
fn debugger_skips_return_stops_but_keeps_repeated_breakpoints() {
    for (source, breakpoint, command, expected) in [
        ("first = 1", 1, "next", vec![1]),
        (
            "def foo():\n    return 42\ny = foo()\nprint(y)",
            2,
            "next",
            vec![2, 4],
        ),
        (
            "for i in range(2):\n    print(i)",
            2,
            "continue",
            vec![2, 2],
        ),
    ] {
        let (tx, commands) = smol::channel::unbounded();
        let mut stops = Vec::new();
        let session = DebugSession {
            commands,
            breakpoints: vec![breakpoint],
        };
        let status = smol::block_on(run(
            source,
            smol::channel::bounded(1).1,
            Some(session),
            |text, paused| {
                if let Some(pause) = paused {
                    stops.push(pause.line.unwrap());
                    assert!(stops.len() <= expected.len(), "Unexpected stop: {text}");
                    tx.try_send(DebugCommand::resume(command, vec![breakpoint]))
                        .unwrap();
                }
            },
        ))
        .unwrap();
        assert!(status.starts_with("Ran in "), "{status}");
        assert_eq!(stops, expected);
    }
}

#[test]
fn debug_runs_to_breakpoints_and_updates_them_on_continue() {
    let (tx, commands) = smol::channel::unbounded();
    let mut pauses = Vec::new();
    let mut output = String::new();
    let session = DebugSession {
        commands,
        breakpoints: vec![2, 3],
    };
    let status = smol::block_on(run(
        "x = 1\nx += 2\nx += 3\nprint(x)",
        smol::channel::bounded(1).1,
        Some(session),
        |text, paused| {
            if let Some(pause) = paused {
                assert!(text.is_empty(), "Output before print: {text}");
                pauses.push(pause.line.unwrap());
                tx.try_send(DebugCommand::resume("continue", vec![4]))
                    .unwrap();
            }
            output = text;
        },
    ))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{output}");
    assert_eq!(pauses, [2, 4]);
    assert_eq!(output, "6\n");
}

#[test]
fn variables_follow_the_frame_and_keep_shadowed_globals() {
    let (tx, commands) = smol::channel::unbounded();
    let mut frames = Vec::new();
    let source = "import math\nclass Example: pass\nn = 99\ndef inc(n):\n    result = n + 1\n    return result\nx = inc(3)\nprint(x)";
    let status = smol::block_on(run(
        source,
        smol::channel::bounded(1).1,
        Some(DebugSession {
            commands,
            breakpoints: vec![6, 8],
        }),
        |_, pause| {
            if let Some(pause) = pause {
                frames.push(pause.variables);
                tx.try_send(DebugCommand::resume("continue", vec![6, 8]))
                    .unwrap();
            }
        },
    ))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{status}");
    assert_eq!(frames.len(), 2);
    let rows = &frames[0].rows;
    assert!(rows.iter().any(|v| v.name == "n" && v.value == "3"));
    assert!(rows.iter().any(|v| v.name == "result" && v.value == "4"));
    assert!(rows.iter().any(|v| v.name == "n" && v.value == "99"));
    for category in ["Functions", "Classes", "Modules"] {
        assert!(
            rows.iter()
                .any(|row| row.name == category && row.depth == 1 && row.expanded == Some(false))
        );
    }
    assert!(
        !frames[1]
            .rows
            .iter()
            .any(|v| v.name == "Locals" || v.name == "result")
    );
    assert!(
        frames[1]
            .rows
            .iter()
            .any(|v| v.name == "x" && v.value == "4")
    );
}

#[test]
fn debug_steps_and_inspects_module_globals() {
    let (tx, rx) = smol::channel::unbounded();
    for command in ["next\n", "continue\n"] {
        tx.try_send(DebugCommand::resume(command, vec![])).unwrap();
    }
    drop(tx);
    let mut output = String::new();
    let mut snapshots = Vec::new();
    let status = smol::block_on(run(
        "x = 41\nprint(x + 1)",
        smol::channel::bounded(1).1,
        Some(DebugSession {
            commands: rx,
            breakpoints: vec![1],
        }),
        |s, pause| {
            if let Some(pause) = pause {
                snapshots.push(
                    pause
                        .variables
                        .rows
                        .into_iter()
                        .filter(|v| !v.group)
                        .collect::<Vec<_>>(),
                );
            }
            output = s;
        },
    ))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{status}: {output}");
    assert_eq!(output, "42\n");
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots[0].is_empty(), "{:?}", snapshots[0]);
    assert_eq!(snapshots[1].len(), 1);
    assert_eq!(snapshots[1][0].name, "x");
    assert_eq!(snapshots[1][0].type_name, "int");
    assert_eq!(snapshots[1][0].value, "41");
}

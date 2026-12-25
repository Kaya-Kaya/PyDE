use std::{cell::RefCell, io, process::Stdio, time::Instant};

use anyhow::{Context, Result};
use smol::{
    Unblock,
    channel::Receiver,
    future,
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

pub const LOCALS: &str = "pp {k:v for k,v in locals().items() if not k.startswith('__')}\n";

pub type DebugCommand = (&'static str, Vec<usize>);

pub struct DebugSession {
    pub commands: Receiver<DebugCommand>,
    pub breakpoints: Vec<usize>,
}

// Consume exactly the source bytes so the rest of stdin belongs to the program.
// In debug mode fd 2 initially carries commands. Save it for pdb, then restore
// stderr to the merged output stream before running any user code.
const RUNNER: &str = r#"
import os, sys, linecache, types
debug = sys.argv[2] == 'debug'
if debug:
    commands = os.fdopen(os.dup(2), 'r', encoding='utf-8')
    os.dup2(1, 2)
    import json
    breakpoints = json.loads(sys.argv[3])
source = sys.stdin.buffer.read(int(sys.argv[1])).decode('utf-8')
filename = '<untitled.py>' if debug else '<stdin>'
linecache.cache[filename] = (len(source), None, source.splitlines(True), filename)
sys.argv = [filename if debug else '-']
main = sys.modules['__main__'] = types.ModuleType('__main__')
main.__file__ = filename
namespace = vars(main)
code = compile(source, filename, 'exec')
if debug:
    import pdb
    class Debugger(pdb.Pdb):
        first_line = True

        def sync_breakpoints(self, lines):
            self.clear_all_breaks()
            for line in lines:
                self.set_break(filename, line)

        def user_line(self, frame):
            if self.first_line:
                self.first_line = False
                if breakpoints and frame.f_lineno not in breakpoints:
                    self.set_continue()
                    return
            super().user_line(frame)

        def precmd(self, line):
            if not line.startswith('['):
                return super().precmd(line)
            command, lines = json.loads(line)
            self.sync_breakpoints(lines)
            return super().precmd(command.strip())

    debugger = Debugger(stdin=commands, stdout=sys.stdout, readrc=False)
    debugger.sync_breakpoints(breakpoints)
    debugger.prompt = '\x1ePYDE_PAUSED\x1e'
    debugger.run(code, namespace)
else:
    exec(code, namespace)
"#;

pub async fn run(
    source: &str,
    input: Receiver<String>,
    session: Option<DebugSession>,
    mut show: impl FnMut(String, bool),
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
    let mut child = Command::new("python3")
        .args(["-u", "-c", RUNNER])
        .arg(source.len().to_string())
        .arg(if debugger.is_some() { "debug" } else { "run" })
        .arg(breakpoints)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(writer)
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn()
        .context("Could not start python3")?;
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(source.as_bytes()).await?;

    // Both futures run on the same task. Echo submitted lines in the same
    // transcript as the prompts, without feeding them to the debugger.
    let mut bytes = Vec::new();
    let transcript = RefCell::new(|data: &[u8], debug_output: bool| {
        if bytes.len() + data.len() > 256 * 1024 {
            return None;
        }
        bytes.extend_from_slice(data);
        const PAUSE: &[u8] = b"\x1ePYDE_PAUSED\x1e";
        let paused = debug_output && bytes.ends_with(PAUSE);
        if paused {
            bytes.truncate(bytes.len() - PAUSE.len());
        }
        show(String::from_utf8_lossy(&bytes).into_owned(), paused);
        Some(paused)
    });
    let transcript = &transcript;
    const LIMIT: &str = "Stopped · output limit reached";

    // Drain output concurrently even when a large input line fills the pipe.
    // Dropping the sender closes stdin; program exit cancels a pending receive.
    let send_input = async move {
        while let Ok(line) = input.recv().await {
            if transcript.borrow_mut()(line.as_bytes(), false).is_none() {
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
        loop {
            let n = output.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            let Some(is_paused) = transcript.borrow_mut()(&chunk[..n], debugger.is_some()) else {
                return Ok(LIMIT.into());
            };
            if is_paused && let Some((commands, control)) = &mut debugger {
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
fn prompts_accept_lines_and_eof_in_run_and_debug() {
    for debug in [false, true] {
        let (tx, input) = smol::channel::unbounded();
        let mut tx = Some(tx);
        let (control, commands) = smol::channel::unbounded();
        let mut output = String::new();
        let source = "import sys\nname = input('Name: ')\nprint('Hi', name)\nprint('Lines:', list(sys.stdin))";
        let run = run(
            source,
            input,
            debug.then_some(DebugSession {
                commands,
                breakpoints: vec![],
            }),
            |text, paused| {
                if paused {
                    control.try_send(("continue", vec![])).unwrap();
                } else if text.ends_with("Name: ")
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
            if paused {
                pauses.push(text.lines().last().unwrap().to_owned());
                tx.try_send(("continue", vec![4])).unwrap();
            }
            output = text;
        },
    ))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{output}");
    assert_eq!(pauses, ["-> x += 2", "-> print(x)"]);
    assert!(output.ends_with("6\n"));
}

#[test]
fn debug_steps_and_inspects_locals() {
    let (tx, rx) = smol::channel::unbounded();
    for command in ["next\n", LOCALS, "continue\n"] {
        tx.try_send((command, vec![])).unwrap();
    }
    drop(tx);
    let mut output = String::new();
    let status = smol::block_on(run(
        "x = 41\nprint(x + 1)",
        smol::channel::bounded(1).1,
        Some(DebugSession {
            commands: rx,
            breakpoints: vec![],
        }),
        |s, _| output = s,
    ))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{status}: {output}");
    assert!(
        output.contains("-> x = 41") && output.contains("'x': 41") && output.ends_with("42\n"),
        "{output}"
    );
}

use std::{io, process::Stdio, time::Instant};

use anyhow::{Context, Result};
use smol::{
    Unblock,
    channel::Receiver,
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

pub const LOCALS: &str = "pp {k:v for k,v in locals().items() if not k.startswith('__')}\n";

// Read exactly the buffer's UTF-8 bytes, leaving stdin open for debugger commands.
const DEBUGGER: &str = r#"
import io, linecache, pdb, sys
source = sys.stdin.buffer.read(int(sys.argv[1])).decode('utf-8')
filename = '<untitled.py>'
linecache.cache[filename] = (len(source), None, source.splitlines(True), filename)
debugger = pdb.Pdb(stdin=sys.stdin, stdout=sys.stdout, readrc=False)
debugger.prompt = '\x1ePYDE_PAUSED\x1e'
sys.stdin = io.StringIO('')
sys.argv = [filename]
debugger.run(compile(source, filename, 'exec'), {'__name__': '__main__', '__file__': filename})
"#;

pub async fn run(
    source: &str,
    commands: Option<Receiver<&'static str>>,
    mut show: impl FnMut(String, bool),
) -> Result<String> {
    // Share a pipe so tracebacks and prints appear in the order Python wrote them.
    let (reader, writer) = io::pipe()?;
    let mut command = Command::new("python3");
    command.arg("-u");
    if commands.is_some() {
        command.args(["-c", DEBUGGER]).arg(source.len().to_string());
    } else {
        command.arg("-");
    }
    let mut started = Instant::now();
    let mut child = command
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .kill_on_drop(true)
        .spawn()
        .context("Could not start python3")?;
    drop(command);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(source.as_bytes()).await?;
    let mut debugger = commands.map(|commands| (commands, stdin));

    let mut output = Unblock::new(reader);
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let n = output.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > 256 * 1024 {
            return Ok("Stopped · output limit reached".into());
        }
        if let Some((commands, stdin)) = &mut debugger
            && let Some(output) = bytes.strip_suffix(b"\x1ePYDE_PAUSED\x1e")
        {
            bytes.truncate(output.len());
            show(String::from_utf8_lossy(&bytes).into_owned(), true);
            let paused = Instant::now();
            let command = commands.recv().await?;
            started += paused.elapsed();
            stdin.write_all(command.as_bytes()).await?;
        } else {
            show(String::from_utf8_lossy(&bytes).into_owned(), false);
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
}

#[test]
fn captures_prints_and_tracebacks_in_order() {
    let mut output = String::new();
    let status = smol::block_on(run("print('hello 🐍')\n1/0", None, |s, _| output = s)).unwrap();
    assert!(output.starts_with("hello 🐍\nTraceback"));
    assert!(output.contains("ZeroDivisionError"));
    assert!(!status.starts_with("Ran in "));
}

#[test]
fn debug_steps_and_inspects_locals() {
    let (tx, rx) = smol::channel::unbounded();
    for command in ["next\n", LOCALS, "continue\n"] {
        tx.try_send(command).unwrap();
    }
    drop(tx);
    let mut output = String::new();
    let status = smol::block_on(run("x = 41\nprint(x + 1)", Some(rx), |s, _| output = s)).unwrap();
    assert!(status.starts_with("Ran in "), "{status}: {output}");
    assert!(
        output.contains("-> x = 41") && output.contains("'x': 41") && output.ends_with("42\n"),
        "{output}"
    );
}

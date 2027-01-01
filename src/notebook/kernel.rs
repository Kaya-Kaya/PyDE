use crate::project::{self, Project, Runtime};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use smol::{
    channel::{self, Receiver, Sender},
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    prelude::*,
    process::Command,
};
use std::{path::PathBuf, process::Stdio, time::Duration};

const BRIDGE: &str = include_str!("bridge.py");

pub(crate) struct Launch {
    pub directory: PathBuf,
    pub project: Option<Project>,
    pub interpreter: Option<PathBuf>,
}

impl Launch {
    async fn interpreter(&self) -> Result<PathBuf> {
        if let Some(path) = &self.interpreter {
            return Ok(path.clone());
        }
        let mut command = if let Some(project) = &self.project {
            let ready = project::environment::prepare(project).await?;
            match ready.runtime {
                Runtime::Python(path) => return Ok(path),
                Runtime::Uv => {
                    let mut cmd = Command::new("uv");
                    cmd.args(["run", "--quiet", "--project"])
                        .arg(&ready.root)
                        .args(["--", "python"]);
                    cmd
                }
            }
        } else {
            Command::new(if cfg!(windows) { "python" } else { "python3" })
        };
        let out = command
            .args(["-I", "-c", "import sys; print(sys.executable)"])
            .kill_on_drop(true)
            .output()
            .await
            .context("Cannot start Python")?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim().into())
    }

    async fn start(self, commands: Receiver<Value>, events: Sender<Value>) -> Result<()> {
        let python = self.interpreter().await?;
        let installed = Command::new(&python)
            .args(["-I", "-c", "import ipykernel, jupyter_client"])
            .kill_on_drop(true)
            .output()
            .await?
            .status
            .success();
        let mut cmd = if installed {
            Command::new(&python)
        } else {
            let mut uv = Command::new("uv");
            uv.args([
                "run",
                "--quiet",
                "--no-project",
                "--isolated",
                "--no-config",
                "--with",
                "ipykernel",
                "--with",
                "jupyter-client",
                "--python",
            ])
            .arg(&python)
            .args(["--", "python"]);
            uv
        };
        if commands.is_closed() {
            return Ok(());
        }
        let mut child = cmd
            .args(["-I", "-u", "-c", BRIDGE])
            .arg(&python)
            .arg(&self.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start Jupyter: install uv or ipykernel and jupyter_client")?;
        drop(cmd);
        let mut input = child.stdin.take().unwrap();
        let inspector = concat!(
            include_str!("../python/inspector.py"),
            "\n",
            include_str!("inspector.py")
        );
        input
            .write_all(format!("{}\n", json!(inspector)).as_bytes())
            .await?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut stderr = child.stderr.take().unwrap();
        let write = async move {
            while let Ok(command) = commands.recv().await {
                input.write_all(format!("{command}\n").as_bytes()).await?;
            }
            drop(input);
            smol::Timer::after(Duration::from_secs(5)).await;
            Ok::<(), anyhow::Error>(())
        };
        let read = async {
            while let Some(line) = lines.next().await {
                let event = serde_json::from_str::<Value>(&line?)?;
                if events.send(event).await.is_err() {
                    break;
                }
            }
            let status = child.status().await?;
            ensure!(status.success(), "Jupyter exited: {status}");
            Ok(())
        };
        let errors = async {
            let mut tail = String::new();
            let mut bytes = [0; 4096];
            while let Ok(n) = stderr.read(&mut bytes).await {
                if n == 0 {
                    break;
                }
                tail.push_str(&String::from_utf8_lossy(&bytes[..n]));
                if tail.len() > 8192 {
                    tail.drain(..tail.ceil_char_boundary(tail.len() - 4096));
                }
            }
            tail
        };
        let io = async {
            let (result, tail) = smol::future::zip(read, errors).await;
            result.with_context(|| format!("Jupyter: {}", tail.trim()))
        };
        smol::future::race(write, io).await
    }
}

pub(crate) fn start(launch: Launch) -> (Sender<Value>, Receiver<Value>) {
    let (send, commands) = channel::unbounded();
    let (events, receive) = channel::bounded(32);
    smol::spawn(async move {
        if let Err(err) = launch.start(commands, events.clone()).await {
            let _ = events
                .send(json!({"event":"failure","message":format!("{err:#}")}))
                .await;
        }
    })
    .detach();
    (send, receive)
}

#[test]
#[ignore = "requires Python and uv or Jupyter"]
fn notebook_inspector_edits_kernel_state_without_advancing_execution_count() {
    smol::block_on(smol::future::race(
        async {
            let dir = tempfile::tempdir().unwrap();
            let (tx, rx) = start(Launch {
                directory: dir.path().into(),
                project: None,
                interpreter: None,
            });
            let ready = rx.recv().await.unwrap();
            assert_eq!(ready["event"], "ready", "{ready}");
            let request = async |command: Value| {
                tx.send(command).await.unwrap();
                let msg = rx.recv().await.unwrap();
                let vars: crate::python::Variables =
                    serde_json::from_value(msg["variables"].clone())
                        .unwrap_or_else(|_| panic!("{msg}"));
                assert!(vars.error.is_none(), "{vars:?}");
                (
                    msg["count"].clone(),
                    vars.rows,
                    vars.clipboard,
                    vars.edit_value,
                )
            };
            let inspect = async |cmd: crate::python::DebugCommand| {
                request(json!({"op":"inspect","command":cmd})).await
            };
            use crate::python::DebugCommand::*;
            let (count, rows, _, _) =
                request(json!({"op":"run","source":"x = 40\nitems = [x, 2]"})).await;
            assert_eq!(count, 1);
            let row = rows.iter().position(|r| r.name == "items").unwrap();
            assert_eq!(rows[row].expanded, Some(false));
            let (_, rows, _, _) = inspect(Toggle { row }).await;
            assert_eq!(rows[row + 1].value, "40");
            let row = rows.iter().position(|r| r.name == "x").unwrap();
            assert_eq!(inspect(BeginEdit { row }).await.3.as_deref(), Some("40"));
            inspect(Edit {
                row,
                expression: "x + 2".into(),
            })
            .await;
            assert_eq!(inspect(Copy { row }).await.2.as_deref(), Some("42"));
            inspect(Watch {
                expression: "x * 2".into(),
            })
            .await;
            let (count, rows, _, _) =
                request(json!({"op":"run","source":"x += 1\nassert x == 43"})).await;
            assert_eq!(count, 2);
            assert!(
                rows.iter()
                    .any(|v| v.name == "x" && v.changed && v.value == "43")
            );
            let row = rows
                .iter()
                .position(|v| v.watch && v.value == "86")
                .unwrap();
            assert!(!inspect(RemoveWatch { row }).await.1.iter().any(|v| v.watch));
            drop(tx);
            assert!(rx.recv().await.is_err());
        },
        async {
            smol::Timer::after(Duration::from_secs(90)).await;
            panic!("kernel timeout")
        },
    ));
}

#[test]
#[ignore = "requires Python and uv or Jupyter"]
fn live_kernel_persists_and_handles_input_and_errors() {
    smol::block_on(smol::future::race(
        async {
            let dir = tempfile::tempdir().unwrap();
            let (tx, rx) = start(Launch {
                directory: dir.path().into(),
                project: None,
                interpreter: None,
            });
            let ready = rx.recv().await.unwrap();
            assert_eq!(ready["event"], "ready", "{ready}");
            for (code, expected) in [
                ("x = 41", true),
                ("print(input('Name: ')); x + 1", true),
                ("1/0", false),
            ] {
                tx.send(json!({"op":"run","source":code})).await.unwrap();
                let mut outputs = Vec::new();
                loop {
                    let msg = rx.recv().await.unwrap();
                    match msg["event"].as_str().unwrap() {
                        "input" => tx
                            .send(json!({"op":"input","value":crate::APP_TITLE}))
                            .await
                            .unwrap(),
                        "output" => outputs.push(msg["output"].clone()),
                        "done" => {
                            assert_eq!(msg["ok"], expected, "{msg} {outputs:?}");
                            if expected {
                                assert!(msg["variables"].to_string().contains("41"), "{msg}");
                            }
                            if code.starts_with("print") {
                                assert!(
                                    outputs[0]["text"]
                                        .as_str()
                                        .unwrap()
                                        .contains(crate::APP_TITLE)
                                );
                                assert_eq!(outputs.last().unwrap()["data"]["text/plain"], "42");
                            }
                            break;
                        }
                        _ => panic!("{msg}"),
                    }
                }
            }
            tx.send(json!({"op":"complete","source":"pri","cursor":3,"id":1}))
                .await
                .unwrap();
            let completion = rx.recv().await.unwrap();
            assert!(
                completion["matches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "print"),
                "{completion}"
            );
            tx.send(json!({"op":"run","source":"import time; print('started',flush=True); time.sleep(60)"})).await.unwrap();
            assert_eq!(rx.recv().await.unwrap()["output"]["text"], "started\n");
            tx.send(json!({"op":"interrupt"})).await.unwrap();
            loop {
                let msg = rx.recv().await.unwrap();
                if msg["event"] == "done" {
                    assert_eq!(msg["ok"], false);
                    break;
                }
            }
            drop(tx);
            assert!(rx.recv().await.is_err());
        },
        async {
            smol::Timer::after(Duration::from_secs(90)).await;
            panic!("kernel timeout")
        },
    ));
}

//! Blocking PTY reads, writes and process reaping run outside the UI thread.
use anyhow::Result;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use smol::channel::{self, Receiver, Sender};
use std::{
    io::{Read, Write},
    path::Path,
    thread,
    time::Duration,
};

pub(super) enum Event {
    Output(Vec<u8>),
    Exit,
    Error(String),
}

pub(super) struct Session {
    master: Box<dyn MasterPty + Send>,
    input: Sender<Vec<u8>>,
    stop: std::sync::mpsc::Sender<()>,
}

impl Session {
    pub fn spawn(path: &Path, directory: &Path) -> Result<(Self, Receiver<Event>)> {
        let pair = native_pty_system().openpty(PtySize::default())?;
        let mut cmd = CommandBuilder::new(path);
        cmd.cwd(directory);
        cmd.env("TERM", "xterm-256color");
        cmd.env("TERM_PROGRAM", "Pyde");
        cmd.env_remove("COLUMNS");
        cmd.env_remove("LINES");
        #[cfg(unix)]
        cmd.env("SHELL", path);
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let (events, output) = channel::bounded(64);
        let (input, keys) = channel::unbounded::<Vec<u8>>();
        let (stop, shutdown) = std::sync::mpsc::channel();
        let read_events = events.clone();
        thread::spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if read_events
                            .send_blocking(Event::Output(buffer[..n].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        thread::spawn(move || {
            while let Ok(data) = keys.recv_blocking() {
                if writer
                    .write_all(&data)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        thread::spawn(move || {
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        let _ = events.send_blocking(Event::Exit);
                        break;
                    }
                    Err(error) => {
                        let _ = events.send_blocking(Event::Error(error.to_string()));
                        break;
                    }
                    Ok(None) => {}
                }
                if !matches!(
                    shutdown.recv_timeout(Duration::from_millis(75)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        });
        Ok((
            Self {
                master: pair.master,
                input,
                stop,
            },
            output,
        ))
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
    }

    pub fn send(&self, data: Vec<u8>) {
        let _ = self.input.try_send(data);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

#[cfg(unix)]
#[test]
fn interactive_shell_keeps_state_and_uses_project_directory() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let (session, output) = Session::spawn(Path::new("/bin/sh"), &root)?;
    session.resize(30, 95)?;
    session.send(
        b"v=42\rtest -t 0 && printf 'value:%s cwd:%s\\n' \"$v\" \"$PWD\"\rstty size\rexit\r"
            .to_vec(),
    );
    let text = smol::block_on(smol::future::race(
        async {
            let mut data = Vec::new();
            let mut exited = false;
            while let Ok(event) = output.recv().await {
                match event {
                    Event::Output(bytes) => data.extend(bytes),
                    Event::Exit => exited = true,
                    Event::Error(error) => panic!("{error}"),
                }
            }
            assert!(exited);
            String::from_utf8_lossy(&data).into_owned()
        },
        async {
            smol::Timer::after(Duration::from_secs(5)).await;
            panic!("shell did not exit")
        },
    ));
    assert!(
        text.contains(&format!("value:42 cwd:{}", root.display())),
        "{text}"
    );
    assert!(text.contains("30 95"), "{text}");
    Ok(())
}

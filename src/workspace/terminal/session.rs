//! Blocking PTY reads, writes and process reaping run outside the UI thread.
use anyhow::Result;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use smol::channel::{self, Receiver, Sender};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

pub(super) enum Event {
    Output(Vec<u8>),
    Image(super::images::Image),
    Foreground(Option<String>),
    Exit(u32),
    Error(String),
}

pub(super) struct Session {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    input: Sender<Vec<u8>>,
    stop: std::sync::mpsc::Sender<()>,
}

impl Session {
    pub fn spawn(path: &Path, directory: &Path) -> Result<(Self, Receiver<Event>)> {
        let pair = native_pty_system().openpty(PtySize::default())?;
        let mut cmd = CommandBuilder::new(path);
        cmd.cwd(directory);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", crate::APP_TITLE);
        cmd.env_remove("COLUMNS");
        cmd.env_remove("LINES");
        #[cfg(unix)]
        cmd.env("SHELL", path);
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let master = Arc::new(Mutex::new(pair.master));
        let monitor = master.clone();
        let shell_pid = child.process_id();
        // Keep at most one decoded image waiting behind the current batch.
        let (events, output) = channel::bounded(1);
        let (input, keys) = channel::unbounded::<Vec<u8>>();
        let (stop, shutdown) = std::sync::mpsc::channel();
        let read_events = events.clone();
        thread::spawn(move || {
            let mut buffer = [0; 8192];
            let mut protocol = super::images::Protocol::default();
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if !protocol.feed(&buffer[..n], |event| {
                            read_events.send_blocking(event).is_ok()
                        }) {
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
            let mut last_name = None;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let _ = events.send_blocking(Event::Exit(status.exit_code()));
                        break;
                    }
                    Err(error) => {
                        let _ = events.send_blocking(Event::Error(error.to_string()));
                        break;
                    }
                    Ok(None) => {}
                }
                let name = foreground(&monitor, shell_pid);
                if name != last_name && events.try_send(Event::Foreground(name.clone())).is_ok() {
                    last_name = name;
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
                master,
                input,
                stop,
            },
            output,
        ))
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        self.master.lock().unwrap().resize(PtySize {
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

#[cfg(unix)]
fn foreground(master: &Mutex<Box<dyn MasterPty + Send>>, shell: Option<u32>) -> Option<String> {
    let pid = master.lock().ok()?.process_group_leader()?;
    if Some(pid as u32) == shell {
        return None;
    }
    #[cfg(target_os = "macos")]
    let name = {
        let mut buf = [0u8; 1024];
        // SAFETY: proc_name writes at most the supplied buffer length.
        let len = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if len <= 0 {
            return None;
        }
        String::from_utf8_lossy(&buf[..len as usize]).into_owned()
    };
    #[cfg(not(target_os = "macos"))]
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim_matches(|c: char| c.is_control() || c.is_whitespace());
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(windows)]
fn foreground(_: &Mutex<Box<dyn MasterPty + Send>>, shell: Option<u32>) -> Option<String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    // ConPTY has no foreground process group. Use the shell's newest child.
    let parent = Pid::from_u32(shell?);
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new());
    let child = system
        .processes()
        .values()
        .filter(|p| p.parent() == Some(parent))
        .max_by_key(|p| p.start_time())?;
    Some(
        child
            .name()
            .to_string_lossy()
            .trim_end_matches(".exe")
            .to_owned(),
    )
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
        b"v=42\rtest -t 0 && printf 'value:%s cwd:%s\\n' \"$v\" \"$PWD\"\recho colors:$TERM:$COLORTERM\rstty size\rexit\r"
            .to_vec(),
    );
    let text = smol::block_on(smol::future::race(
        async {
            let mut data = Vec::new();
            let mut exited = false;
            while let Ok(event) = output.recv().await {
                match event {
                    Event::Output(bytes) => data.extend(bytes),
                    Event::Foreground(_) => (),
                    Event::Image(_) => panic!("unexpected inline image"),
                    Event::Exit(code) => {
                        assert_eq!(code, 0);
                        exited = true;
                    }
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
    assert!(text.contains("colors:xterm-256color:truecolor"), "{text}");
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn foreground_returns_to_shell_after_command() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (session, output) = Session::spawn(Path::new("/bin/sh"), tmp.path())?;
    session.send(b"sleep 1\r".to_vec());
    smol::block_on(smol::future::race(
        async {
            let mut saw_sleep = false;
            while let Ok(event) = output.recv().await {
                match event {
                    Event::Foreground(Some(name)) if name == "sleep" => saw_sleep = true,
                    Event::Foreground(None) if saw_sleep => return Ok(()),
                    _ => (),
                }
            }
            anyhow::bail!("shell exited unexpectedly")
        },
        async {
            smol::Timer::after(Duration::from_secs(4)).await;
            anyhow::bail!("did not observe sleep and the return to the shell")
        },
    ))
}

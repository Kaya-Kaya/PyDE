use std::{io::ErrorKind, process::Stdio, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use gpui::{App, AppContext};
use gpui_component::input::Rope;
use lsp_types::Position;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use smol::{
    Timer, channel, future,
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};
use url::Url;

struct Request {
    method: &'static str,
    target_uri: Option<String>,
    text: Rope,
    params: Value,
    reply: channel::Sender<Result<Value>>,
}

#[derive(Clone)]
pub struct Ty {
    pub uri: String,
    requests: channel::Sender<Request>,
}

impl Ty {
    pub fn start(
        path: Option<&std::path::Path>,
        project: Option<&std::path::Path>,
        python: Option<std::path::PathBuf>,
        cx: &App,
    ) -> Result<Self> {
        let path = match path {
            Some(path) => path.to_owned(),
            None => project
                .map(|p| p.to_owned())
                .map_or_else(std::env::current_dir, Ok)?
                .join("untitled.py"),
        };
        let file = Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Invalid file path"))?;
        let root = match project {
            Some(dir) => Url::from_directory_path(dir)
                .map_err(|_| anyhow::anyhow!("Invalid project path"))?,
            None => file.join(".")?,
        };
        let uri = file.to_string();
        let (requests, receiver) = channel::unbounded::<Request>();
        let document = uri.clone();
        let worker = cx.background_spawn(async move {
            if let Err(err) = serve(root, document, receiver, python).await {
                eprintln!("ty: {err:#}");
            }
        });
        let mut worker = Some(worker);
        let shutdown = requests.downgrade();
        cx.on_app_quit(move |_| {
            if let Some(requests) = shutdown.upgrade() {
                requests.close();
            }
            worker.take().unwrap_or_else(|| gpui::Task::ready(()))
        })
        .detach();
        Ok(Self { uri, requests })
    }

    pub async fn request<T: DeserializeOwned>(
        &self,
        method: &'static str,
        text: Rope,
        position: impl Into<Option<Position>>,
    ) -> Result<T> {
        self.request_at(method, text, position.into(), None).await
    }

    // A parent class can itself inherit from a class imported in another file.
    // Query that file's symbols without replacing the open document's contents.
    pub(super) async fn request_at<T: DeserializeOwned>(
        &self,
        method: &'static str,
        text: Rope,
        position: Option<Position>,
        target_uri: Option<String>,
    ) -> Result<T> {
        let mut params = json!({});
        if let Some(position) = position {
            params["position"] = json!(position);
        }
        self.send_request(method, text, target_uri, params).await
    }

    pub(super) async fn send_request<T: DeserializeOwned>(
        &self,
        method: &'static str,
        text: Rope,
        target_uri: Option<String>,
        params: Value,
    ) -> Result<T> {
        let (reply, response) = channel::bounded(1);
        self.requests
            .try_send(Request {
                method,
                target_uri,
                text,
                params,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("ty unavailable"))?;
        Ok(serde_json::from_value(response.recv().await??)?)
    }
}

// Serialize requests with their document snapshots. A completion can be triggered
// before GPUI delivers the change event for the keystroke that requested it.
async fn serve(
    root: Url,
    uri: String,
    requests: channel::Receiver<Request>,
    python: Option<std::path::PathBuf>,
) -> Result<()> {
    let mut server = Server::spawn()?;
    server.initialize(&root, &uri, python).await?;
    let mut current = Rope::new();
    let mut version = 1;
    while let Ok(request) = requests.recv().await {
        if request.reply.is_closed() {
            continue;
        }
        if current != request.text {
            version += 1;
            current = request.text;
            server
                .notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": {"uri":uri, "version":version},
                        "contentChanges":[{"text":current.to_string()}]
                    }),
                )
                .await?;
        }
        let target = request.target_uri.as_deref().unwrap_or(&uri);
        let mut params = request.params;
        params["textDocument"] = json!({"uri":target});
        let response = server.call(request.method, params).await?;
        let _ = request.reply.try_send(response);
    }
    server.call("shutdown", Value::Null).await??;
    server.notify("exit", Value::Null).await?;
    server.child.status().await?;
    Ok(())
}

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Server {
    fn spawn() -> Result<Self> {
        let launch = |cmd: &mut Command| {
            cmd.arg("server")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
        };
        let mut child = match launch(&mut Command::new("ty")) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                launch(Command::new("uvx").arg("ty==1.5.0"))?
            }
            result => result?,
        };
        Ok(Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            id: 0,
        })
    }

    async fn initialize(
        &mut self,
        root: &Url,
        uri: &str,
        python: Option<std::path::PathBuf>,
    ) -> Result<()> {
        let mut configuration = json!({"analysis":{"return-type-inference":"always"}});
        if let Some(python) = python {
            configuration["environment"] = json!({"python":python});
        }
        // GPUI's RopeExt positions count Unicode scalar values.
        let init = self.call("initialize", json!({
            "processId":std::process::id(),
            "workspaceFolders":[{"uri":root.as_str(),"name":crate::APP_TITLE}],
            "initializationOptions":{
                "logLevel":"error",
                "configuration":configuration
            },
            "capabilities":{
                "general":{"positionEncodings":["utf-32"]},
                "textDocument":{
                    "codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}},
                    "diagnostic":{},"hover":{"contentFormat":["markdown","plaintext"]},
                    "completion":{"completionItem":{"documentationFormat":["markdown","plaintext"]}},
                    "signatureHelp":{"signatureInformation":{"documentationFormat":["plaintext","markdown"],"parameterInformation":{"labelOffsetSupport":true},"activeParameterSupport":true}}
                }
            }
        })).await??;
        ensure!(
            init["capabilities"]["positionEncoding"] == "utf-32",
            "{} requires ty to negotiate UTF-32 positions",
            crate::APP_TITLE
        );
        self.notify("initialized", json!({})).await?;
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument":{
                "uri":uri,"languageId":"python","version":1,"text":""
            }}),
        )
        .await
    }

    async fn send(&mut self, message: Value) -> Result<()> {
        let body = serde_json::to_vec(&message)?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.input.write_all(header.as_bytes()).await?;
        self.input.write_all(&body).await?;
        self.input.flush().await?;
        Ok(())
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }

    async fn read(&mut self) -> Result<Value> {
        let mut size = None;
        loop {
            let mut line = String::new();
            ensure!(self.output.read_line(&mut line).await? > 0, "ty stopped");
            if line.trim().is_empty() {
                break;
            }
            if let Some(length) = line.strip_prefix("Content-Length:") {
                size = Some(length.trim().parse::<usize>()?);
            }
        }
        let size = size.context("Missing LSP message length")?;
        ensure!(size <= 32 * 1024 * 1024, "Oversized LSP response");
        let mut body = vec![0; size];
        self.output.read_exact(&mut body).await?;
        Ok(serde_json::from_slice(&body)?)
    }

    // Transport failures end the session; a single rejected request does not.
    async fn call(&mut self, method: &str, params: Value) -> Result<Result<Value>> {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}))
            .await?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let mut message = future::race(self.read(), async {
                Timer::at(deadline).await;
                bail!("Timeout waiting for {method}")
            })
            .await?;
            if message.get("method").is_some() {
                if let Some(id) = message.get("id") {
                    self.send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported request"}})).await?;
                }
                continue;
            }
            ensure!(message["id"] == self.id, "Unexpected LSP response");
            if let Some(error) = message.get("error") {
                return Ok(Err(anyhow::anyhow!("{method}: {error}")));
            }
            return Ok(Ok(message["result"].take()));
        }
    }
}

#[cfg(test)]
mod tests;

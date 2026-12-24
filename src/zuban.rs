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
    text: Rope,
    position: Option<Position>,
    reply: channel::Sender<Result<Value>>,
}

#[derive(Clone)]
pub struct Zuban {
    pub uri: String,
    requests: channel::Sender<Request>,
}

impl Zuban {
    pub fn start(path: Option<&std::path::Path>, cx: &App) -> Result<Self> {
        let path = match path {
            Some(path) => path.to_owned(),
            None => std::env::current_dir()?.join("untitled.py"),
        };
        let file = Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Invalid file path"))?;
        let root = file.join(".")?;
        let uri = file.to_string();
        let (requests, receiver) = channel::unbounded::<Request>();
        let document = uri.clone();
        let worker = cx.background_spawn(async move {
            if let Err(err) = serve(root, document, receiver).await {
                eprintln!("Zuban: {err:#}");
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
        let (reply, response) = channel::bounded(1);
        self.requests
            .try_send(Request {
                method,
                text,
                position: position.into(),
                reply,
            })
            .map_err(|_| anyhow::anyhow!("Zuban unavailable"))?;
        Ok(serde_json::from_value(response.recv().await??)?)
    }
}

// Serialize requests with their document snapshots. A completion can be triggered
// before GPUI delivers the change event for the keystroke that requested it.
async fn serve(root: Url, uri: String, requests: channel::Receiver<Request>) -> Result<()> {
    let mut server = Server::spawn()?;
    server.initialize(&root, &uri).await?;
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
        let mut params = json!({"textDocument":{"uri":uri}});
        if let Some(position) = request.position {
            params["position"] = json!(position);
        }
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
        let mut child = match launch(&mut Command::new("zuban")) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                launch(Command::new("uvx").arg("zuban==0.11.2"))?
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

    async fn initialize(&mut self, root: &Url, uri: &str) -> Result<()> {
        // GPUI's RopeExt positions count Unicode scalar values.
        let init = self.call("initialize", json!({
            "processId":std::process::id(), "rootUri":root.as_str(),
            "capabilities":{
                "general":{"positionEncodings":["utf-32"]},
                "textDocument":{
                    "diagnostic":{},"hover":{"contentFormat":["markdown","plaintext"]},
                    "signatureHelp":{"signatureInformation":{"documentationFormat":["plaintext","markdown"],"parameterInformation":{"labelOffsetSupport":true}}}
                }
            }
        })).await??;
        ensure!(
            init["capabilities"]["positionEncoding"] == "utf-32",
            "Zuban requires UTF-32 support"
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
            ensure!(self.output.read_line(&mut line).await? > 0, "Zuban stopped");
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
mod tests {
    use super::*;
    use lsp_types::{CompletionResponse, GotoDefinitionResponse, Hover, SignatureHelp};

    #[test]
    #[ignore = "requires zuban or uvx"]
    fn python_session() -> Result<()> {
        smol::block_on(async {
            let root = Url::from_directory_path(std::env::current_dir()?).unwrap();
            let uri = root.join("untitled.py")?.to_string();
            let (requests, receiver) = channel::unbounded();
            let worker = smol::spawn(serve(root, uri.clone(), receiver));
            let client = Zuban { uri, requests };
            let text = Rope::from("def foo(a: int): pass\nfoo(1)\ns='😀'; pri");
            let report: crate::Report = client
                .request("textDocument/diagnostic", text.clone(), None)
                .await?;
            assert!(
                report
                    .items
                    .iter()
                    .any(|d| d.range.start == Position::new(2, 7))
            );
            let completions: CompletionResponse = client
                .request(
                    "textDocument/completion",
                    text.clone(),
                    Position::new(2, 10),
                )
                .await?;
            assert!(
                matches!(completions, CompletionResponse::Array(items) if items.iter().any(|item| item.label == "print"))
            );
            let help: SignatureHelp = client
                .request(
                    "textDocument/signatureHelp",
                    text.clone(),
                    Position::new(1, 4),
                )
                .await?;
            assert!(help.signatures[0].label.contains("a: int"));
            let call = Rope::from("range(1, 10, 2)");
            for (cursor, name) in [(6, "start"), (9, "stop"), (13, "step")] {
                let sig = crate::Signature::for_call(&client, call.clone(), cursor)
                    .await
                    .unwrap();
                assert!(sig.label.contains("step:"), "{}", sig.label);
                assert!(sig.label[sig.active.unwrap()].starts_with(name));
            }
            let single = crate::Signature::for_call(&client, Rope::from("range(10)"), 6)
                .await
                .unwrap();
            assert!(single.label.starts_with("(stop:"));
            assert!(single.documentation.is_some());
            let documented =
                Rope::from("def show(x):\n    \"\"\"Display a value.\"\"\"\n    print(x)\nshow(1)");
            let signature =
                crate::Signature::for_call(&client, documented.clone(), documented.len() - 1)
                    .await
                    .unwrap();
            assert_eq!(signature.documentation.as_deref(), Some("Display a value."));
            let print = client
                .documented_hover(Rope::from("print(1)"), 1)
                .await?
                .unwrap();
            assert!(crate::providers::hover_docs(&print).is_some());
            let _: Hover = client
                .request("textDocument/hover", text.clone(), Position::new(1, 1))
                .await?;
            let definition: GotoDefinitionResponse = client
                .request("textDocument/definition", text, Position::new(1, 1))
                .await?;
            assert!(
                matches!(definition, GotoDefinitionResponse::Array(items) if items[0].range.start == Position::new(0,4))
            );
            let fixed: crate::Report = client
                .request("textDocument/diagnostic", Rope::from("print(1)"), None)
                .await?;
            assert!(fixed.items.is_empty());
            let source =
                "import os\n\n\ndef example():\n    unused = 42\n    return missing_name\n";
            let report: crate::Report = client
                .request("textDocument/diagnostic", Rope::from(source), None)
                .await?;
            let lint = crate::ruff::check(None, source).await?;
            let items = crate::ruff::merge(report.items, lint);
            let codes: Vec<_> = items.iter().map(|d| (d.code.clone(), d.severity)).collect();
            use lsp_types::{DiagnosticSeverity as Severity, NumberOrString::String as Code};
            assert_eq!(
                codes,
                vec![
                    (Some(Code("F401".into())), Some(Severity::WARNING)),
                    (Some(Code("F841".into())), Some(Severity::WARNING)),
                    (Some(Code("name-defined".into())), Some(Severity::ERROR)),
                ]
            );
            drop(client);
            worker.await
        })
    }
}

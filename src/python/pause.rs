//! Separate debugger prompts from the program's output across arbitrary pipe reads.
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(crate) struct Pause {
    /// One-based Python line, absent for frames outside the open script.
    pub line: Option<usize>,
    #[serde(default)]
    pub stack: CallStack,
    pub variables: Variables,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct CallStack {
    pub frames: Vec<Frame>,
    pub selected: usize,
    pub exception: Option<Exception>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Frame {
    pub name: String,
    pub file: String,
    pub line: usize,
    pub script: bool,
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Exception {
    pub kind: String,
    pub message: String,
}

impl std::fmt::Display for Exception {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.kind)?;
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Variables {
    pub rows: Vec<Variable>,
    pub error: Option<String>,
    pub clipboard: Option<String>,
    pub edit_value: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Variable {
    pub name: String,
    pub type_name: String,
    pub value: String,
    pub depth: usize,
    pub group: bool,
    pub count: Option<usize>,
    pub expanded: Option<bool>,
    pub changed: bool,
    pub editable: bool,
    pub watch: bool,
    pub recursive: bool,
    pub error: bool,
}

const PREFIX: &[u8] = b"\x1ePYDE_PAUSED:";

#[derive(Default)]
pub(super) struct Decoder {
    pub pending: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, data: &[u8]) {
        self.pending.extend_from_slice(data);
    }

    pub fn next_event(&mut self) -> anyhow::Result<Option<(Vec<u8>, Option<Pause>)>> {
        if self.pending.is_empty() || PREFIX.starts_with(&self.pending) {
            return Ok(None);
        }
        if let Some(payload) = self.pending.strip_prefix(PREFIX) {
            let Some(end) = payload.iter().position(|&b| b == b'\n') else {
                anyhow::ensure!(
                    payload.len() < 16 * 1024 * 1024,
                    "Debugger snapshot too large"
                );
                return Ok(None);
            };
            let pause = serde_json::from_slice(&payload[..end])?;
            self.pending.drain(..PREFIX.len() + end + 1);
            return Ok(Some((Vec::new(), Some(pause))));
        }
        let end = self
            .pending
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, b)| **b == PREFIX[0])
            .map_or(self.pending.len(), |(i, _)| i);
        Ok(Some((self.pending.drain(..end).collect(), None)))
    }
}

#[test]
fn split_snapshot_keeps_debug_data_out_of_output() {
    let mut decoder = Decoder::default();
    decoder.push(b"before\x1ePYDE_");
    assert_eq!(decoder.next_event().unwrap().unwrap().0, b"before");
    assert!(decoder.next_event().unwrap().is_none());
    decoder.push(
        b"PAUSED:{\"line\":3,\"variables\":{\"rows\":[{\"name\":\"x\",\"type_name\":\"str\",",
    );
    assert!(decoder.next_event().unwrap().is_none());
    decoder.push(b"\"value\":\"hello\"}]}}\nafter");
    let (output, pause) = decoder.next_event().unwrap().unwrap();
    assert!(output.is_empty());
    let pause = pause.unwrap();
    assert_eq!(pause.line, Some(3));
    assert_eq!(pause.variables.rows[0].value, "hello");
    assert_eq!(decoder.next_event().unwrap().unwrap().0, b"after");
}

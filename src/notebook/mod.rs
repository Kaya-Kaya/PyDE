//! Keep the original nbformat objects, including attachments and unfamiliar MIME bundles.
pub(crate) mod kernel;
pub(crate) mod math;
use serde_json::{Value, json};

pub(crate) fn multiline(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => parts.iter().map(Value::as_str).collect(),
        _ => None,
    }
}

pub(crate) struct Format(Value);

impl Format {
    pub fn parse(source: &str) -> Option<(Self, Vec<Value>)> {
        let mut data: Value = serde_json::from_str(source).ok()?;
        if data["nbformat"] != 4 {
            return None;
        }
        let cells = data.get_mut("cells")?.as_array_mut()?;
        for cell in cells.iter() {
            cell["cell_type"].as_str()?;
            multiline(&cell["source"])?;
            if cell["cell_type"] == "code" && !cell["outputs"].is_array() {
                return None;
            }
        }
        let cells = std::mem::take(cells);
        Some((Self(data), cells))
    }

    pub fn cell(&self, kind: &str) -> Value {
        let mut cell = json!({"cell_type":kind,"source":[],"metadata":{}});
        if self.0["nbformat_minor"].as_u64().unwrap_or(0) >= 5 {
            cell["id"] = json!(uuid::Uuid::new_v4());
        }
        if kind == "code" {
            cell["execution_count"] = Value::Null;
            cell["outputs"] = json!([]);
        }
        cell
    }

    pub fn encode(&self, cells: impl Iterator<Item = Value>) -> String {
        let mut data = self.0.clone();
        data["cells"] = Value::Array(cells.collect());
        format!("{data:#}\n")
    }
}

pub(crate) fn with_source(cell: &Value, source: &str) -> Value {
    let mut next = cell.clone();
    if multiline(&cell["source"]).as_deref() != Some(source) {
        next["source"] = if cell["source"].is_array() {
            Value::Array(source.split_inclusive('\n').map(Value::from).collect())
        } else {
            Value::from(source)
        };
    }
    next
}

#[test]
fn round_trip_preserves_notebook_extensions() {
    let original = json!({"nbformat":4,"nbformat_minor":5,"metadata":{"custom":[1,2]},"cells":[
        {"cell_type":"markdown","id":"a","source":["# ","Notes"],"metadata":{},"attachments":{"x":{"image/png":"abc"}}},
        {"cell_type":"code","id":"b","metadata":{"tags":["hide"]},"source":"42","execution_count":2,
         "outputs":[{"output_type":"display_data","metadata":{},"data":{"application/x-test":{"x":true}}}]}
    ]});
    let (format, cells) = Format::parse(&original.to_string()).unwrap();
    let mut expected = original.clone();
    expected["cells"][1]["source"] = json!("π = 42");
    let result = format.encode(
        [
            with_source(&cells[0], "# Notes"),
            with_source(&cells[1], "π = 42"),
        ]
        .into_iter(),
    );
    assert_eq!(serde_json::from_str::<Value>(&result).unwrap(), expected);
    assert!(Format::parse("{\"nbformat\":4,\"cells\":[null]}").is_none());
}

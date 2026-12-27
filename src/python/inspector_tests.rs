use super::{DebugCommand, DebugSession, Pause, run};
use smol::{Timer, channel, future};
use std::time::Duration;

fn inspect(source: &str, line: usize, mut respond: impl FnMut(Pause) -> DebugCommand) -> String {
    let (tx, commands) = channel::bounded(1);
    let session = DebugSession {
        commands,
        breakpoints: vec![line],
    };
    let mut output = String::new();
    let task = run(
        source,
        channel::bounded(1).1,
        Some(session),
        |text, pause| {
            output = text;
            if let Some(pause) = pause {
                tx.try_send(respond(pause)).unwrap();
            }
        },
    );
    let status = smol::block_on(future::or(task, async {
        Timer::after(Duration::from_secs(5)).await;
        anyhow::bail!("Debugger stalled")
    }))
    .unwrap();
    assert!(status.starts_with("Ran in "), "{status}: {output}");
    output
}

#[test]
fn uncaught_error_keeps_traceback_frames_and_watches_until_continue() {
    let source = "def divide(x):\n    return 12 / x\ndef caller(x):\n    return divide(x - 3)\nprint('before')\ncaller(3)";
    let (tx, commands) = channel::bounded(1);
    let mut output = String::new();
    let mut step = 0;
    let task = run(
        source,
        channel::bounded(1).1,
        Some(DebugSession {
            commands,
            breakpoints: vec![],
        }),
        |text, pause| {
            output = text;
            let Some(pause) = pause else { return };
            step += 1;
            assert_eq!(output, "before\n");
            assert_eq!(
                pause.stack.exception.unwrap().to_string(),
                "ZeroDivisionError: division by zero"
            );
            let frames: Vec<_> = pause
                .stack
                .frames
                .iter()
                .map(|frame| (frame.name.as_str(), frame.line))
                .collect();
            assert_eq!(frames, [("divide", 2), ("caller", 4), ("<module>", 6)]);
            let value = |name| {
                pause
                    .variables
                    .rows
                    .iter()
                    .find(|v| v.name == name)
                    .unwrap()
                    .value
                    .as_str()
            };
            let command = match step {
                1 => {
                    assert_eq!(pause.line, Some(2));
                    assert_eq!(value("x"), "0");
                    DebugCommand::Watch {
                        expression: "x + 1".into(),
                    }
                }
                2 => {
                    assert_eq!(value("x + 1"), "1");
                    DebugCommand::SelectFrame { index: 1 }
                }
                3 => {
                    assert_eq!(pause.line, Some(4));
                    assert_eq!(pause.stack.selected, 1);
                    assert_eq!(value("x"), "3");
                    assert_eq!(value("x + 1"), "4");
                    DebugCommand::resume("continue", vec![])
                }
                _ => panic!("duplicate exception stop"),
            };
            tx.try_send(command).unwrap();
        },
    );
    let status = smol::block_on(task).unwrap();
    assert_eq!(step, 3);
    assert!(!status.starts_with("Ran in"));
    assert!(output.starts_with("before\nTraceback"), "{output}");
    assert!(output.ends_with("ZeroDivisionError: division by zero\n"));
    assert!(!output.contains("bdb.py"));
}

#[test]
fn caller_inspection_does_not_redirect_next_or_pause_on_handled_error() {
    let source = "def inner():\n    try:\n        1/0\n    except ZeroDivisionError:\n        print('handled')\ninner()";
    let mut step = 0;
    let output = inspect(source, 3, |pause| {
        step += 1;
        assert!(pause.stack.exception.is_none());
        assert_eq!(pause.stack.frames.len(), 2);
        match step {
            1 => DebugCommand::SelectFrame { index: 1 },
            2 => {
                assert_eq!(pause.line, Some(6));
                DebugCommand::resume("next", vec![])
            }
            3 => {
                assert_eq!(pause.line, Some(4));
                assert_eq!(pause.stack.selected, 0);
                DebugCommand::resume("continue", vec![])
            }
            _ => panic!("unexpected stop"),
        }
    });
    assert_eq!(step, 3);
    assert_eq!(output, "handled\n");
}

#[test]
fn native_previews_survive_recursive_and_broken_reprs() {
    let source = r#"from math import pi
class Broken:
    def __repr__(self): raise ValueError('bad repr')
class Recursive:
    def __repr__(self): return repr(self)
values = [pi, True, None, 2+3j]
broken = Broken()
recursive = Recursive()
print('done')"#;
    let mut checked = false;
    let output = inspect(source, 9, |pause| {
        let rows = pause.variables.rows;
        let value = |name| rows.iter().find(|v| v.name == name).unwrap().value.as_str();
        assert_eq!(value("pi"), "3.141592653589793");
        assert_eq!(value("values"), "[3.141592653589793, True, None, (2+3j)]");
        assert!(value("broken").starts_with("<__main__.Broken object at "));
        assert!(value("recursive").starts_with("<__main__.Recursive object at "));
        checked = true;
        DebugCommand::resume("continue", vec![])
    });
    assert!(checked);
    assert_eq!(output, "done\n");
}

#[test]
fn custom_repr_is_shared_until_evaluation_edit_or_resume() {
    let source = r#"class Counter:
    calls = 0
    def __repr__(self):
        self.calls += 1
        return f'preview {self.calls}: ' + 'x' * 300
obj = Counter()
alias = obj
items = [obj]
x = 0
x += 1
print(obj.calls)"#;
    let mut step = 0;
    let output = inspect(source, 10, |pause| {
        let vars = pause.variables;
        let rows = vars.rows;
        let index = |name| rows.iter().position(|v| v.name == name).unwrap();
        step += 1;
        let calls = match step {
            1..=3 => 1,
            4 => 2,
            5 => 3,
            6 => 4,
            _ => panic!("unexpected pause"),
        };
        let preview = &rows[index("obj")].value;
        assert!(
            preview.starts_with(&format!("preview {calls}: ")),
            "{preview}"
        );
        assert_eq!(preview.len(), 240);
        assert_eq!(*preview, rows[index("alias")].value);
        assert!(rows[index("items")].value.contains(preview));
        match step {
            1 => DebugCommand::Toggle {
                row: index("items"),
            },
            2 => {
                assert_eq!(*preview, rows[index("[0]")].value);
                DebugCommand::Copy {
                    row: index("alias"),
                }
            }
            3 => {
                assert_eq!(
                    vars.clipboard.unwrap(),
                    format!("preview 1: {}", "x".repeat(300))
                );
                DebugCommand::Watch {
                    expression: "obj".into(),
                }
            }
            4 => DebugCommand::Edit {
                row: index("x"),
                expression: "2".into(),
            },
            5 => DebugCommand::resume("next", vec![]),
            _ => DebugCommand::resume("continue", vec![]),
        }
    });
    assert_eq!(step, 6);
    assert_eq!(output, "4\n");
}

#[test]
fn captured_receiver_and_lazy_nested_values() {
    let source = "class Base:\n    kind = 'base'\nclass Item(Base):\n    def show(self):\n        self._items = [{'loop': self}]\n        def inner():\n            return len(self._items)\n        return inner()\nprint(Item().show())";
    let mut step = 0;
    let output = inspect(source, 7, |pause| {
        assert_eq!(pause.line, Some(7));
        let rows = pause.variables.rows;
        let index = |name| {
            rows.iter()
                .position(|v| v.name == name)
                .unwrap_or_else(|| panic!("missing {name} in {rows:?}"))
        };
        step += 1;
        match step {
            1 => {
                assert_eq!(rows[index("Enclosing") + 1].name, "self");
                assert_eq!(rows[index("self")].expanded, Some(true));
                assert_eq!(rows[index("Non-public")].expanded, Some(false));
                assert!(!rows.iter().any(|v| v.name == "_items"));
                assert_eq!(rows[index("Methods")].expanded, Some(false));
                DebugCommand::Toggle {
                    row: index("Non-public"),
                }
            }
            2 => {
                assert!(!rows.iter().any(|v| v.name == "len" || v.name == "[0]"));
                DebugCommand::Toggle {
                    row: index("_items"),
                }
            }
            3 => DebugCommand::Toggle { row: index("[0]") },
            4 => {
                assert!(rows[index("['loop']")].value.contains("circular"));
                DebugCommand::Toggle {
                    row: index("Class attributes"),
                }
            }
            5 => {
                assert_eq!(rows[index("kind")].value, "'base'");
                assert!(!rows.iter().any(|row| row.name == "Builtins"));
                DebugCommand::resume("continue", vec![])
            }
            _ => panic!("unexpected stop"),
        }
    });
    assert_eq!(output, "1\n");
    assert_eq!(step, 5);
}

#[test]
fn enclosing_includes_uncaptured_names_but_not_unrelated_callers() {
    let source = "def call(f):\n    unrelated = 1\n    f()\ndef outer():\n    b = 10\n    def inner():\n        c = 2\n        pass\n    call(inner)\nouter()";
    let mut stopped = false;
    inspect(source, 8, |pause| {
        stopped = true;
        let rows = pause.variables.rows;
        let enclosing = rows.iter().position(|row| row.name == "Enclosing").unwrap();
        let b = &rows[enclosing + 1];
        assert_eq!((b.name.as_str(), b.value.as_str()), ("b", "10"));
        assert!(!b.editable);
        assert!(!rows.iter().any(|row| row.name == "unrelated"));
        DebugCommand::resume("continue", vec![])
    });
    assert!(stopped);
}

#[test]
fn editing_uses_the_full_value_instead_of_the_short_preview() {
    let mut requests = 0;
    let output = inspect("items = list(range(12))\nprint(items)", 2, |pause| {
        let vars = pause.variables;
        let row = vars.rows.iter().position(|v| v.name == "items").unwrap();
        requests += 1;
        match requests {
            1 => {
                assert!(vars.rows[row].value.contains("..."));
                DebugCommand::BeginEdit { row }
            }
            2 => {
                assert!(vars.clipboard.is_none());
                let value = vars.edit_value.unwrap();
                assert_eq!(value, "[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]");
                DebugCommand::Edit {
                    row,
                    expression: format!("{value}[-2:]"),
                }
            }
            3 => DebugCommand::resume("continue", vec![]),
            _ => panic!("unexpected stop"),
        }
    });
    assert_eq!(output, "[10, 11]\n");
}

#[test]
fn manual_edits_set_the_next_baseline_without_highlighting() {
    let source = "g = 1\ndef run(x):\n    global g\n    x += 1\n    g += x\n    print(g)\nrun(2)";
    let mut step = 0;
    let output = inspect(source, 4, |pause| {
        let rows = pause.variables.rows;
        let index = |name| rows.iter().position(|v| v.name == name).unwrap();
        let g = &rows[index("g")];
        step += 1;
        match step {
            1 => DebugCommand::resume("next", vec![]),
            2 => {
                assert!(rows[index("x")].changed);
                DebugCommand::Edit {
                    row: index("g"),
                    expression: "10".into(),
                }
            }
            3 | 4 => {
                assert_eq!(g.value, "10");
                assert!(!g.changed);
                DebugCommand::SelectFrame { index: 4 - step }
            }
            5 => {
                assert!(rows[index("x")].changed);
                assert!(!g.changed);
                DebugCommand::resume("next", vec![])
            }
            6 => {
                assert_eq!(g.value, "13");
                assert!(g.changed);
                assert!(!rows[index("x")].changed);
                DebugCommand::Edit {
                    row: index("x"),
                    expression: "7".into(),
                }
            }
            7 => {
                assert_eq!(rows[index("x")].value, "7");
                assert!(!rows[index("x")].changed);
                assert!(g.changed);
                DebugCommand::resume("continue", vec![])
            }
            _ => panic!("unexpected stop"),
        }
    });
    assert_eq!(step, 7);
    assert_eq!(output, "13\n");
}

#[test]
fn edit_watch_and_copy_without_advancing_the_frame() {
    let source = "class C:\n    @classmethod\n    def run(cls, x):\n        x += 1\n        return x\nprint(C.run(2))";
    let mut step = 0;
    let output = inspect(source, 4, |pause| {
        let vars = pause.variables;
        let rows = vars.rows;
        let index = |name| rows.iter().position(|v| v.name == name).unwrap();
        step += 1;
        assert_eq!(pause.line, Some(if step <= 5 { 4 } else { 5 }));
        match step {
            1 => {
                assert_eq!(rows[index("Locals") + 1].name, "cls");
                assert_eq!(rows[index("cls")].expanded, Some(false));
                DebugCommand::Watch {
                    expression: "x * 2".into(),
                }
            }
            2 => {
                assert_eq!(rows[index("x * 2")].value, "4");
                DebugCommand::Edit {
                    row: index("x"),
                    expression: "unknown_name".into(),
                }
            }
            3 => {
                assert!(vars.error.unwrap().contains("NameError"));
                DebugCommand::Edit {
                    row: index("x"),
                    expression: "40 + 1".into(),
                }
            }
            4 => {
                assert_eq!(rows[index("x * 2")].value, "82");
                DebugCommand::Copy { row: index("x") }
            }
            5 => {
                assert_eq!(vars.clipboard.as_deref(), Some("41"));
                DebugCommand::resume("next", vec![])
            }
            6 => {
                assert!(rows[index("x")].changed);
                assert_eq!(rows[index("x * 2")].value, "84");
                DebugCommand::RemoveWatch {
                    row: index("x * 2"),
                }
            }
            7 => {
                assert!(!rows.iter().any(|row| row.watch));
                DebugCommand::resume("continue", vec![])
            }
            _ => panic!("unexpected stop"),
        }
    });
    assert_eq!(output, "42\n");
    assert_eq!(step, 7);
}

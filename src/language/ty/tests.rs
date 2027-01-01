use super::*;
use crate::language::{Signature, diagnostics::Report, hover::hover_docs, ruff};
use lsp_types::{CompletionResponse, GotoDefinitionResponse, Hover, SignatureHelp};

#[test]
#[ignore = "requires ty or uvx"]
fn call_completions() -> Result<()> {
    smol::block_on(async {
        let root = Url::from_directory_path(std::env::current_dir()?).unwrap();
        let uri = root.join("calls.py")?.to_string();
        let (requests, receiver) = channel::unbounded();
        let worker = smol::spawn(serve(root, uri.clone(), receiver, None));
        let client = Ty { uri, requests };
        for (source, name, expected) in [
            (
                "def foo(a: int, /, b, c=2, *, d, e=3): pass\nfo",
                "foo",
                "(a, b, d=d)",
            ),
            (
                "class C:\n    def foo(self, a: int, b, *, d): pass\nC().fo",
                "foo",
                "(a, b, d=d)",
            ),
            ("'abc'.rep", "replace", "(old, new)"),
            ("pri", "print", "()"),
            ("from os.path import join\njoi", "join", "(a)"),
        ] {
            use gpui_component::RopeExt;
            let text = Rope::from(source);
            let CompletionResponse::List(list) = client
                .request(
                    "textDocument/completion",
                    text.clone(),
                    text.offset_to_position(text.len()),
                )
                .await?
            else {
                panic!()
            };
            let item = list.items.iter().find(|i| i.label == name).unwrap();
            let detail = item.detail.as_deref().unwrap();
            let args = crate::language::call_arguments(detail);
            assert_eq!(
                args.as_ref().map_or("()", |s| s.text.as_str()),
                expected,
                "{detail}"
            );
        }
        drop(client);
        worker.await
    })
}

#[test]
#[ignore = "requires ty and Ruff or uvx"]
fn notebook_cells_share_python_scope_and_localize_edits() -> Result<()> {
    use crate::language::notebook::Snapshot;
    use gpui_component::RopeExt;
    smol::block_on(async {
        let dir = tempfile::tempdir()?;
        let root = Url::from_directory_path(dir.path().canonicalize()?).unwrap();
        let uri = root.join("analysis.ipynb.py")?.to_string();
        let (requests, receiver) = channel::unbounded();
        let worker = smol::spawn(serve(root, uri.clone(), receiver, None));
        let client = Ty { uri, requests };
        let first = Rope::from(
            "%matplotlib inline\nimport math\n\n\ndef greet(name: str) -> str:\n    return 'π' + name\n",
        );
        let second = Rope::from("import os\n\nprint(math.pi)\nname = greet(42)\nname");
        let notebook = Snapshot::new([(0, first), (2, second)]);
        let (items, status, fixes) = notebook.diagnostics(&client, None).await;
        assert!(status.message.is_empty(), "{}", status.message);
        let local: Vec<_> = items
            .iter()
            .map(|item| {
                let (cell, pos) = notebook.locate(item.range.start).unwrap();
                (cell.index, pos.line, pos.character)
            })
            .collect();
        assert!(local.contains(&(2, 3, 13)), "{items:?}");
        assert!(local.contains(&(2, 0, 7)), "{items:?}");
        assert!(
            !local
                .iter()
                .any(|&(i, row, _)| i == 0 || row == 2 || row == 4),
            "{items:?}"
        );
        assert!(
            fixes
                .into_iter()
                .filter_map(|f| notebook.local_fix(f))
                .any(|(cell, fix)| cell == 2
                    && fix.title.contains("F401")
                    && fix.edits[0].range.start == Position::default())
        );
        let call = notebook.text.to_string().find("greet(42)").unwrap();
        let definition: GotoDefinitionResponse = client
            .request(
                "textDocument/definition",
                notebook.text.clone(),
                notebook.text.offset_to_position(call),
            )
            .await?;
        let GotoDefinitionResponse::Array(locations) = definition else {
            panic!("{definition:?}")
        };
        let (span, pos) = notebook.locate(locations[0].range.start).unwrap();
        assert_eq!((span.index, pos), (0, Position::new(4, 4)));
        let signature = Signature::for_call(&client, notebook.text.clone(), call + 6)
            .await
            .unwrap();
        assert!(signature.label.contains("name: str"));
        drop(client);
        worker.await
    })
}

#[test]
#[ignore = "requires Python 3 with venv and ty or uvx"]
fn selected_interpreter_supplies_run_and_ty_imports() -> Result<()> {
    use crate::project::{Options, Setup};
    let dir = tempfile::tempdir()?;
    let output = std::process::Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()?;
    let (project, entry) = Options {
        name: "plain".into(),
        location: dir.path().into(),
        git: false,
        setup: Setup::Python {
            interpreter: String::from_utf8(output.stdout)?.trim().into(),
            venv: true,
            pin: true,
            exact: false,
        },
    }
    .create()?;
    let profiles = crate::project::runs::Profiles::load(&project.root)?;
    let launch = profiles.current().unwrap().launch(&project.root, true)?;
    assert_eq!(entry.path, Some(project.root.join("src/main.py")));
    assert_eq!(launch.script, entry.path);
    assert!(!project.root.join(".venv").exists());
    let project = smol::block_on(crate::project::environment::prepare(&project))?;
    let python = project.interpreter().unwrap();
    let output = std::process::Command::new(&python)
        .args([
            "-c",
            "import sysconfig; print(sysconfig.get_path('purelib'))",
        ])
        .output()?;
    let site = std::path::PathBuf::from(String::from_utf8(output.stdout)?.trim());
    ensure!(site.starts_with(&project.root));
    std::fs::write(site.join("pyde_environment_test.py"), "value = 42\n")?;
    let source = "from pyde_environment_test import value\nprint(value)";
    smol::block_on(async {
        let mut captured = String::new();
        crate::python::run_in(
            Some(&project),
            source,
            smol::channel::bounded(1).1,
            None,
            |out, _| captured = out,
        )
        .await?;
        assert_eq!(captured.trim(), "42");
        // Use a different root so ty cannot auto-discover the project's .venv.
        let root = Url::from_directory_path(dir.path().canonicalize()?).unwrap();
        let uri = root.join("probe.py")?.to_string();
        let (requests, receiver) = channel::unbounded();
        let worker = smol::spawn(serve(root, uri.clone(), receiver, Some(python)));
        let client = Ty { uri, requests };
        let report: Report = client
            .request("textDocument/diagnostic", Rope::from(source), None)
            .await?;
        assert!(report.items.is_empty(), "{:?}", report.items);
        drop(client);
        worker.await
    })
}

#[test]
#[ignore = "requires ty or uvx"]
fn override_from_imported_and_unsaved_bases() -> Result<()> {
    smol::block_on(async {
        let project = tempfile::tempdir()?;
        let root = Url::from_directory_path(project.path().canonicalize()?).unwrap();
        std::fs::write(
            project.path().join("animals.py"),
            "class Animal:\n    def speak(self, volume: int = 10) -> str: return 'hi'\n",
        )?;
        std::fs::write(
            project.path().join("pets.py"),
            "from animals import Animal\nclass Pet(Animal):\n    def play(self): pass\n",
        )?;
        let uri = root.join("child.py")?.to_string();
        let (requests, receiver) = channel::unbounded();
        let worker = smol::spawn(serve(root, uri.clone(), receiver, None));
        let client = Ty { uri, requests };
        let source = "from pets import Pet as Parent\nclass Local:\n    def walk(self): pass\nclass Dog(Parent, Local):\n    def ";
        let items = crate::language::completions::method_items(
            &Rope::from(source),
            source.len(),
            "    def ",
            Some(&client),
            None,
        )
        .await
        .unwrap();
        let names: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        for expected in ["walk", "play", "speak"] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
        let item = items.iter().find(|item| item.label == "speak").unwrap();
        let Some(lsp_types::CompletionTextEdit::Edit(edit)) = &item.text_edit else {
            panic!()
        };
        assert_eq!(
            edit.new_text,
            "def speak(self, volume: int = 10) -> str:\n        return super().speak(volume)"
        );
        drop(client);
        worker.await
    })
}

#[test]
#[ignore = "requires ty and Ruff or uvx"]
fn python_session() -> Result<()> {
    smol::block_on(async {
        let root = Url::from_directory_path(std::env::current_dir()?).unwrap();
        let uri = root.join("untitled.py")?.to_string();
        let (requests, receiver) = channel::unbounded();
        let worker = smol::spawn(serve(root, uri.clone(), receiver, None));
        let client = Ty { uri, requests };
        let text = Rope::from("def foo(a: int): pass\nfoo(1)\ns='😀'; pri");
        let report: Report = client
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
            matches!(completions, CompletionResponse::List(list) if list.items.iter().any(|item| item.label == "print"))
        );
        let help: SignatureHelp = client
            .request(
                "textDocument/signatureHelp",
                text.clone(),
                Position::new(1, 4),
            )
            .await?;
        assert!(help.signatures[0].label.contains("a: int"));
        let private = Rope::from("def _greet(): pass\n__green = 1\ngreen = 2\ngre");
        let CompletionResponse::List(mut names) = client
            .request("textDocument/completion", private, Position::new(3, 3))
            .await?
        else {
            panic!()
        };
        let range = lsp_types::Range::new(Position::new(3, 0), Position::new(3, 3));
        crate::language::completions::filter_names(&mut names.items, "gre", range);
        for label in ["_greet", "__green"] {
            let item = names
                .items
                .iter()
                .find(|item| item.label == label)
                .unwrap_or_else(|| panic!("missing {label}: {:?}", names.items));
            assert_eq!(
                item.text_edit,
                Some(lsp_types::CompletionTextEdit::Edit(
                    lsp_types::TextEdit::new(range, label.into())
                ))
            );
        }
        assert_eq!(names.items[0].label, "green");
        let call = Rope::from("range(1, 10, 2)");
        for (cursor, name) in [(6, "start"), (9, "stop"), (13, "step")] {
            let sig = Signature::for_call(&client, call.clone(), cursor)
                .await
                .unwrap();
            assert!(sig.label.contains("step:"), "{}", sig.label);
            assert!(sig.label[sig.active.unwrap()].starts_with(name));
        }
        let single = Signature::for_call(&client, Rope::from("range(10)"), 6)
            .await
            .unwrap();
        assert!(single.label.starts_with("(stop:"));
        assert!(single.documentation.is_some());
        let documented =
            Rope::from("def show(x):\n    \"\"\"Display a value.\"\"\"\n    print(x)\nshow(1)");
        let signature = Signature::for_call(&client, documented.clone(), documented.len() - 1)
            .await
            .unwrap();
        assert_eq!(signature.documentation.as_deref(), Some("Display a value."));
        let print = client
            .documented_hover(Rope::from("print(1)"), 1)
            .await?
            .unwrap();
        assert!(hover_docs(&print).is_some());
        let fallback = client
            .completion_docs(Rope::from("pri"), 3, "print".into())
            .await;
        assert!(
            fallback.is_some(),
            "print should have completion documentation"
        );
        let random = client
            .documented_hover(Rope::from("import random"), 9)
            .await?
            .unwrap();
        assert!(hover_docs(&random).unwrap().contains("**bytes**"));
        let inferred = Rope::from("def greet(): return 'hello'\ngreet().");
        let members: CompletionResponse = client
            .request("textDocument/completion", inferred, Position::new(1, 8))
            .await?;
        assert!(
            matches!(members, CompletionResponse::List(list) if list.items.iter().any(|item| item.label == "upper"))
        );
        let unicode = Rope::from("def show(𐐀: str, count: int): pass\nshow('a', 2)");
        let sig = Signature::for_call(&client, unicode.clone(), unicode.len() - 1)
            .await
            .unwrap();
        assert_eq!(&sig.label[sig.active.unwrap()], "count: int");
        let _: Hover = client
            .request("textDocument/hover", text.clone(), Position::new(1, 1))
            .await?;
        let definition: GotoDefinitionResponse = client
            .request("textDocument/definition", text, Position::new(1, 1))
            .await?;
        assert!(
            matches!(definition, GotoDefinitionResponse::Array(items) if items[0].range.start == Position::new(0,4))
        );
        let fixed: Report = client
            .request("textDocument/diagnostic", Rope::from("print(1)"), None)
            .await?;
        assert!(fixed.items.is_empty());
        let source = "import os\n\n\ndef example():\n    unused = 42\n    return missing_name\n";
        let report: Report = client
            .request("textDocument/diagnostic", Rope::from(source), None)
            .await?;
        let (lint, fixes) = ruff::check(None, source).await?;
        assert!(
            fixes
                .iter()
                .any(|f| f.preferred && f.title.contains("F401") && f.edits[0].new_text.is_empty())
        );
        let ty_fixes =
            crate::language::actions::ty_fixes(&client, &Rope::from(source), &report.items).await?;
        assert!(
            ty_fixes.iter().any(|f| f.range.start.line == 5
                && f.edits[0]
                    .new_text
                    .contains("ty: ignore[unresolved-reference]")),
            "{ty_fixes:?}"
        );
        let items = ruff::merge(report.items, lint);
        let (_, actions) = ruff::check(None, "import sys\nimport os\nprint('😀 # noqa: E501', missing)\nprint(other)  # noqa: E501\n").await?;
        assert!(actions.iter().any(|f| f.title.contains("Organize imports")
            && f.edits[0].new_text.starts_with("import os\nimport sys")));
        let ignores: Vec<_> = actions
            .iter()
            .filter(|f| f.title == "Ignore F821")
            .map(|f| &f.edits[0])
            .collect();
        assert_eq!(ignores.len(), 2);
        assert_eq!(ignores[0].new_text, "  # noqa: F821");
        assert_eq!(
            ignores[0].range.start.character,
            "print('😀 # noqa: E501', missing)".chars().count() as u32
        );
        assert_eq!(ignores[1].new_text, " F821,");
        let codes: Vec<_> = items.iter().map(|d| (d.code.clone(), d.severity)).collect();
        use lsp_types::{DiagnosticSeverity as Severity, NumberOrString::String as Code};
        assert_eq!(
            codes,
            vec![
                (Some(Code("F401".into())), Some(Severity::WARNING)),
                (None, Some(Severity::HINT)),
                (Some(Code("F841".into())), Some(Severity::WARNING)),
                (
                    Some(Code("unresolved-reference".into())),
                    Some(Severity::ERROR)
                ),
            ]
        );
        drop(client);
        worker.await
    })
}

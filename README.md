# Pyde

Open a UTF-8 Python file with `cargo run -- path/to/script.py` or `pyde path/to/script.py`.
Run `cargo run` without a path to start with an untitled buffer.

Press **Cmd+S** or **Ctrl+S** to save. For an untitled buffer, choose a location
in the save dialog. **● Unsaved** appears beside the filename until you save
or undo back to the saved text.

Pyde starts `zuban server` from
`PATH`, falling back to `uvx zuban==0.11.2 server` (which can download Zuban
on first use). To install the server directly, run `uv tool install zuban`.
If the server is unavailable, the editor still works and shows its status below.

Pyde also runs `ruff check` on the unsaved buffer after a short typing pause.
It uses `ruff` on `PATH` or `uvx ruff==0.17.8` (downloaded on first use).
Ruff checks for unused imports and locals, shadowed built-ins, suspicious code,
and long lines. It uses the file path for configuration and applies no fixes.
The Problems panel shows severity, location, and message.

Tree-sitter highlights Python syntax as you type, even when Zuban is offline.
Zuban uses the file's directory as its project root. Untitled buffers use a
virtual `untitled.py` in the working directory until their first save.

Drag the vertical divider to resize the editor and sidebar. When Problems is
visible, drag the horizontal divider to adjust its height below Output.

Click **▶** at the top right to execute the current buffer with `python3`
in the working directory. Output and tracebacks appear in the right pane.
Click **■** to stop. Output is capped at 256 KiB per run.
During a run, type directly after the prompt in Output and press **Enter** to
send a line to Python. Press **Enter** without typing to send a blank line.
Click **EOF** in the Output header to close stdin for the current run, for example to finish
`sys.stdin.read()`. Input is also available while debugging between pauses.

Click left of a line number to toggle a red breakpoint. Click **🐞** to run
to the first breakpoint reached, or pause at the first executable line if
none are set. **▶** ignores breakpoints. Changes to breakpoints while paused
apply when you resume. The output pane shows the paused line.
**Step** enters a function call, **Next** steps over it,
**Locals** shows local variables, and **Continue** resumes execution.

- Press **Cmd+/** or **Ctrl+/** to toggle comments on the current line or selected lines.
- Press **Option+↑/↓** (**Alt+↑/↓**) to move the current line or selected lines up or down.
- Type `(` after a method name to insert `self` automatically. Class methods,
  `__new__`, `__init_subclass__`, and `__class_getitem__` get `cls` instead.
  Static methods and standalone or nested functions get no implicit parameter.
- Type a name or `.` to see suggestions, or press **Ctrl+Space**. Use the arrow
  keys and **Tab** to accept. **Esc** dismisses the menu. Tab otherwise indents.
- Inside a class, type `def ` and start a dunder name, such as `def __eq`.
  Accept with **Tab** or **Enter** to insert an annotated method and select
  `pass` for replacement. **Tab** advances through snippet stops, **Shift+Tab**
  goes back and **Esc** ends the snippet. Already defined methods are omitted.
- Type `def ` and a parent method's name in a subclass to see **Override**
  suggestions. **Tab** inserts its signature and selects the generated body.
  Pyde uses the current buffer for local classes and Zuban to locate imported
  Python sources and stubs. Check copied annotations and defaults for names
  that need importing in the subclass module.
- Red squiggles mark errors and yellow squiggles mark warnings. Click a message
  in **Problems** below Output to jump to its location. Hover over a symbol for
  type information.
- Inside a call, the signature and active argument appear beside the cursor.
  Press **Esc** to dismiss the popup.
- Press **F12** on a symbol to jump to its definition in the current buffer.

### Python snippets

Type a trigger and choose the **Snippet** entry with **Tab** or **Enter**.
For example, `forr` expands to a loop over `range(n)`. Type over the selected
`i`, press **Tab** to edit `n`, then **Tab** again to replace `pass`.
**Shift+Tab** goes back. **Esc** exits the snippet. Repeated placeholders, such
as a property name in its getter and setter, change together.

| Context | Triggers |
| --- | --- |
| Conditions and loops | `if`, `ifelse`, `ifmain`, `for`, `forr`, `fore`, `while` |
| Exceptions and control flow | `try`, `tryf`, `with`, `match` |
| Definitions | `def`, `adef`, `class`, `classi`, `property` (in a class) |
| Expressions | `lambda`, `listcomp`, `dictcomp`, `setcomp` |

`cargo test` runs the editor and Python runner tests. `cargo test -- --include-ignored` also runs
the live Zuban and Ruff integration test using the same launch options.

## Source map

- `src/main.rs` starts the app and opens the window.
- `src/workspace/mod.rs` connects the editor to the UI and defines the layout
  and key bindings. The other files in `workspace/` handle saving, breakpoints, Python
  output and debug controls, the Problems panel, and the signature popup.
- `src/language/` contains the Zuban client, Ruff checks, combined diagnostics,
  completion and definition providers, hover documentation, and signature logic.
- `src/language/completions/` routes Python completions, resolves base classes
  and generates overrides and methods from `assets/snippets/dunder.json`.
  General templates live in `assets/snippets/python.json`, using VS Code-style
  prefixes, bodies, numbered placeholders and `$0` exit positions.
  `src/snippets/` expands placeholders and tracks tab stops;
  `src/workspace/snippets.rs` connects them to the editor.
- `src/document.rs` handles file I/O and tracks the saved version.
- `src/editor.rs` handles indentation and pointer-to-text hit testing.
- `src/python.rs` runs Python and manages debugger commands.

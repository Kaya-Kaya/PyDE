# Pyde

Run `cargo run` from the project directory. Pyde starts `zuban server` from
`PATH`, falling back to `uvx zuban==0.11.2 server` (which can download Zuban
on first use). To install the server directly, run `uv tool install zuban`.
If the server is unavailable, the editor still works and shows its status below.

Tree-sitter highlights Python syntax as you type, even when Zuban is offline.
The Python buffer is in memory. Zuban sees it as `untitled.py` in the working
directory; Pyde does not read or write that file.

Click **▶** at the top right to execute the current buffer with `python3`
in the working directory. Output and tracebacks appear in the right pane.
Click **■** to stop. Output is capped at 256 KiB per run.
Interactive stdin is unavailable because Python reads the source from stdin.

Click **🐞** to debug with Python's built-in `pdb`. The output pane shows
the paused line. **Step** enters a function call, **Next** steps over it,
**Locals** shows local variables, and **Continue** resumes execution.

- Type a name or `.` to see suggestions, or press **Ctrl+Space**. Use the arrow
  keys and **Tab** to accept. **Esc** dismisses the menu. Tab otherwise indents.
- Red squiggles mark errors and yellow squiggles mark warnings. Hover over a
  squiggle for details or over a symbol for type information.
- Inside a call, the signature and active argument appear above the diagnostic counts.
- Press **F12** on a symbol to jump to its definition in the current buffer.

`cargo test` runs the editor and Python runner tests. `cargo test -- --include-ignored` also runs
the live language-server test using the same Zuban launch options.

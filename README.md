# Pyde

Open a UTF-8 Python file with `cargo run -- path/to/script.py` or `pyde path/to/script.py`.
Run `cargo run` without a path to see the welcome screen. **Open File** and
**New File** open tabs. `pyde` starts without a folder; file-only launches use
global settings and session-only pins. `pyde .` or `pyde path/to/project` opens
a folder and restores its pins. `pyde . main.py` also focuses the named file.
**Open Folder** (**Cmd+Shift+O** / **Ctrl+Shift+O**) and **Recent Projects**
switch workspaces. Pyde asks before closing unsaved tabs or stopping scripts.
Use the bottom-left folder button to browse files. The status bar shows paths
relative to the folder, then relative to `~/` where possible.
Untitled buffers and `.py`, `.pyw`, `.pyi`, `.pyx`, and `.pxd` files use Python
tools. Other files open as full-width plain text without Output, Diagnostics,
or format on save. Error, warning, and info counts stay visible at zero on
the welcome screen and in plain-text tabs. You can toggle the filters there too;
your choices apply across tabs for the current session.
**New Project** opens a setup window. Choose a name and parent directory;
Pyde previews the destination and remembers the last successful location.
The destination must be new. Git and uv are enabled by default. Git creates
a repository and a Python `.gitignore` without making a commit.

- With `uv` on PATH, select a stable Python version (latest by default) and
  Application, Packaged application, or Library. **Advanced options** controls
  README, description, and the build backend for packages.
  With **Pin Python version** enabled, turn on **Pin exact version** to choose
  a patch release such as `3.14.7` instead of the default minor pin `3.14`.
  Pyde runs `uv init` and opens `main.py` or the package's `__init__.py`.
  The first Run or Debug uses `uv run` to create `.venv`, resolve dependencies,
  and download Python if necessary. ty picks up the new environment.
- Without uv, select or browse for a Python 3 executable. The first Run or Debug
  creates `.venv` by default; turn that off to use the executable directly.
  The selected version determines `requires-python` in `[environment]`: for
  example `>=3.14`, `==3.14.*` (default pin), or `==3.14.7` (exact pin).
  uv projects use `pyproject.toml` and `.python-version` for version selection.

Click the Python indicator in the status bar to choose an interpreter, create
a virtual environment, install requirements with pip or **Sync Dependencies**
with uv. Opening a folder only inspects its metadata. A saved interpreter
takes precedence; Pyde also checks for `.venv`, `uv.lock` and `[tool.uv]`.
The setup reminder can be dismissed for the current session. Stop cancels
preparation. Repair requires confirmation and moves the old `.venv` aside.

For a non-uv project, **Use uv** previews the files involved and requires
**Migrate to uv** confirmation. Pyde uses `uvx migrate-to-uv==0.12.0` for
pip, pip-tools, Poetry and Pipenv, then runs `uv sync`. Requirements files
stay intact; future changes belong in `pyproject.toml`. To recover original
manifests or locks, copy them from `.pyde/uv-backup-<id>/` to the corresponding
project paths. For Conda or PDM, select an interpreter or use a custom command.

New projects include `.pyde/project.toml` for the environment manager and shared
run configurations, and `.pyde/workspace.json` for the workspace ID and personal
interpreter, base interpreter, breakpoints, watches and active configuration.
Paths inside the project are relative. `.pyde/.gitignore` excludes
`workspace.json` and `settings.toml` from Git. Ordered pins live in
`workspaces/<id>.json` beside the global settings. Copies and renamed folders
get independent IDs with the previous pin order. The last creation location
is stored in `recents.json`. Run and Debug use the project directory as their
working directory.
The welcome screen remembers the ten most recent files and projects separately
in `recents.json` beside the settings file.

Click the folder at the bottom left to open the floating file explorer. The
left column shows the parent folder and the right shows the current folder.
Click a folder to navigate or a file to preview up to 64 KiB of UTF-8 text
on the right. Its folder appears on the left. Use the back arrow to return.
Double-click a file, press **Enter**, or click **Open** to open it in a tab.
Press **Esc** or click outside to dismiss the explorer.

Open several files with `pyde first.py second.py` or press **Cmd+O** / **Ctrl+O**
to choose files. Move the pointer to the far left edge of the window below the
title bar to reveal the floating vertical tabs. On macOS, the panel stays open
up to 48 logical pixels beyond the left edge. Click a file to switch tabs.
The folder button opens the file picker. Click the magnifying glass to filter
open tabs by filename. **Enter** switches to the first match and **Esc** clears
the search. Click **+** or press **Cmd+N** / **Ctrl+N** to start a new untitled tab.
Press **Cmd+W** / **Ctrl+W** to close the active tab. Drag a tab up or down
to reorder it. A dot marks
unsaved edits. Move away to hide the panel, or click the sidebar icon above **+**
to keep it open alongside the editor. Click it again to restore hover mode.
Pyde remembers this choice across launches (`sidebar.always_open`, off by default).
Each file retains its own undo history, breakpoints, and Python session.
Click a tab's pin to move it above **+**. Click again to unpin it.
The first nine pinned tabs replace the centered Pyde title with numbered buttons in sidebar order.
Click a number or press **Cmd+1** through **Cmd+9** (**Ctrl** on Windows/Linux)
to switch. Remap these keys under **Shortcuts → Pinned Tabs**.
Drag within the pinned group to change the numbering. New files
open below the pinned group.
Closing the last tab returns to the welcome screen.

Press **Cmd+S** or **Ctrl+S** to save. For an untitled buffer, choose a location
in the save dialog. **● Unsaved** appears beside the filename until you save
or undo back to the saved text.

**Format on save** is enabled by default. Pyde runs `ruff format` using the
saved file's path and project settings. The save is immediate; formatting
updates the file and editor together once Ruff finishes. If Ruff fails or
you continue typing, the original save is preserved. Undo formatting with
**Cmd+Z** or **Ctrl+Z**.

Pyde starts with the **Default** theme in **System** mode and four-space
indentation. Press **Cmd+,** to open or focus Settings. Choose a theme in
**Appearance**, or change tab size and Ruff formatting in **Editor**. Changes
apply immediately and save automatically. **Cmd+W** closes Settings.

Below the theme grid in **Appearance**, search installed fonts for **Editor font**
and **Interface font**. Choose **Default** to restore the platform font. Sizes
are independent: the editor defaults to 13 px (8–36), the interface to 14 px
(11–18). Completion menus, tooltips, controls, and secondary text follow the
interface size. Choices apply immediately
and are saved as `editor_font`, `interface_font`, `editor_font_size`, and
`interface_font_size`. Missing fonts fall back to the platform defaults.

Press **Cmd+U** to toggle transparency, or use **Transparency** below the
theme grid in **Appearance**.
The slider runs from 0% (opaque) to 100% (clear) across both windows and all
themes, including the title bars and line-number gutter. Turning it off restores
an opaque background without losing your choices. On supported macOS versions,
enabling blur reveals a **Blur radius** slider. Double-click either slider's
number to edit it. **Enter** rounds and clamps it to 0–100; **Esc** or
clicking elsewhere discards the edit. Other systems use GPUI's
native blur where available. The `[appearance]` settings are `transparency`
(off by default), `transparency_amount` (0–100), `blur` and `blur_radius` (0–100).

In **Shortcuts**, click a key combination and press the new keys. **Esc**
cancels recording and **Reset** restores a changed shortcut. Bindings are
saved in `settings.toml` under `[shortcuts]`. **Cancel** applies across the editor,
menus, and dialogs. **Confirm**, **Next Match**, and **Previous Match** can be
remapped independently of text editing. Shortcuts below describe
the defaults for macOS and Windows/Linux.

**Global** edits user preferences. **Local** overrides individual preferences
in `.pyde/settings.toml` for the open folder. Reset removes an override and
reveals the inherited value. Defaults come from `assets/default-settings.toml`.
You can also edit `pyde/settings.toml` in your user configuration
directory (`~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` or
`~/.config` on Linux, `%APPDATA%` on Windows) and restart Pyde:

```toml
[appearance]
theme = "default"
mode = "system"

[editor]
tab_size = 4
format_on_save = true
```

All settings are optional. `appearance.mode` accepts `system`, `dark`, or `light`.
System follows the OS and previews both palettes. Nord is dark-only; selecting
it disables System and Light without losing your preferred mode.

Click a theme card's gear to choose its Dark and Light variants independently.
In Dark or Light mode, only variants for that mode appear. Themes without a
matching palette are grayed out and unavailable. System shows both modes.
The preview updates immediately, even for an inactive theme. System mode uses
the saved choice for each mode. The first palette listed is the default.
For example, under `[appearance.variants.gruvbox]`, set `dark = "Hard"` and `light = "Soft"`.

| `theme` | Dark | Light |
| --- | --- | --- |
| `default` | GPUI Dark | GPUI Light |
| `rose-pine` | Main, Moon | Dawn |
| `catppuccin` | Mocha, Macchiato, Frappé | Latte |
| `dracula` | Dracula | Alucard |
| `gruvbox` | Medium, Hard, Soft | Medium, Hard, Soft |
| `tokyo-night` | Night, Storm, Moon | Day |
| `everforest` | Medium, Hard, Soft | Medium, Hard, Soft |
| `solarized` | Dark | Light |
| `kanagawa` | Wave, Dragon | Lotus |
| `ayu` | Mirage, Dark | Light |
| `github` | Default, Classic, Dimmed, High Contrast, Colorblind, Tritanopia | Default, Classic, High Contrast, Colorblind, Tritanopia |
| `nord` | Nord | — |
| `pink-candy` | Dark, Dark Warm | Light |

Pyde adapts the palettes in `assets/palettes.json` to editor and interface
colors in `src/theme/palette.rs`. Include [the palette notices](THIRD_PARTY_NOTICES.md)
with redistributions of Pyde.

An explicit `tab_size` also sets Ruff's indent
width on save. Otherwise Ruff uses the project's formatting configuration.

Pyde starts `ty server` from `PATH`, falling back to `uvx ty==1.5.0 server`
(which can download ty on first use). To install the tested version directly,
run `uv tool install ty==1.5.0`. Pyde enables return type inference for
unannotated functions and methods in the editor.
If the server is unavailable, the editor still works and shows its status below.

Pyde also runs `ruff check` on the unsaved buffer after a short typing pause.
It uses `ruff` on `PATH` or `uvx ruff==0.17.8` (downloaded on first use).
Ruff checks for unused imports and locals, shadowed built-ins, suspicious code,
long lines, and unsorted imports. It uses the file path for configuration.
Click the gutter lightbulb or press **⌘.** (**Ctrl+.** on other platforms)
to see code actions for the current line or selection. These include ty quick
fixes, removing unused imports, organizing an import block, and suppressing
a specific diagnostic. Ruff fixes marked **unsafe** can change behavior.
Choose a fix to apply it as one undoable edit in the unsaved buffer.
The Diagnostics panel shows severity, location, and message. The status bar
counts errors, warnings, and informational diagnostics. Click a counter to
hide or show that severity in the panel. All three start enabled. Hidden
categories have gray counters that still show the total. Editor squiggles remain visible.

Tree-sitter highlights Python syntax as you type, even when ty is offline.
Gutter arrows fold Python suites at their headers, with separate folds for
each conditional or exception branch. Multiline collections, argument lists,
strings, and docstrings can also fold. Blank lines after a suite stay visible.
Pyde colors class definitions, type annotations, and likely constructors as
types. It recognizes built-in type names and uses capitalization for other
constructors, so aliases and shadowed built-ins can be misclassified.
Pyde sends the file's directory to ty as its workspace folder. Untitled buffers use a
virtual `untitled.py` in the working directory until their first save.

Drag the vertical divider to resize the editor and sidebar. When Diagnostics is
visible, drag the horizontal divider to adjust its height below Output.

### Run and Debug configurations

Use the dropdown beside Run and Debug in Output to choose **Current File**
(the default), create a configuration, or edit/delete the selected one.
Configurations are shared in `.pyde/project.toml`. The selected name is stored
in `.pyde/workspace.json`, ignored by `.pyde/.gitignore`. Review the project
file before trusting its configurations for the current session.

```toml
[[run]]
name = "Server"
module = "uvicorn"
arguments = ["app:app", "--reload"]
debug_arguments = ["app:app"]
working_directory = "."
interpreter_arguments = ["-X", "dev"]
env_files = [".env"]

[run.environment]
LOG_LEVEL = "info"

[[run]]
name = "Main"
script = "src/main.py"

[[run]]
name = "Build"
command = "make build"
```

Choose one of `script`, `module`, or `command`, or omit all three to use the
current buffer. Script paths, environment files, and the working directory
are relative to the open folder. Explicit environment values override files.
Keep secrets out of the shared TOML. In the editor, separate arguments with
spaces and quote values containing spaces. **Debug arguments** replaces the
program arguments only for Debug: leave it blank to inherit, or use `[]` to
pass none. Interpreter arguments apply to both modes.

Script targets open in their own tab and run its current buffer. Modules load
from disk, like `python -m`; set breakpoints in the active Python file. Direct
Python commands such as `poetry run python main.py` and `uv run python -m pytest`
also support Debug. Other shell commands support Run only; Debug explains why
it cannot attach. No configuration executes automatically when a folder opens.

Click **Run Python** at the top right to execute the selected target. Outside
configured projects Pyde uses `python3` in the working directory. Output and
tracebacks appear in the right pane.
Click **Stop** to stop. Output is capped at 256 KiB per run.
During a run, type directly after the prompt in Output and press **Enter** to
send a line to Python. Press **Enter** without typing to send a blank line.
Pasting multiple lines sends each newline-terminated line immediately, including
blank lines. A final line without a newline stays editable until **Enter**.
Click **EOF** in the Output header to close stdin for the current run, for example to finish
`sys.stdin.read()`. Input is also available while debugging between pauses.

Click left of a line number to toggle a red breakpoint. Click **Debug Python** to run
until a breakpoint, an uncaught exception, or program completion.
**Run Python** ignores breakpoints. Changes to breakpoints while paused
apply when you resume. The editor highlights the next line to execute in
yellow. Output shows program I/O without debugger prompts or stack entries.
**Step into** enters a function call, **Step over** skips over it, and **Continue** resumes
execution.

### Exceptions and call stack

Debug stops on uncaught runtime exceptions. The failing line is highlighted
in red with the exception type and message underneath. Inspect the traceback
before choosing **Continue** to print it and exit, or **Stop** to end the
session. The failed instruction cannot be retried. Handled exceptions and
`SystemExit` do not trigger this stop.

At any pause, the dropdown above the **Variables** table shows the inspected
function, file, and line. Choose a frame there or in **Call Stack** to inspect
its variables and watches. The selected caller is highlighted in blue, while
the paused line stays faintly yellow or red. For other files, the stack shows
the filename, line and source preview.
Inspecting a caller does not change where execution resumes.

### Variables and watches

The **Variables** panel shows **Locals**, **Enclosing**, and **Globals**.
Enclosing includes captured names and read-only names from active outer
functions. At module level, variables appear once under Globals. Non-public
names, functions, classes, modules, and special names are grouped by scope.
Variables are visible only while the debugger is paused. The panel clears
when execution resumes, including while the program waits for input.

- Click an arrow to expand a group, object, or collection. `self` opens by
  default. Instance attributes appear inline; inherited class attributes and
  methods have their own groups. The panel remembers expansion between steps.
- Previews use Python's `repr()`, including custom `__repr__` methods. These
  can have side effects. Pyde caches custom representations during each pause
  and refreshes them after evaluating watches or editing variables.
- Yellow marks values changed by execution between pauses. Manual edits
  update the value without adding a highlight. Hover to see a longer preview,
  or right-click a value for **Copy Name** and **Copy Value**.
- Click the **eye icon** beside the debugger tabs, type a Python expression, and press **Enter**. Watches
  update at each pause during this session. Right-click one to remove it.
- Double-click an editable value or right-click its row and choose **Edit Value**.
  The current value is selected in the cell. Enter a Python expression (quote
  strings) and press **Enter** to apply it, or **Esc** to cancel.
  Watches and edits run in the paused Python process
  and can have side effects.

### Editing shortcuts

- Press **Cmd+/** or **Ctrl+/** to toggle comments on the current line or selected lines.
- Press **Option+↑/↓** (**Alt+↑/↓**) to move the current line or selected lines up or down.
- Type `(` after a method name to insert `self` automatically. Class methods,
  `__new__`, `__init_subclass__`, and `__class_getitem__` get `cls` instead.
  Static methods and standalone or nested functions get no implicit parameter.
- Press **Cmd+F** or **Ctrl+F** to search. The current match is outlined.
  In the search bar, **Enter** moves forward, **Shift+Enter** moves back,
  and **Esc** closes search. Hover over a button to see its action.
- Type a name or `.` to see suggestions, or press **Ctrl+Space**. Use the arrow
  keys and **Tab** to accept. **Esc** dismisses the menu. Tab otherwise indents.
  Leading underscores are optional when searching for functions, methods and
  variables: typing `gre` can suggest `_greet` and inserts the full name.
- Inside a class, type `def ` and start a dunder name, such as `def __eq`.
  Accept with **Tab** or **Enter** to insert an annotated method and select
  `pass` for replacement. **Tab** advances through snippet stops, **Shift+Tab**
  goes back and **Esc** ends the snippet. Already defined methods are omitted.
- Type `def ` and a parent method's name in a subclass to see **Override**
  suggestions. Abstract methods appear first, followed by public, single-underscore,
  and special methods. Name-mangled and `@final` methods are omitted.
  The `def` and `adef` snippets also show matching methods while you fill
  in the name. Choosing one replaces the generated stub.
  **Tab** inserts the signature and selects the generated body.
  Pyde uses the current buffer for local classes and ty to locate imported
  Python sources and stubs. Check copied annotations and defaults for names
  that need importing in the subclass module.
- Red squiggles mark errors and yellow squiggles mark warnings. Unused bindings
  and unreachable code appear at 70% opacity. Hints are excluded from the
  panel and counts. Click a message in **Diagnostics** below Output to jump
  to its location. Hover over a symbol for
  type information.
- Inside a call, the signature and active argument appear beside the cursor.
  Press **Esc** to dismiss the popup.
- **Cmd-click** (**Ctrl-click** on Windows/Linux) or press **F12** on a symbol
  to jump to its definition in the current buffer.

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
the live ty and Ruff integration tests using the same launch options.

## Source map

- `src/main.rs` starts the app and opens the window.
- `src/settings/` loads and saves preferences and renders the Settings window.
- `src/workspace/search.rs` renders search and replace controls and tracks the
  active match using GPUI's search session.
- `src/icons.rs` loads the bundled icon subset. `src/icons/files.rs` maps file
  types to theme-colored icons. `src/icons/search.rs` supplies
  glyphs for GPUI's built-in SVG controls. To regenerate the font, install
  `fonttools` and run `python3 assets/build_icons.py`. The subset is derived
  from [Symbols Nerd Font v3.5.1](https://github.com/ryanoasis/nerd-fonts/releases/tag/v3.5.1)
  by Ryan L McIntyre, using [Font Awesome Free](https://fontawesome.com/)
  glyphs by Fonticons, Inc. and [Codicons](https://github.com/microsoft/vscode-codicons)
  by Microsoft ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)).
  The Python glyph comes from [Material Design Icons](https://pictogrammers.com/library/mdi/icon/language-python/)
  by Pictogrammers (Apache 2.0). The font includes attribution and license text.
- `src/workspace/typography.rs` sets the editor, interface, and secondary text
  sizes relative to the theme's base size. `hover_popup.rs` and `signature_popup.rs`
  render Python signatures at the editor size.
- `src/workspace/scroll.rs` keeps an ongoing scroll gesture on its original
  pane when the pointer crosses a popup.
- `src/workspace/tabs.rs` manages open files and the floating vertical tab panel.
- `src/workspace/tabs/welcome.rs` handles the welcome screen, projects, and recent items.
- `src/workspace/tabs/new_project.rs` renders project setup; `src/project.rs`
  handles Python discovery, scaffolding, and saved interpreter choices.
- `src/project/environment.rs` detects and prepares environments. `setup.rs`
  handles explicit setup and migration. `src/workspace/tabs/environment.rs`
  renders the indicator and setup reminder.
- `src/project/metadata.rs` and `src/project/session.rs` store project and
  workspace state. `src/workspace/tabs/session.rs` switches folders and restores pins.
- `src/project/runs.rs` handles configuration storage and launch arguments.
  `src/workspace/runs.rs` and `runs/editor.rs` provide the selector and editor.
- `src/workspace/explorer.rs` handles folder navigation and file previews.
- `src/workspace/mod.rs` connects the editor to the UI and defines the layout
  and key bindings. The other files in `workspace/` handle saving, breakpoints, Python
  output and debug controls, the Variables and Diagnostics panels, and the signature
  and completion popups. Completion suggestions show scrollable Markdown documentation
  beside the list or below it in narrow windows.
- `src/language/` contains the ty client, Ruff checks, combined diagnostics,
  completion and definition providers, hover documentation, and signature logic.
  `syntax.rs` shares the editor's Tree-sitter tree with `folding.rs` for Python folds.
  `src/language/docstring.rs` formats Python sections, signatures and doctests
  for hover and signature help.
- `src/language/completions/` routes Python completions, resolves base classes
  and generates overrides and methods from `assets/snippets/dunder.json`.
  General templates live in `assets/snippets/python.json`, using VS Code-style
  prefixes, bodies, numbered placeholders and `$0` exit positions.
  `src/snippets/` expands placeholders and tracks tab stops;
  `src/workspace/snippets.rs` connects them to the editor.
- `src/document.rs` handles file I/O and tracks the saved version.
- `src/editor.rs` handles indentation and pointer-to-text hit testing.
- `src/python.rs` runs Python and manages debugger commands. `src/python/debugger.py`
  handles stepping, tracebacks and frame selection. `src/workspace/call_stack.rs`
  renders the debugger tabs and frame list. `src/python/inspector.py`
  inspects the paused frame, `src/python/pause.rs` decodes snapshots, and
  `src/workspace/variables/` renders the tree and handles interactions.

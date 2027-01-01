# PyDE contributor guide

PyDE is a Rust desktop Python editor built with GPUI and `gpui-component`.
Use `crate::APP_TITLE` for the application name in Rust UI and messages.
These instructions apply throughout the repository. See the README for setup,
user-facing behavior, and the source map.

## Scope and approval

Only make changes the user clearly requested. Ask for approval before doing
anything outside that scope, including substituting a different design change.

## Dependency trust

Prefer the standard library and existing project dependencies. Before adding,
installing, or running a new third-party library or tool, including for a
prototype, verify its publisher and upstream repository, maintenance and release
history, independent adoption or audits, and known security advisories. Review
the proposed version's license, build scripts, and transitive dependencies.
Registry listings, download counts, and passing tests alone do not establish trust.

Present the evidence and sources, explain why the dependency is needed, and
get explicit user approval for the named package and version before proceeding.
Approval of a feature does not authorize new dependencies. If trust cannot be
established, leave the package out and discuss alternatives with the user.

## Source control

The agent uses Jujutsu (`jj`) exclusively for source control. Never invoke
`git` directly. Use `jj git` only when Git interoperability is required.
Inspect `jj status`, `jj diff`, and `jj log` before making changes.
Preserve the user's work and exclude unrelated changes and secrets.

Commit verified work locally without asking for approval. Keep each logical
change in a focused commit. For follow-ups, use `jj squash` or `jj absorb` to
update the relevant unpublished agent commit when appropriate. Keep the local
`main` bookmark on the latest completed change when working on main. Only push,
open a PR, or rewrite published history when explicitly requested.

## Where changes belong

- `src/main.rs`: launch arguments, application startup, and window creation.
- `src/workspace/mod.rs`: shared window state, subscriptions, key bindings, and
  top-level layout. Put feature-specific actions and rendering in sibling files
  such as `files.rs`, `output.rs`, `problems.rs`, and `signature_popup.rs`.
- `src/editor.rs`: reusable text editing and pointer hit testing. Keep GPUI's
  `EditorState` as the source of truth for live text, selections, and undo.
- `src/document.rs`: file paths, loading, saving, and the last saved snapshot.
- `src/language/`: ty transport, Ruff checks, diagnostic merging, editor
  providers, and signature and hover logic. Keep these independent of `Workspace`.
- `src/python.rs`: Python execution, process lifetime, and debugger commands.
  Controls and output presentation belong in `workspace/output.rs`.

## Extending the project

- Reuse existing implementations wherever possible. Before adding a control,
  menu, shortcut handler, or editing behavior, check how PyDE already does it.
  Extract shared logic when needed and keep only context-specific differences
  in each caller. Python files and notebook cells share `PythonEditor`.
- Keep narration out of the UI. If users need a warning or instructions,
  raise the issue with the project owner in conversation before adding any UI.
- For drag-and-drop reordering, center the insertion line on the shared edge
  or midpoint of the gap between items. Use the same slot for drawing and
  dropping. Verify the line stays fixed when crossing that edge both ways.
- Use predefined colors from `cx.theme()` throughout the UI. Use the font
  sizes from `src/workspace/typography.rs` (`editor`, `interface`, or
  `secondary`) for all text, including menus and popups. Avoid hardcoded
  colors and font sizes so the UI follows the user's theme and font settings.
- Use `src/settings/number_box.rs` for every editable number in Settings,
  including slider values. Keep the input always editable with adjacent
  up/down buttons, clamp to the setting's range, and keep units outside.
- For other inline value edits, double-click to edit and select the current value.
  Enter commits; Escape, focus loss, or clicking outside cancels without saving.
  Let the same outside click perform its intended action. For sliders, edit
  the number without units, clamp to the range and snap to the slider step.
- Use `crate::icons::Icon` for all PyDE UI icons. Add glyphs to `src/icons.rs`
  from Symbols Nerd Font, regenerate with `python3 assets/build_icons.py`,
  and commit the updated subset. Keep accessible labels on icon-only buttons.
  All icons must scale with the interface font. Use the shared relative sizes
  in `src/icons.rs` for glyphs and canvas icons, never fixed pixel sizes.
  Keep optical sizing and alignment corrections in `assets/build_icons.py`,
  never in Rust or individual controls. Normalize per pack first and use
  glyph-specific overrides only for visually verified outliers.
- Keep backgrounds and dividers edge-to-edge. Add `Workspace::edge_inset` to
  normal content padding only where content touches the window's left, right,
  or bottom edge. It compensates for the native border (one logical pixel on
  windowed macOS, zero in fullscreen or on other platforms). Apply it once
  per edge, never to the root container or the top edge below the title bar.

- Start with the closest existing feature. Split out a named module when a file
  takes on a second responsibility. Avoid catch-all `utils` or `helpers` files.
- Keep state close to the feature that owns it. Use private items by default,
  `pub(super)` for sibling access, and narrow re-exports at module boundaries.
- For a feature spanning UI and language services, keep data processing separate
  from presentation. For example, select overloads in `language/signature.rs`
  and position the popup in `workspace/signature_popup.rs`.
- Keep render methods free of file I/O, process launches, and language requests.
  Cancel superseded requests and discard stale results before updating the UI.
- Use the existing rope conversions for editor byte offsets and ty's UTF-32
  positions. ty uses UTF-32 for signature labels too; Ruff locations are one-based.
- Update the README when commands, shortcuts, setup, or the source map change.

## Verification

- For Rust changes, run `cargo +stable fmt --check` and `cargo test --locked`.
  Use the project's pinned toolchain for builds and tests.
- For language integration changes, run `cargo test --locked -- --include-ignored`
  to include live ty and Ruff checks. This requires Python 3 and either the
  installed tools or `uvx`.
- Keep focused tests beside the logic they cover. Use `src/workspace/tests.rs`
  for GPUI interactions and `src/language/ty/tests.rs` for live integration.
- Small UI changes, such as spacing, labels, or dividers, don't require visual
  testing. For larger visual changes, check the affected interaction with
  `cargo run` or `cargo run -- path/to/script.py`. Report any required checks
  you couldn't perform.

# Archived Tectonic notebook renderer

This directory preserves PyDE's notebook math renderer from commit `f87e09b5`.
That commit contains the complete application, including the matching `Cargo.toml`
and `Cargo.lock`. The current build uses RaTeX and excludes this archive.

`src/workspace/notebook/markdown.rs` collected inline and display equations
from Markdown cells and outputs, queued them for rendering and cached the images.
The worker in `src/notebook/math.rs` typeset batches of restricted LaTeX with
`amsmath` and `amssymb` in a single XeTeX pass. It reused Tectonic's bundle
index across batches. Tectonic downloaded and cached LaTeX files and fonts
on demand, so first use required internet access.

`src/notebook/math/xdv.rs` read glyph positions and rules from XeTeX's XDV
output. `src/notebook/math/font.rs` used FreeType to rasterize the glyphs.
This worked without a Python kernel, PDF conversion, a separate TeX distribution
or the Tectonic CLI.

## Historical build configuration

Paths below are relative to the original repository root. This archive mirrors
that layout for `src/`, `.cargo/config.toml` and `vendor/yeslogic-fontconfig-sys/`.
The vendored crate is GPUI's `yeslogic-fontconfig-sys` 6.0.2 from crates.io
with only the Cargo `links` key renamed so both bindings could use the same
system Fontconfig library.

The renderer used these entries in the root `Cargo.toml`. The development
profile overrides sped up bundle index parsing and typesetting.

```toml
[dependencies]
freetype-sys = "=0.20.1"
tectonic = { version = "=0.17.0", features = ["external-harfbuzz"] }
tectonic_bundles = "=0.4.2"
tempfile = "3"

[patch.crates-io]
yeslogic-fontconfig-sys = { path = "vendor/yeslogic-fontconfig-sys" }

[profile.dev.package.tectonic_bundles]
opt-level = 3

[profile.dev.package.tectonic_engine_xetex]
opt-level = 3
```

Building that version required [Tectonic's native dependencies](https://tectonic-typesetting.github.io/book/latest/howto/build-tectonic/external-dep-install.html),
including FreeType, Graphite2, HarfBuzz, ICU, libpng and zlib. On macOS, the
Homebrew command was `brew install pkg-config freetype graphite2 harfbuzz icu4c libpng`.
`.cargo/config.toml` supplied Homebrew's ICU paths and selected C++17 for
recent ICU headers.

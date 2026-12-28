use super::Icon;
use gpui::{App, Div, Styled};
use gpui_component::ActiveTheme;
use std::path::Path;

impl Icon {
    pub(crate) fn for_file(path: Option<&Path>, cx: &App) -> Div {
        let theme = cx.theme();
        // Untitled buffers are Python documents until saved with another extension.
        let name = path
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().to_ascii_lowercase());
        let name = name.as_deref().unwrap_or("untitled.py");
        let extension = name.rsplit_once('.').map_or(name, |(_, ext)| ext);
        let (icon, color) = match extension {
            "py" | "pyw" | "pyi" | "pyx" | "pxd" => (Self::Python, theme.blue),
            "ipynb" => (Self::Notebook, theme.yellow),
            "pyc" | "pyo" | "so" | "dll" | "dylib" | "exe" | "bin" => {
                (Self::Binary, theme.muted_foreground)
            }
            "js" | "jsx" | "mjs" | "cjs" => (Self::JavaScript, theme.yellow),
            "java" => (Self::Java, theme.red),
            "html" | "htm" => (Self::Html, theme.red),
            "css" | "scss" | "sass" => (Self::Css, theme.blue),
            "rs" | "ts" | "tsx" | "go" | "c" | "cpp" | "h" | "hpp" | "swift" | "rb" | "php"
            | "lua" | "xml" | "scm" => (Self::Code, theme.blue),
            "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" => (Self::Terminal, theme.green),
            "json" | "jsonc" | "jsonl" => (Self::Json, theme.yellow),
            "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "lock" | "editorconfig"
            | "dockerfile" | "makefile" => (Self::Gear, theme.muted_foreground),
            "gitignore" | "gitattributes" | "gitmodules" | "gitconfig" => (Self::Git, theme.red),
            "md" | "mdx" | "markdown" => (Self::Markdown, theme.blue),
            "txt" | "log" | "rst" | "readme" | "license" => (Self::Text, theme.muted_foreground),
            "csv" | "tsv" => (Self::Csv, theme.green),
            "sql" | "db" | "sqlite" | "sqlite3" => (Self::Database, theme.blue),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif" => {
                (Self::Image, theme.magenta)
            }
            "pdf" => (Self::Pdf, theme.red),
            "zip" | "gz" | "tar" | "xz" | "bz2" | "7z" | "rar" | "whl" => {
                (Self::Archive, theme.yellow)
            }
            "mp3" | "wav" | "flac" | "ogg" | "m4a" => (Self::Audio, theme.magenta),
            "mp4" | "mov" | "webm" | "mkv" => (Self::Video, theme.magenta),
            _ => (Self::File, theme.muted_foreground),
        };
        icon.at(14.).text_color(color)
    }
}

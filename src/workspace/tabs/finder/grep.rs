//! Ripgrep line matches feed the same Nucleo picker as file paths.
use grep_matcher::Matcher;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, SearcherBuilder, sinks::UTF8};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

pub(super) struct Hit {
    pub path: Arc<PathBuf>,
    pub row: usize,
    pub matched: std::ops::Range<usize>,
    pub label: String,
}

pub(super) fn scan(root: &Path, term: &str, alive: Weak<()>, mut emit: impl FnMut(Hit)) {
    let Ok(matcher) = RegexMatcherBuilder::new()
        .fixed_strings(true)
        .case_smart(true)
        .build(term)
    else {
        return;
    };
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(0))
        .heap_limit(Some(8 * 1024 * 1024))
        .build();
    for path in super::files(root) {
        if alive.strong_count() == 0 {
            break;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let path = Arc::new(path);
        let _ = searcher.search_path(
            &matcher,
            path.as_path(),
            UTF8(|number, line| {
                if alive.strong_count() == 0 {
                    return Ok(false);
                }
                let Some(found) = matcher.find(line.as_bytes()).unwrap() else {
                    return Ok(true);
                };
                let column = found.start();
                let start = line.ceil_char_boundary(column.saturating_sub(64));
                let end = line.floor_char_boundary((column + 160).min(line.len()));
                let snippet = line[start..end].trim();
                emit(Hit {
                    path: path.clone(),
                    row: number as usize - 1,
                    matched: column..found.end(),
                    label: format!("{relative}:{number}  {snippet}"),
                });
                Ok(true)
            }),
        );
    }
}

#[test]
fn matches_literal_text_with_unicode_offsets_and_ignores_binary() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::write(
        root.join("test.py"),
        "prefix\r\nπ = foo.bar\r\nfooXbar\nfoo.bar\n",
    )?;
    std::fs::write(root.join("data"), b"\0foo.bar")?;
    let alive = Arc::new(());
    let mut hits = Vec::new();
    scan(root, "foo.bar", Arc::downgrade(&alive), |hit| {
        hits.push((hit.row, hit.matched))
    });
    assert_eq!(hits, [(1, 5..12), (3, 0..7)]);
    drop(alive);
    scan(root, "foo", Weak::new(), |_| panic!("cancelled search"));
    Ok(())
}

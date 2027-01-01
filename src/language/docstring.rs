//! Adapt Python docstring conventions before Markdown interprets their punctuation.

use lsp_types::{Documentation, MarkupKind};

pub(crate) fn documentation_markdown(docs: &Documentation) -> Option<String> {
    let body = match docs {
        Documentation::String(text) => markdown(text),
        Documentation::MarkupContent(markup) if markup.kind == MarkupKind::Markdown => {
            hover_markdown(&markup.value)
        }
        Documentation::MarkupContent(markup) => markdown(&markup.value),
    };
    (!body.trim().is_empty()).then_some(body)
}

// ty renders structured sections itself. Recover indentation and literal arrows
// only for the plain stdlib layouts PyDE compacts (random, int, range, ...).
pub(super) fn hover_markdown(body: &str) -> String {
    if !body.contains("&nbsp;") && !body.contains("-&gt;") {
        return body.to_owned();
    }
    let mut fence = None;
    let mut lines = Vec::new();
    for line in body.lines() {
        if let Some(marker) = fence {
            if line.trim() == marker {
                fence = None;
            }
            lines.push(line.to_owned());
        } else if let Some(marker) = fence_marker(line.trim()) {
            fence = Some(marker);
            lines.push(line.to_owned());
        } else {
            lines.push(line.replace("&nbsp;", " ").replace("-&gt;", "->"));
        }
    }
    markdown(&lines.join("\n"))
}

pub(super) fn markdown(body: &str) -> String {
    let mut lines = body.lines().peekable();
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    while let Some(line) = lines.next() {
        let text = line.trim();
        let fence = fence_marker(text);
        let heading = !text.is_empty()
            && lines.peek().is_some_and(|next| {
                let rule = next.trim();
                rule.len() >= 3
                    && (rule.trim_matches('-').is_empty() || rule.trim_matches('=').is_empty())
            });
        let prompt = text.starts_with(">>> ") || text == ">>>";
        if !text.is_empty() && fence.is_none() && !prompt && !heading && !signature(text) {
            // A wrapped bullet is one sentence, even when its source spans lines.
            if let Some(item) = paragraph.last_mut()
                && is_bullet(item)
                && !is_bullet(text)
                && line.starts_with(char::is_whitespace)
            {
                item.push(' ');
                item.push_str(&prose(text));
            } else {
                paragraph.push(prose(text));
            }
            continue;
        }
        if !paragraph.is_empty() {
            blocks.push(paragraph.join("  \n"));
            paragraph.clear();
        }
        if let Some(marker) = fence {
            let mut block = line.to_owned();
            for next in lines.by_ref() {
                block.push('\n');
                block.push_str(next);
                if next.trim().starts_with(marker)
                    && next
                        .trim()
                        .trim_matches(marker.as_bytes()[0] as char)
                        .is_empty()
                {
                    break;
                }
            }
            blocks.push(block);
        } else if prompt || signature(text) {
            // Doctest output, including tracebacks, runs up to the next blank line.
            let indent = &line[..line.len() - line.trim_start().len()];
            let mut code = vec![line.trim_start()];
            while let Some(next) = lines.next_if(|s| {
                if prompt {
                    !s.trim().is_empty() && fence_marker(s.trim()).is_none()
                } else {
                    signature(s.trim())
                }
            }) {
                code.push(next.strip_prefix(indent).unwrap_or(next));
            }
            blocks.push(format!("```\n{}\n```", code.join("\n")));
        } else if heading {
            lines.next();
            // Keep the heading on its own line within the description paragraph.
            paragraph.push(format!("**{text}**"));
        }
    }
    if !paragraph.is_empty() {
        blocks.push(paragraph.join("  \n"));
    }
    blocks.join("\n\n")
}

fn is_bullet(text: &str) -> bool {
    text.starts_with("* ") || text.starts_with("- ") || text.starts_with("+ ")
}

fn fence_marker(text: &str) -> Option<&str> {
    let ch = text.chars().next()?;
    if !matches!(ch, '`' | '~') {
        return None;
    }
    let len = text.len() - text.trim_start_matches(ch).len();
    (len >= 3).then_some(&text[..len])
}

fn signature(text: &str) -> bool {
    let Some((name, args)) = text.split_once('(') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        && args
            .rsplit_once(')')
            .is_some_and(|(_, tail)| tail.is_empty() || tail.trim_start().starts_with("->"))
}

fn prose(text: &str) -> String {
    // Avoid Markdown emphasis in Python attribute references like x.__int__().
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(['`', '_']) {
        if rest[start..].starts_with('`') {
            let Some(end) = rest[start + 1..].find('`') else {
                break;
            };
            let end = start + end + 2;
            result.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if let Some(name) = rest[start..].strip_prefix("__")
            && let Some((method, suffix)) = name.split_once("__")
            && !method.is_empty()
            && method.chars().all(|c| c.is_alphanumeric() || c == '_')
            && (suffix.starts_with('(') || rest[..start].ends_with('.'))
        {
            let prefix = rest[..start]
                .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.'))
                .len();
            let end = rest.len() - suffix.strip_prefix("()").unwrap_or(suffix).len();
            result.push_str(&rest[..prefix]);
            result.push('`');
            result.push_str(&rest[prefix..end]);
            result.push('`');
            rest = &rest[end..];
        } else {
            result.push_str(&rest[..=start]);
            rest = &rest[start + 1..];
        }
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::markdown;

    #[test]
    fn integer_help_keeps_signatures_methods_and_prompt_literal() {
        let docs = markdown(
            "int([x]) -> integer\nint(x, base=10) -> integer\n\nReturn x.__int__().\n>>> int('0b100', base=0)\n4",
        );
        assert!(docs.starts_with("```\nint([x]) -> integer\nint(x, base=10) -> integer\n```"));
        assert!(docs.contains("Return `x.__int__()`."));
        assert!(docs.ends_with("```\n>>> int('0b100', base=0)\n4\n```"));
    }

    #[test]
    fn sections_and_examples_keep_relative_code_indentation() {
        let docs = markdown(
            "    bytes\n    -----\n        uniform bytes\n\n    >>> for i in range(2):\n    ...     print(i)\n    0\n    1\n\n    More text.",
        );
        assert_eq!(
            docs,
            "**bytes**  \nuniform bytes\n\n```\n>>> for i in range(2):\n...     print(i)\n0\n1\n```\n\nMore text."
        );
        let fenced = "```python\nif True:\n    print('>>>')\n```";
        assert_eq!(markdown(fenced), fenced);
    }
}

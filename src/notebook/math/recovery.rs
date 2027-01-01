//! Best-effort repairs for the live preview, separate from the Markdown source.

// Internal display-list tag, replaced with the theme's error color when drawn.
// Avoid flagging ordinary user-authored \textcolor{red} as an error.
pub(super) const ERROR_MARKER: &str = "#010203";

pub(super) fn recover(tex: &str) -> Option<super::Equation> {
    super::render_recovered(&repair(tex)?).ok()
}

fn repair(tex: &str) -> Option<String> {
    if !super::supported(tex) {
        return None;
    }
    // RaTeX scans an entire braced argument before parsing its contents.
    // Close open groups first so it can locate errors inside them.
    let mut depth = 0usize;
    let mut chars = tex.chars();
    let mut source = tex.to_owned();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '%' if !chars.any(|c| c == '\n') => source.push('\n'),
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    source.extend(std::iter::repeat_n('}', depth));

    // Parser::new keeps offsets relative to source; parse() trims whitespace.
    // Bound reparsing while typing and only rasterize a successful parse.
    for _ in 0..8 {
        if !super::supported(&source) {
            return None;
        }
        let Err(error) = ratex_parser::Parser::new(&source).parse() else {
            return Some(source);
        };
        let loc = error.loc?;
        let span = loc.start..loc.end;
        let token = source.get(span.clone())?;
        let message = error.message.as_str();
        match message {
            // Inside a command argument, the closing brace doubles as its EOF.
            "Unexpected end of input in a macro argument" | "Extra }"
                if matches!(token, "" | "}") =>
            {
                source.insert_str(loc.start, "{}");
            }
            "Expected group after '^'" | "Expected group after '_'" => {
                source.insert_str(loc.end, "{}");
            }
            "Double superscript" | "Double subscript" => source.insert_str(loc.start, "{}"),
            r"Expected '\right', got 'EOF'" | r"Expected '\right', got '}'" => {
                source.insert_str(loc.start, r"\right.");
            }
            _ if message.starts_with("Expected delimiter as ") => source.insert(loc.start, '.'),
            _ if token.starts_with('\\') => {
                let name = &token[1..];
                if !name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'@') {
                    return None;
                }
                // Group the replacement so it remains a single argument or script.
                let literal =
                    format!(r"{{\textcolor{{{ERROR_MARKER}}}{{\text{{\textbackslash {name}}}}}}}");
                source.replace_range(span, &literal);
            }
            _ if token == "}" => {
                source.replace_range(span, &format!(r"\textcolor{{{ERROR_MARKER}}}{{\}}}}"))
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_groups_arguments_and_scripts() {
        for tex in [
            r"\frac{x^2}{",
            r"\frac{x^2}",
            r"\sqrt{\frac{1}",
            r"\left(x^{2",
            r"x_",
            "  x^  ",
            r"\{x^{2 % unfinished",
        ] {
            assert!(recover(tex).is_some(), "{tex}");
        }
    }

    #[test]
    fn preserves_math_around_literal_commands() {
        let tex = r"α+\badcmd+\frac{x}{\oops}+y^2";
        let fixed = repair(tex).unwrap();
        assert!(fixed.starts_with("α+"));
        assert!(fixed.contains(r"+\frac{x}"));
        assert!(fixed.ends_with("+y^2"));
        assert_eq!(fixed.matches(ERROR_MARKER).count(), 2);
        assert!(fixed.contains(r"\textbackslash badcmd"));
        let equation = recover(tex).unwrap();
        assert_eq!(equation.error_alpha.len(), equation.alpha.len());
        assert!(equation.error_alpha.contains(&255));
        assert!(
            equation
                .alpha
                .iter()
                .zip(&equation.error_alpha)
                .any(|(a, e)| a > e)
        );
    }

    #[test]
    fn existing_color_is_not_an_error() {
        let eq = recover(r"\textcolor{red}{x}+\sqrt{2").unwrap();
        assert!(eq.error_alpha.is_empty());
    }

    #[test]
    fn stops_after_repeated_errors() {
        assert!(repair(&r"\badcmd+".repeat(16)).is_none());
    }
}

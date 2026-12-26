//! Plain-text expansion and UTF-8 tab stops for the bundled snippet subset.
mod session;
pub(crate) use session::Session;
use std::ops::Range;

pub(crate) struct Snippet {
    pub text: String,
    pub stops: Vec<Range<usize>>,
}

impl Snippet {
    pub fn expand(template: &str) -> Self {
        let mut text = String::new();
        let mut stops = Vec::new();
        let mut rest = template;
        while let Some((before, after)) = rest.split_once('$') {
            text.push_str(before);
            let (digits, default, tail) = if let Some((token, tail)) =
                after.strip_prefix('{').and_then(|s| s.split_once('}'))
            {
                let (digits, default) = token.split_once(':').unwrap_or((token, ""));
                (digits, default, tail)
            } else {
                let tail = after.trim_start_matches(|c: char| c.is_ascii_digit());
                (&after[..after.len() - tail.len()], "", tail)
            };
            let Ok(number) = digits.parse::<u32>() else {
                text.push('$');
                rest = after;
                continue;
            };
            let start = text.len();
            text.push_str(default);
            stops.push((number, start..text.len()));
            rest = tail;
        }
        text.push_str(rest);
        if !stops.iter().any(|(n, _)| *n == 0) {
            stops.push((0, text.len()..text.len()));
        }
        stops.sort_by_key(|(n, _)| (*n == 0, *n));
        Self {
            text,
            stops: stops.into_iter().map(|(_, range)| range).collect(),
        }
    }
}

#[test]
fn edits_shift_following_stops_and_allow_backtracking() {
    let snippet = Snippet::expand("${1:name}($2)$0");
    assert_eq!(snippet.text, "name()");
    let mut session = Session::new(snippet.stops, 4).unwrap();
    assert!(session.edit(4..8, 10));
    session.navigate(false);
    assert_eq!(session.selection(), 11..11);
    assert!(session.edit(11..11, 13));
    session.navigate(true);
    assert_eq!(session.selection(), 4..10);
    session.navigate(false);
    assert_eq!(session.selection(), 11..13);
    session.navigate(false);
    assert_eq!(session.selection(), 14..14);
    assert!(session.finished());
}

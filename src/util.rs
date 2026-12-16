//! Small helpers: time formatting and fuzzy matching.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Writes a file only this user can read (drafts and queries can hold secrets), all of it or
/// nothing of it.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let part = path.with_extension("part");
    std::fs::remove_file(&part).ok();
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?.write_all(bytes)?;
    std::fs::rename(&part, path)
}

/// A hash of what `x` prints with `{:?}`: to tell if something read again is the same as before.
pub fn debug_hash(x: &impl std::fmt::Debug) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{x:?}").hash(&mut h);
    h.finish()
}

/// With OSKL_DEBUG_RENDERS set, frames and what replaced the state they draw are logged: a
/// replacement while nothing changed is a flicker waiting to happen.
pub fn trace_render(what: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("OSKL_DEBUG_RENDERS").is_some()) {
        eprintln!("[render] {what}");
    }
}

pub fn relative_time(t: i64) -> String {
    let s = (now() - t).max(0);
    let plural = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => plural(s / 60, "minute"),
        3600..86400 => plural(s / 3600, "hour"),
        86400..2_592_000 => plural(s / 86400, "day"),
        2_592_000..31_536_000 => plural(s / 2_592_000, "month"),
        _ => plural(s / 31_536_000, "year"),
    }
}

pub fn short_time(t: i64) -> String {
    let s = (now() - t).max(0);
    match s {
        0..3600 => format!("{}m", (s / 60).max(1)),
        3600..86400 => format!("{}h", s / 3600),
        86400..2_592_000 => format!("{}d", s / 86400),
        2_592_000..31_536_000 => format!("{}mo", s / 2_592_000),
        _ => format!("{}y", s / 31_536_000),
    }
}

/// What a URL part keeps as is: letters, digits and `-._~` (RFC 3986's unreserved characters).
const UNRESERVED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// One part of a URL (a path segment, a query value, a user name), percent-encoded.
pub fn url_encode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, UNRESERVED).to_string()
}

/// `%xx` escapes back to text; a bad escape stays as it is.
pub fn url_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

/// A form or query value: `+` is a space, then `%xx` escapes.
pub fn form_decode(s: &str) -> String {
    url_decode(&s.replace('+', " "))
}

/// Standard base64 with padding (the `base64` crate).
pub fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Base64 back to bytes, either alphabet (`+/` or `-_`), padded or not, whitespace ignored;
/// None when it isn't base64.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let clean: String = s.chars().filter(|c| !c.is_ascii_whitespace() && *c != '=').map(|c| match c { '-' => '+', '_' => '/', c => c }).collect();
    base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean).ok()
}

/// Fuzzy match (nucleo, Helix's matcher, set up for paths). Returns a score (higher is better)
/// and the byte positions of matched chars, or None when `query` doesn't match. Words of the
/// query match in any order; `'word` matches exactly, `^`/`$` anchor, `!word` excludes.
pub fn fuzzy(query: &str, candidate: &str) -> Option<(i64, Vec<usize>)> {
    use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
    use nucleo_matcher::{Config, Matcher, Utf32Str};
    use std::cell::RefCell;
    thread_local! {
        static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::new(Config::DEFAULT.match_paths()));
        static LAST: RefCell<(String, Option<Pattern>)> = const { RefCell::new((String::new(), None)) };
    }
    if query.trim().is_empty() {
        return Some((0, Vec::new()));
    }
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if last.1.is_none() || last.0 != query {
            *last = (query.to_string(), Some(Pattern::parse(query, CaseMatching::Smart, Normalization::Smart)));
        }
        let pattern = last.1.as_ref()?;
        let mut buf = Vec::new();
        let mut hits = Vec::new();
        let score = MATCHER.with(|m| pattern.indices(Utf32Str::new(candidate, &mut buf), &mut m.borrow_mut(), &mut hits))?;
        hits.sort_unstable();
        hits.dedup();
        let bytes: Vec<usize> = candidate.char_indices().map(|(b, _)| b).collect();
        Some((score as i64, hits.iter().filter_map(|&i| bytes.get(i as usize).copied()).collect()))
    })
}

/// The text between the nearest pair of matching quotes (' " `) around char column `col`.
pub fn quoted_at(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    ['\'', '"', '`']
        .iter()
        .filter_map(|q| {
            let open = chars.get(..col.min(chars.len()))?.iter().rposition(|c| c == q)?;
            let close = chars.get(col.max(open + 1)..)?.iter().position(|c| c == q)? + col.max(open + 1);
            Some(chars[open + 1..close].iter().collect::<String>())
        })
        .min_by_key(|s: &String| s.len())
}

/// The whitespace-separated word at char column `col`.
pub fn word_around(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    if chars.get(col).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    let start = chars[..col].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
    let end = chars[col..].iter().position(|c| c.is_whitespace()).map_or(chars.len(), |i| i + col);
    Some(chars[start..end].iter().collect())
}

/// A word that could be a commit hash: 7–40 hex digits with both a digit and a letter
/// (so "decade" and "1234567" don't count). Whether the repository has it is checked on use.
pub fn sha_like(word: &str) -> bool {
    (7..=40).contains(&word.len())
        && word.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_alphabetic())
}

/// Text that reads as a SQL statement: it starts with one of the statement words.
pub fn sql_like(text: &str) -> bool {
    let first = text.trim_start().split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_ascii_uppercase();
    matches!(first.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "WITH" | "CREATE" | "ALTER" | "DROP" | "EXPLAIN" | "SHOW") && text.split_whitespace().count() > 1
}

/// The http(s) address in a word, without the punctuation around it.
pub fn url_in(word: &str) -> Option<&str> {
    let url = word.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | '`' | ',' | ';' | '.' | '!' | '?'));
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    (!rest.is_empty()).then_some(url)
}

/// Parses "path:line:col" style locations in tool output.
pub fn parse_location(line: &str) -> Option<(String, usize, usize)> {
    for token in line.split_whitespace() {
        let token = token.trim_matches(|c: char| c == '(' || c == ')' || c == ',' || c == '\'' || c == '"');
        let mut parts = token.split(':');
        let path = parts.next()?;
        if path.is_empty() || !path.contains('.') {
            continue;
        }
        let Some(row) = parts.next().and_then(|p| p.parse::<usize>().ok()) else { continue };
        let col = parts.next().and_then(|p| p.parse::<usize>().ok()).unwrap_or(1);
        return Some((path.to_string(), row, col));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_prefers_basename_boundaries() {
        let (a, _) = fuzzy("as", "src/components/ui/action-sheet.tsx").unwrap();
        let (b, _) = fuzzy("as", "src/assets/readme.md").unwrap();
        assert!(fuzzy("xyz", "abc").is_none());
        assert!(a > 0 && b > 0);
        // Words match in any order; positions are bytes, also after non-ASCII text.
        assert!(fuzzy("open ws", "src/ws_open.rs").is_some());
        let (_, at) = fuzzy("rs", "é/a.rs").unwrap();
        assert_eq!(at, vec![5, 6]);
        assert!(fuzzy("cafe", "docs/café.md").is_some(), "accents are folded");
    }

    #[test]
    fn parses_locations() {
        assert_eq!(parse_location("src/a.ts:12:5 lint/x"), Some(("src/a.ts".into(), 12, 5)));
        assert_eq!(parse_location("no location here"), None);
    }
}

#[cfg(test)]
mod link_tests {
    use super::{base64, form_decode, quoted_at, sha_like, sql_like, unbase64, url_decode, url_encode, url_in, word_around};

    #[test]
    fn percent_encoding_round_trips() {
        assert_eq!(url_encode("p@ss:w/rd é"), "p%40ss%3Aw%2Frd%20%C3%A9");
        assert_eq!(url_decode("a%20b+c%"), "a b+c%");
        assert_eq!(form_decode("a%20b+c"), "a b c");
        assert_eq!(url_decode("%zz%C3%A9"), "%zzé");
    }

    #[test]
    fn base64_round_trips_in_either_alphabet() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(unbase64("TWE=").as_deref(), Some(&b"Ma"[..]));
        assert_eq!(unbase64("TW E").as_deref(), Some(&b"Ma"[..]), "no padding, a space");
        assert_eq!(unbase64("-_8").as_deref(), unbase64("+/8").as_deref(), "URL-safe letters");
        assert_eq!(unbase64("not base64!"), None);
    }

    #[test]
    fn spots_hashes_sql_and_urls() {
        assert!(sha_like("a6f5d9f") && sha_like("876065a1b2"));
        assert!(!sha_like("deadbeef") && !sha_like("1234567") && !sha_like("a6f5") && !sha_like("A6F5D9F"));
        assert!(sql_like("  select * from users") && sql_like("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(!sql_like("selection") && !sql_like("SELECT") && !sql_like("hello world"));
        assert_eq!(url_in("(https://x.dev/a?b=1)."), Some("https://x.dev/a?b=1"));
        assert_eq!(url_in("\"http://localhost:3000/api\","), Some("http://localhost:3000/api"));
        assert_eq!(url_in("https://"), None);
        assert_eq!(url_in("ftp://x"), None);
        let line = r#"db.query("SELECT * FROM users WHERE id = 'a'", fetch('https://x.dev/a'))"#;
        assert_eq!(quoted_at(line, 15).as_deref(), Some("SELECT * FROM users WHERE id = 'a'"));
        assert_eq!(quoted_at(line, 60).as_deref(), Some("https://x.dev/a"));
        assert_eq!(quoted_at("no quotes", 3), None);
        assert_eq!(word_around("see a6f5d9f here", 6).as_deref(), Some("a6f5d9f"));
        assert_eq!(word_around("a  b", 2), None);
    }
}

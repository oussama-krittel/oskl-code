//! Which of a project's files are its documentation: what the Docs tab beside Notes lists. A line
//! of rules each project has its own of: `md`, `md docx docs/**/*.txt !vendor/`, `/^guide-\d+/`.

use regex::Regex;
use std::collections::HashSet;

/// Markdown, until the project says otherwise.
pub const DEFAULT: &str = "md";

/// The kinds a click adds or takes away: what each is called, and its extensions.
pub const KINDS: &[(&str, &[&str])] = &[
    ("Markdown", &["md"]),
    ("MDX", &["mdx"]),
    ("Text", &["txt"]),
    ("Word", &["docx"]),
    ("PDF", &["pdf"]),
    ("Slides", &["pptx"]),
    ("Sheets", &["xlsx", "csv"]),
    ("Pictures", &["png", "jpg", "jpeg", "gif", "webp", "svg"]),
];

#[derive(Clone, Default)]
pub struct Rules {
    text: String,
    /// Lower case, without the dot.
    exts: HashSet<String>,
    paths: Vec<Regex>,
    /// Never listed, whatever the others say.
    not: Vec<Regex>,
    /// A rule that can't be read, as it was written.
    pub wrong: Option<String>,
}

/// The rules of a line, one by one: apart by spaces or commas (not those inside `/…/`).
fn split(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut now = String::new();
    let mut regex = false;
    for c in text.chars() {
        if !regex && (c.is_whitespace() || c == ',') {
            if !now.is_empty() {
                out.push(std::mem::take(&mut now));
            }
            continue;
        }
        // `/` first (or after the `!`) starts one; the next that isn't `\/` ends it.
        if c == '/' && (now.is_empty() || now == "!") {
            regex = true;
        } else if c == '/' && regex && !now.ends_with('\\') {
            regex = false;
        }
        now.push(c);
    }
    if !now.is_empty() {
        out.push(now);
    }
    out
}

/// A pattern (`docs/**/*.txt`, `CHANGELOG*`, `vendor/`) as a regular expression on the path. Without
/// a `/` it's about the name alone; ending with one, about everything in that folder.
fn pattern(p: &str) -> String {
    let folder = p.ends_with('/');
    let p = p.trim_start_matches("./").trim_start_matches('/').trim_end_matches('/');
    let mut out = String::from(if p.contains('/') { "^" } else { "(?:^|/)" });
    let c: Vec<char> = p.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '*' if c.get(i + 1) == Some(&'*') => {
                i += 1;
                if c.get(i + 1) == Some(&'/') {
                    i += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            x => out.push_str(&regex::escape(&x.to_string())),
        }
        i += 1;
    }
    out.push_str(if folder { "/" } else { "$" });
    out
}

impl Rules {
    pub fn new(text: &str) -> Rules {
        let mut r = Rules { text: text.trim().to_string(), ..Rules::default() };
        for rule in split(text) {
            let (not, body) = rule.strip_prefix('!').map_or((false, rule.as_str()), |b| (true, b));
            let ext = body.strip_prefix("*.").or_else(|| body.strip_prefix('.')).unwrap_or(body);
            let written = if body.len() > 2 && body.starts_with('/') && body.ends_with('/') {
                body[1..body.len() - 1].to_string()
            } else if !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                if !not {
                    r.exts.insert(ext.to_lowercase());
                    continue;
                }
                format!("\\.{ext}$")
            } else if body.is_empty() {
                continue;
            } else {
                pattern(body)
            };
            match Regex::new(&format!("(?i){written}")) {
                Ok(re) => if not { &mut r.not } else { &mut r.paths }.push(re),
                Err(_) => r.wrong = Some(rule.clone()),
            }
        }
        r
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether a file is listed, by its path from the project's folder.
    pub fn keeps(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').is_some_and(|(_, e)| self.exts.contains(e) || self.exts.contains(&e.to_lowercase()));
        (ext || self.paths.iter().any(|p| p.is_match(path))) && !self.not.iter().any(|p| p.is_match(path))
    }

    /// Whether a kind is listed.
    pub fn has(&self, exts: &[&str]) -> bool {
        exts.iter().all(|e| self.exts.contains(*e))
    }

    /// The line with a kind added, or taken away.
    pub fn toggled(&self, exts: &[&str]) -> String {
        let on = self.has(exts);
        let mut all = split(&self.text);
        all.retain(|r| !exts.iter().any(|e| [format!("*.{e}"), format!(".{e}"), e.to_string()].contains(&r.to_lowercase())));
        if !on {
            // Kinds first, patterns after them.
            let at = all.iter().take_while(|r| r.chars().all(|c| c.is_ascii_alphanumeric())).count();
            all.splice(at..at, exts.iter().map(|e| e.to_string()));
        }
        all.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_rules_says_which_files_are_docs() {
        let kept = |rules: &str| -> Vec<&'static str> {
            let r = Rules::new(rules);
            ["README.md", "docs/a.MD", "docs/deep/b.txt", "src/main.rs", "vendor/x/README.md", "guide-12.adoc", "CHANGELOG"].into_iter().filter(|f| r.keeps(f)).collect()
        };
        assert_eq!(kept(DEFAULT), ["README.md", "docs/a.MD", "vendor/x/README.md"]);
        assert_eq!([kept("*.md"), kept(".md")], [kept("md"), kept("md")], "written any way");
        assert_eq!(kept("md, !vendor/"), ["README.md", "docs/a.MD"]);
        assert_eq!(kept("docs/**/*.txt CHANGELOG*"), ["docs/deep/b.txt", "CHANGELOG"]);
        assert_eq!(kept("docs/"), ["docs/a.MD", "docs/deep/b.txt"], "a folder: all of it");
        assert_eq!(kept("docs/*.md"), ["docs/a.MD"], "one star stays in its folder");
        assert_eq!(kept(r"/^guide-\d+/ !txt"), ["guide-12.adoc"]);
        assert_eq!(kept("/(a|b)\\.(md|txt)$/"), ["docs/a.MD", "docs/deep/b.txt"]);
        assert_eq!(kept(""), Vec::<&str>::new());
        let r = Rules::new("md /(/");
        assert!(r.wrong.as_deref() == Some("/(/") && r.keeps("a.md"), "one that can't be read says so, the others go on");
    }

    #[test]
    fn kinds_go_in_and_out_of_the_line() {
        let r = Rules::new("md docs/**/*.txt");
        assert!(r.has(&["md"]) && !r.has(&["xlsx", "csv"]));
        assert_eq!(r.toggled(&["xlsx", "csv"]), "md xlsx csv docs/**/*.txt");
        assert_eq!(Rules::new("*.md docx").toggled(&["md"]), "docx");
    }
}

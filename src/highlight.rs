//! Syntax highlighting with tree-sitter. Produces per-line spans in char columns.

use gpui::Hsla;
use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};


/// Capture names we color, in priority order of specificity.
const NAMES: &[&str] = &[
    "attribute", "boolean", "comment", "constant", "constant.builtin", "constructor", "embedded", "escape",
    "function", "function.builtin", "function.method", "keyword", "label", "module", "number", "operator",
    "property", "punctuation", "punctuation.bracket", "punctuation.delimiter", "punctuation.special", "string",
    "string.special", "tag", "type", "type.builtin", "variable", "variable.builtin", "variable.parameter",
    "character", "namespace", "field", "method", "text.title", "text.uri", "text.literal",
];

/// The index a color's name has (for what is colored without a grammar).
pub fn index(name: &str) -> u8 {
    NAMES.iter().position(|x| *x == name).unwrap_or(0) as u8
}

/// The capture name of a span's index (`comment`, `string`, `function.method`…).
pub fn name(ix: u8) -> &'static str {
    NAMES.get(ix as usize).copied().unwrap_or("")
}

/// Span indexes from here on are CSV columns (their colors cycle).
pub const COLUMN_BASE: u8 = 200;
const COLUMN_COLORS: usize = 10;

/// A CSV column's color: the theme's own syntax colors, in turn.
pub fn column_color(col: usize) -> Hsla {
    use crate::theme::Syntax::*;
    const ORDER: [crate::theme::Syntax; COLUMN_COLORS] = [Keyword, String, Number, Function, Type, Property, Builtin, Attribute, StringSpecial, Param];
    crate::theme::syntax(ORDER[col % COLUMN_COLORS])
}

pub fn color(ix: u8) -> Hsla {
    if ix >= COLUMN_BASE {
        return column_color((ix - COLUMN_BASE) as usize);
    }
    let name = NAMES.get(ix as usize).copied().unwrap_or("");
    let base = name.split('.').next().unwrap_or("");
    use crate::theme::Syntax::*;
    crate::theme::syntax(match (name, base) {
        ("comment", _) => Comment,
        ("variable.builtin", _) | ("constant.builtin", _) => Builtin,
        ("variable.parameter", _) => Param,
        ("function.builtin", _) => FnBuiltin,
        ("punctuation.special", _) => PunctSpecial,
        ("string.special", _) | ("escape", _) => StringSpecial,
        ("type.builtin", _) => Builtin,
        (_, "keyword") => Keyword,
        (_, "string") | (_, "character") | (_, "text") => String,
        (_, "number") | (_, "boolean") | (_, "constant") => Number,
        (_, "function") | (_, "method") => Function,
        (_, "type") | (_, "constructor") | (_, "module") | (_, "namespace") => Type,
        (_, "property") | (_, "field") | (_, "tag") | (_, "label") => Property,
        (_, "attribute") => Attribute,
        (_, "operator") => Operator,
        (_, "punctuation") => Punct,
        _ => Plain,
    })
}

pub fn is_comment(ix: u8) -> bool {
    NAMES.get(ix as usize) == Some(&"comment")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    TypeScript,
    Tsx,
    JavaScript,
    Json,
    Css,
    Html,
    Rust,
    Python,
    Go,
    Bash,
    Yaml,
    Toml,
    Terraform,
    /// Comma (or semicolon…) and tab separated values: each column in its own color.
    Csv,
    Tsv,
    /// SQL (keywords, strings, numbers, comments, functions): colored by a small lexer.
    Sql,
    /// SQL Server's SQL: [bracketed names] too.
    Tsql,
    Java,
    C,
    /// C++, and headers (`.h` too: C++'s grammar reads C headers as well).
    Cpp,
    /// Markdown: colored by a line reader, no grammar.
    Markdown,
    /// Colored by `dockerfile`, which also checks it.
    Dockerfile,
    /// `.dockerignore`.
    DockerIgnore,
    CSharp,
    /// With the HTML around it.
    Php,
    Ruby,
    Swift,
    Kotlin,
}

pub fn detect(path: &Path) -> Option<Lang> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if crate::dockerfile::is_file(path) {
        return Some(Lang::Dockerfile);
    }
    Some(match ext.as_str() {
        "ts" | "mts" | "cts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
        "json" | "jsonc" | "json5" => Lang::Json,
        "css" | "scss" | "less" => Lang::Css,
        "html" | "htm" | "vue" | "svelte" => Lang::Html,
        "rs" => Lang::Rust,
        "py" | "pyi" => Lang::Python,
        "go" => Lang::Go,
        "sh" | "bash" | "zsh" => Lang::Bash,
        "yml" | "yaml" => Lang::Yaml,
        "toml" => Lang::Toml,
        "csv" => Lang::Csv,
        "tsv" | "tab" => Lang::Tsv,
        "sql" | "psql" | "pgsql" => Lang::Sql,
        "tsql" => Lang::Tsql,
        "tf" | "tfvars" | "hcl" | "tftest" => Lang::Terraform,
        "java" => Lang::Java,
        "cs" | "csx" => Lang::CSharp,
        "php" | "phtml" | "php5" | "php7" | "php8" => Lang::Php,
        "rb" | "rake" | "gemspec" | "podspec" | "ru" | "rbi" => Lang::Ruby,
        "swift" => Lang::Swift,
        "kt" | "kts" => Lang::Kotlin,
        "c" => Lang::C,
        "md" | "markdown" | "mdx" => Lang::Markdown,
        "h" | "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "tpp" | "inl" | "ino" => Lang::Cpp,
        _ if name == ".zshrc" || name == ".bashrc" || name.ends_with(".env") || name == ".envrc" => Lang::Bash,
        _ if name == "cargo.lock" => Lang::Toml,
        _ if matches!(name.as_str(), "gemfile" | "rakefile" | "podfile" | "brewfile" | "vagrantfile" | "fastfile" | "appfile") => Lang::Ruby,
        _ if name.ends_with(".dockerignore") || name.ends_with(".containerignore") => Lang::DockerIgnore,
        _ => return None,
    })
}

fn build(lang: Lang) -> Option<HighlightConfiguration> {
    use tree_sitter_javascript as js;
    let (language, highlights, injections): (tree_sitter::Language, String, &str) = match lang {
        Lang::TypeScript => (
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            format!("{}\n{}", tree_sitter_typescript::HIGHLIGHTS_QUERY, js::HIGHLIGHT_QUERY),
            "",
        ),
        Lang::Tsx => (
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            format!("{}\n{}\n{}", tree_sitter_typescript::HIGHLIGHTS_QUERY, js::JSX_HIGHLIGHT_QUERY, js::HIGHLIGHT_QUERY),
            "",
        ),
        Lang::JavaScript => (js::LANGUAGE.into(), format!("{}\n{}", js::JSX_HIGHLIGHT_QUERY, js::HIGHLIGHT_QUERY), ""),
        Lang::Json => (tree_sitter_json::LANGUAGE.into(), tree_sitter_json::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Css => (tree_sitter_css::LANGUAGE.into(), tree_sitter_css::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Html => (tree_sitter_html::LANGUAGE.into(), tree_sitter_html::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Rust => (tree_sitter_rust::LANGUAGE.into(), tree_sitter_rust::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Python => (tree_sitter_python::LANGUAGE.into(), tree_sitter_python::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Go => (tree_sitter_go::LANGUAGE.into(), tree_sitter_go::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Bash => (tree_sitter_bash::LANGUAGE.into(), tree_sitter_bash::HIGHLIGHT_QUERY.into(), ""),
        Lang::Yaml => (tree_sitter_yaml::LANGUAGE.into(), tree_sitter_yaml::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Toml => (tree_sitter_toml_ng::LANGUAGE.into(), tree_sitter_toml_ng::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Terraform => (tree_sitter_hcl::LANGUAGE.into(), include_str!("hcl_highlights.scm").into(), ""),
        // Colored by `columns`, not tree-sitter.
        Lang::Csv | Lang::Tsv | Lang::Sql | Lang::Tsql | Lang::Markdown | Lang::Dockerfile | Lang::DockerIgnore => return None,
        Lang::Java => (tree_sitter_java::LANGUAGE.into(), tree_sitter_java::HIGHLIGHTS_QUERY.into(), ""),
        Lang::C => (tree_sitter_c::LANGUAGE.into(), tree_sitter_c::HIGHLIGHT_QUERY.into(), ""),
        // C++'s own query adds to C's (as editors that use these grammars do).
        Lang::Cpp => (tree_sitter_cpp::LANGUAGE.into(), format!("{}\n{}", tree_sitter_cpp::HIGHLIGHT_QUERY, tree_sitter_c::HIGHLIGHT_QUERY), ""),
        Lang::CSharp => (tree_sitter_c_sharp::LANGUAGE.into(), tree_sitter_c_sharp::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Php => (tree_sitter_php::LANGUAGE_PHP.into(), tree_sitter_php::HIGHLIGHTS_QUERY.into(), "((text) @injection.content (#set! injection.language \"html\") (#set! injection.combined))"),
        Lang::Ruby => (tree_sitter_ruby::LANGUAGE.into(), tree_sitter_ruby::HIGHLIGHTS_QUERY.into(), ""),
        Lang::Swift => {
            // Its finer names, as the ones here: a `keyword.function` is a keyword, a member a property.
            let q = regex::Regex::new(r"@keyword\.[a-z.]+").ok()?.replace_all(tree_sitter_swift::HIGHLIGHTS_QUERY, "@keyword").replace(" @spell", "").replace("@variable.member", "@property").replace("@string.escape", "@escape");
            (tree_sitter_swift::LANGUAGE.into(), q, "")
        }
        Lang::Kotlin => (tree_sitter_kotlin_ng::LANGUAGE.into(), include_str!("kotlin_highlights.scm").into(), ""),
    };
    let mut config = HighlightConfiguration::new(language, format!("{lang:?}"), &highlights, injections, "").ok()?;
    config.configure(NAMES);
    Some(config)
}

fn config(lang: Lang) -> Option<&'static HighlightConfiguration> {
    // One per language (room for a few more).
    static CONFIGS: [OnceLock<Option<HighlightConfiguration>>; 32] = [const { OnceLock::new() }; 32];
    CONFIGS[lang as usize].get_or_init(|| build(lang)).as_ref()
}

/// Spans per line: (char column range, highlight index).
pub type LineSpans = Vec<Vec<(Range<usize>, u8)>>;

pub fn highlight(lang: Lang, text: &str) -> Option<LineSpans> {
    match lang {
        Lang::Csv => return Some(columns(text, crate::table::separator(std::path::Path::new("x.csv"), text.lines().next().unwrap_or("")))),
        Lang::Tsv => return Some(columns(text, b'\t')),
        Lang::Sql => return Some(sql(text, false)),
        Lang::Tsql => return Some(sql(text, true)),
        Lang::Markdown => return Some(markdown(text)),
        Lang::Dockerfile => return Some(crate::dockerfile::highlight(text)),
        Lang::DockerIgnore => return Some(crate::dockerfile::highlight_ignore(text)),
        _ => {}
    }
    let config = config(lang)?;
    let mut highlighter = Highlighter::new();
    let events = highlighter.highlight(config, text.as_bytes(), None, None, |inside| if lang == Lang::Php && inside == "html" { self::config(Lang::Html) } else { None }).ok()?;

    // Byte offset of each line start, to split spans per line.
    let mut line_starts = vec![0];
    line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let mut out: LineSpans = vec![Vec::new(); line_starts.len()];
    let mut stack: Vec<u8> = Vec::new();
    for event in events {
        match event.ok()? {
            HighlightEvent::HighlightStart(h) => stack.push(h.0 as u8),
            HighlightEvent::HighlightEnd => {
                stack.pop();
            }
            HighlightEvent::Source { start, end } => {
                let Some(&h) = stack.last() else { continue };
                let mut line = line_starts.partition_point(|&s| s <= start) - 1;
                let mut pos = start;
                while pos < end && line < line_starts.len() {
                    let line_start = line_starts[line];
                    let line_end = line_starts.get(line + 1).map(|e| e - 1).unwrap_or(text.len());
                    let seg_end = end.min(line_end);
                    if seg_end > pos {
                        let lt = &text[line_start..line_end];
                        let c0 = lt[..pos - line_start].chars().count();
                        let c1 = c0 + lt[pos - line_start..seg_end - line_start].chars().count();
                        out[line].push((c0..c1, h));
                    }
                    line += 1;
                    pos = line_starts.get(line).copied().unwrap_or(end);
                }
            }
        }
    }
    Some(out)
}

/// SQL's reserved words (and common types), upper case.
pub const SQL_KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "IN", "IS", "NULL", "LIKE", "ILIKE", "BETWEEN", "EXISTS", "AS", "ON", "JOIN", "INNER", "LEFT", "RIGHT", "FULL",
    "OUTER", "CROSS", "NATURAL", "USING", "GROUP", "BY", "ORDER", "ASC", "DESC", "NULLS", "FIRST", "LAST", "HAVING", "LIMIT", "OFFSET", "FETCH", "NEXT", "ROWS",
    "ONLY", "TOP", "DISTINCT", "ALL", "ANY", "SOME", "UNION", "INTERSECT", "EXCEPT", "INSERT", "INTO", "VALUES", "DEFAULT", "UPDATE", "SET", "DELETE", "RETURNING",
    "OUTPUT", "MERGE", "MATCHED", "THEN", "WHEN", "CASE", "ELSE", "END", "WITH", "RECURSIVE", "CREATE", "ALTER", "DROP", "TRUNCATE", "TABLE", "VIEW", "INDEX",
    "UNIQUE", "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "CONSTRAINT", "CHECK", "COLUMN", "ADD", "RENAME", "TO", "SCHEMA", "DATABASE", "SEQUENCE", "IF",
    "CASCADE", "RESTRICT", "BEGIN", "COMMIT", "ROLLBACK", "TRANSACTION", "GRANT", "REVOKE", "EXPLAIN", "ANALYZE", "VACUUM", "OVER", "PARTITION", "WINDOW",
    "TRUE", "FALSE", "INTEGER", "INT", "BIGINT", "SMALLINT", "SERIAL", "BIGSERIAL", "TEXT", "VARCHAR", "NVARCHAR", "CHAR", "BOOLEAN", "BOOL", "DATE", "TIME",
    "TIMESTAMP", "TIMESTAMPTZ", "INTERVAL", "NUMERIC", "DECIMAL", "REAL", "FLOAT", "DOUBLE", "PRECISION", "JSON", "JSONB", "UUID", "BYTEA", "ARRAY", "GO", "DECLARE",
    "EXEC", "PROCEDURE", "FUNCTION", "RETURNS", "LANGUAGE", "TRIGGER", "FOR", "EACH", "ROW", "LATERAL", "ILIKE", "SIMILAR", "COLLATE", "CAST",
];

/// Colors SQL: keywords, 'strings', numbers, -- and /* */ comments, "quoted names", and names
/// called like functions.
/// `tsql`: SQL Server's dialect, where [brackets] quote names (elsewhere, PostgreSQL's
/// $$ … $$ / $tag$ … $tag$ strings).
fn sql(text: &str, tsql: bool) -> LineSpans {
    let idx = |n: &str| NAMES.iter().position(|x| *x == n).unwrap_or(0) as u8;
    let (kw, string, number, comment, func, prop, op) = (idx("keyword"), idx("string"), idx("number"), idx("comment"), idx("function"), idx("property"), idx("operator"));
    let mut out: LineSpans = Vec::new();
    let mut in_block = false;
    // Inside a dollar-quoted string: its tag ("$$", "$body$").
    let mut in_dollar: Option<Vec<char>> = None;
    let ends_at = |c: &[char], from: usize, tag: &[char]| (from..c.len().saturating_sub(tag.len() - 1)).find(|&j| c[j..].starts_with(tag));
    for line in text.split('\n') {
        let c: Vec<char> = line.chars().collect();
        let mut row = Vec::new();
        let mut i = 0;
        if let Some(tag) = in_dollar.clone() {
            match ends_at(&c, 0, &tag) {
                Some(j) => {
                    row.push((0..j + tag.len(), string));
                    i = j + tag.len();
                    in_dollar = None;
                }
                None => {
                    row.push((0..c.len(), string));
                    out.push(row);
                    continue;
                }
            }
        }
        if in_block {
            match line.find("*/") {
                Some(b) => {
                    let end = line[..b + 2].chars().count();
                    row.push((0..end, comment));
                    i = end;
                    in_block = false;
                }
                None => {
                    row.push((0..c.len(), comment));
                    out.push(row);
                    continue;
                }
            }
        }
        while i < c.len() {
            let ch = c[i];
            let start = i;
            if ch == '-' && c.get(i + 1) == Some(&'-') {
                row.push((i..c.len(), comment));
                break;
            } else if ch == '/' && c.get(i + 1) == Some(&'*') {
                let mut j = i + 2;
                while j + 1 < c.len() && !(c[j] == '*' && c[j + 1] == '/') {
                    j += 1;
                }
                if j + 1 < c.len() {
                    row.push((i..j + 2, comment));
                    i = j + 2;
                } else {
                    row.push((i..c.len(), comment));
                    in_block = true;
                    break;
                }
            } else if ch == '$' && !tsql && let Some(len) = c[i + 1..].iter().position(|x| *x == '$').filter(|n| c[i + 1..i + 1 + n].iter().all(|x| x.is_alphanumeric() || *x == '_') && !c.get(i + 1).is_some_and(|x| x.is_ascii_digit())) {
                // $$ … $$ or $tag$ … $tag$ (perhaps over several lines).
                let tag: Vec<char> = c[i..i + len + 2].to_vec();
                match ends_at(&c, i + tag.len(), &tag) {
                    Some(j) => {
                        row.push((i..j + tag.len(), string));
                        i = j + tag.len();
                    }
                    None => {
                        row.push((i..c.len(), string));
                        in_dollar = Some(tag);
                        break;
                    }
                }
            } else if ch == '\'' || ch == '"' || ch == '`' || (ch == '[' && tsql) {
                let close = if ch == '[' { ']' } else { ch };
                let mut j = i + 1;
                while j < c.len() && c[j] != close {
                    j += 1;
                }
                i = (j + 1).min(c.len());
                row.push((start..i, if ch == '\'' { string } else { prop }));
            } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.') {
                    i += 1;
                }
                row.push((start..i, number));
            } else if ch.is_alphabetic() || ch == '_' || ch == '@' || ch == '$' {
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$' || c[i] == '@') {
                    i += 1;
                }
                let word: String = c[start..i].iter().collect::<String>().to_uppercase();
                let mut k = i;
                while k < c.len() && c[k] == ' ' {
                    k += 1;
                }
                if SQL_KEYWORDS.contains(&word.as_str()) {
                    row.push((start..i, kw));
                } else if c.get(k) == Some(&'(') {
                    row.push((start..i, func));
                }
            } else {
                if "=<>!+-*/%|&".contains(ch) {
                    row.push((i..i + 1, op));
                }
                i += 1;
            }
        }
        out.push(row);
    }
    out
}

/// Colors a delimited file's columns (quoted fields, even over several lines, stay one
/// column). Huge files are colored up to a point, so the colors cost little memory.
fn columns(text: &str, sep: u8) -> LineSpans {
    const MAX_SPANS: usize = 400_000;
    let delim = NAMES.iter().position(|n| *n == "punctuation.delimiter").unwrap_or(0) as u8;
    let mut out: LineSpans = Vec::new();
    let (mut col, mut quoted, mut spans) = (0usize, false, 0usize);
    for line in text.split('\n') {
        let mut row = Vec::new();
        if spans < MAX_SPANS {
            let (mut start, mut c) = (0usize, 0usize);
            for ch in line.chars() {
                if ch == '"' {
                    quoted = !quoted;
                } else if ch as u32 == sep as u32 && !quoted {
                    if c > start {
                        row.push((start..c, COLUMN_BASE + (col % COLUMN_COLORS) as u8));
                    }
                    row.push((c..c + 1, delim));
                    col += 1;
                    start = c + 1;
                }
                c += 1;
            }
            if c > start {
                row.push((start..c, COLUMN_BASE + (col % COLUMN_COLORS) as u8));
            }
            spans += row.len();
        }
        if !quoted {
            col = 0;
        }
        out.push(row);
    }
    out
}

/// What each mark of Markdown is colored as (indexes into `NAMES`).
struct MdColors {
    head: u8,
    bold: u8,
    italic: u8,
    code: u8,
    link: u8,
    url: u8,
    mark: u8,
    quote: u8,
    task: u8,
    fence: u8,
}

/// Colors Markdown line by line: headings, `code`, **bold**, *italic*, [links](url), list and quote
/// marks, fenced code (nothing inside it is read as Markdown) and front matter. No grammar: it
/// stays quick on big files, and a mark that isn't closed just isn't colored.
fn markdown(text: &str) -> LineSpans {
    // Past this a line's inline marks aren't read (a minified paste costs nothing).
    const MAX_INLINE: usize = 2000;
    let idx = |n: &str| NAMES.iter().position(|x| *x == n).unwrap_or(0) as u8;
    let m = MdColors {
        head: idx("keyword"),
        bold: idx("type"),
        italic: idx("constant.builtin"),
        code: idx("string"),
        link: idx("function"),
        url: idx("attribute"),
        mark: idx("punctuation.special"),
        quote: idx("comment"),
        task: idx("number"),
        fence: idx("punctuation.delimiter"),
    };
    let mut out: LineSpans = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    // Front matter needs its closing line; without one a leading `---` is a rule.
    let has_front = text.starts_with("---") && text.lines().skip(1).any(|l| matches!(l.trim_end(), "---" | "..."));
    let mut front = false;
    for (n, line) in text.split('\n').enumerate() {
        let c: Vec<char> = line.chars().collect();
        let len = c.len();
        let whole = |h: u8| if len == 0 { Vec::new() } else { vec![(0..len, h)] };
        let t = c.iter().position(|ch| !matches!(ch, ' ' | '\t')).unwrap_or(len);
        let rest = line.trim();
        if (n == 0 && has_front && rest == "---") || front {
            front = n == 0 || !matches!(rest, "---" | "...");
            out.push(whole(m.quote));
            continue;
        }
        if let Some((ch, run)) = fence {
            let closes = t < len && c[t..].iter().take_while(|x| **x == ch).count() >= run && c[t..].iter().all(|x| *x == ch || *x == ' ');
            if closes {
                fence = None;
            }
            out.push(whole(if closes { m.fence } else { m.code }));
            continue;
        }
        if t < len && matches!(c[t], '`' | '~') {
            let run = c[t..].iter().take_while(|x| **x == c[t]).count();
            // A backtick fence's info string has no backtick (else it's `code` in a line).
            if run >= 3 && (c[t] == '~' || !c[t + run..].contains(&'`')) {
                fence = Some((c[t], run));
                out.push(whole(m.fence));
                continue;
            }
        }
        let hashes = c[t..].iter().take_while(|x| **x == '#').count();
        if t < 4 && (1..=6).contains(&hashes) && c.get(t + hashes).is_none_or(|x| *x == ' ') {
            out.push(whole(m.head));
            continue;
        }
        let bare: Vec<char> = rest.chars().filter(|x| *x != ' ').collect();
        if bare.len() >= 3 && matches!(bare[0], '-' | '*' | '_') && bare.iter().all(|x| *x == bare[0]) {
            out.push(whole(m.mark));
            continue;
        }
        let mut row = Vec::new();
        // `> ` marks (nested ones too), then a list mark and its checkbox.
        let mut at = t;
        while c.get(at) == Some(&'>') {
            row.push((at..at + 1, m.mark));
            at += 1;
            while c.get(at) == Some(&' ') {
                at += 1;
            }
        }
        let quoted = at > t;
        let digits = c[at.min(len)..].iter().take_while(|x| x.is_ascii_digit()).count();
        let bullet = c.get(at).is_some_and(|x| matches!(x, '-' | '*' | '+')) && c.get(at + 1) == Some(&' ');
        let numbered = digits > 0 && digits < 10 && matches!(c.get(at + digits), Some('.' | ')')) && c.get(at + digits + 1) == Some(&' ');
        if bullet || numbered {
            let end = at + if bullet { 1 } else { digits + 1 };
            row.push((at..end, m.mark));
            at = end;
            while c.get(at) == Some(&' ') {
                at += 1;
            }
            if bullet && c.get(at) == Some(&'[') && matches!(c.get(at + 1), Some(' ' | 'x' | 'X')) && c.get(at + 2) == Some(&']') && c.get(at + 3).is_none_or(|x| *x == ' ') {
                row.push((at..at + 3, m.task));
                at += 3;
            }
        }
        let found = if len <= MAX_INLINE { inline(&c, at, &m) } else { Vec::new() };
        // Quoted text reads as a comment where nothing else colors it.
        if quoted {
            let mut end = at;
            for (r, h) in found {
                if r.start > end {
                    row.push((end..r.start, m.quote));
                }
                end = r.end;
                row.push((r, h));
            }
            if end < len {
                row.push((end..len, m.quote));
            }
        } else {
            row.extend(found);
        }
        out.push(row);
    }
    out
}

/// The inline marks of a line from `from`, in order and never overlapping.
fn inline(c: &[char], from: usize, m: &MdColors) -> Vec<(Range<usize>, u8)> {
    let len = c.len();
    // The first `pat` at or after `i` that isn't escaped.
    let find = |pat: &[char], i: usize| (i..(len + 1).saturating_sub(pat.len())).find(|&j| c[j..].starts_with(pat) && (j == 0 || c[j - 1] != '\\'));
    let word = |i: usize| c.get(i).is_some_and(|x| x.is_alphanumeric());
    let mut out = Vec::new();
    let mut i = from;
    while i < len {
        let ch = c[i];
        let mut hit: Vec<(Range<usize>, u8)> = Vec::new();
        match ch {
            '\\' => {
                i += 2;
                continue;
            }
            '`' => {
                let run = c[i..].iter().take_while(|x| **x == '`').count();
                match find(&vec!['`'; run], i + run) {
                    Some(j) => hit.push((i..j + run, m.code)),
                    None => {
                        i += run;
                        continue;
                    }
                }
            }
            '*' | '_' => {
                let double = c.get(i + 1) == Some(&ch);
                let mark = if double { vec![ch; 2] } else { vec![ch] };
                // `snake_case` and `2 * 3` aren't emphasis: it opens before a word and closes after one.
                let opens = c.get(i + mark.len()).is_some_and(|x| !x.is_whitespace()) && !(ch == '_' && i > from && word(i - 1));
                let close = (i + mark.len() + 1..len).find(|&j| c[j..].starts_with(&mark) && !c[j - 1].is_whitespace() && c[j - 1] != '\\' && !(ch == '_' && word(j + mark.len())) && (double || c.get(j + 1) != Some(&ch)));
                match close.filter(|_| opens) {
                    Some(j) => hit.push((i..j + mark.len(), if double { m.bold } else { m.italic })),
                    None => {
                        i += mark.len();
                        continue;
                    }
                }
            }
            '[' | '!' => {
                let open = if ch == '!' { i + 1 } else { i };
                if c.get(open) == Some(&'[')
                    && let Some(j) = find(&[']'], open + 1)
                    && c.get(j + 1) == Some(&'(')
                    && let Some(k) = find(&[')'], j + 2)
                {
                    hit = vec![(i..j + 1, m.link), (j + 1..k + 1, m.url)];
                } else {
                    i += 1;
                    continue;
                }
            }
            'h' if !(i > 0 && word(i - 1)) && (c[i..].starts_with(&['h', 't', 't', 'p', ':', '/', '/']) || c[i..].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/'])) => {
                let mut j = i;
                while j < len && !c[j].is_whitespace() && !matches!(c[j], '<' | '>' | ')') {
                    j += 1;
                }
                while j > i && matches!(c[j - 1], '.' | ',' | ';' | ':' | '!' | '?') {
                    j -= 1;
                }
                hit.push((i..j, m.url));
            }
            _ => {
                i += 1;
                continue;
            }
        }
        i = hit.last().map_or(i + 1, |(r, _)| r.end);
        out.extend(hit);
    }
    out
}

/// The tree-sitter grammar a language is read with (None: read by a lexer, or no grammar).
pub fn grammar(lang: Lang) -> Option<tree_sitter::Language> {
    Some(match lang {
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::Json => tree_sitter_json::LANGUAGE.into(),
        Lang::Css => tree_sitter_css::LANGUAGE.into(),
        Lang::Html => tree_sitter_html::LANGUAGE.into(),
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
        Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
        Lang::Yaml => tree_sitter_yaml::LANGUAGE.into(),
        Lang::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
        Lang::Terraform => tree_sitter_hcl::LANGUAGE.into(),
        Lang::Java => tree_sitter_java::LANGUAGE.into(),
        Lang::C => tree_sitter_c::LANGUAGE.into(),
        Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        Lang::Php => tree_sitter_php::LANGUAGE_PHP.into(),
        Lang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
        Lang::Swift => tree_sitter_swift::LANGUAGE.into(),
        Lang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        Lang::Csv | Lang::Tsv | Lang::Sql | Lang::Tsql | Lang::Markdown | Lang::Dockerfile | Lang::DockerIgnore => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sql_is_colored() {
        let names = |l: &Vec<(std::ops::Range<usize>, u8)>, text: &str| -> Vec<(String, &'static str)> {
            let c: Vec<char> = text.chars().collect();
            l.iter().map(|(r, h)| (c[r.clone()].iter().collect(), super::NAMES[*h as usize])).collect()
        };
        let text = "SELECT count(*) FROM \"users\" WHERE name = 'a''b' AND n > 2 -- note\n/* one\ntwo */ select 1";
        let s = super::sql(text, false);
        let lines: Vec<&str> = text.split('\n').collect();
        let first = names(&s[0], lines[0]);
        assert_eq!(first[0], ("SELECT".to_string(), "keyword"));
        assert!(first.contains(&("count".to_string(), "function")));
        assert!(first.contains(&("\"users\"".to_string(), "property")));
        assert!(first.contains(&("2".to_string(), "number")));
        assert!(first.contains(&("-- note".to_string(), "comment")));
        assert_eq!(names(&s[1], lines[1]), [("/* one".to_string(), "comment")]);
        let third = names(&s[2], lines[2]);
        assert_eq!(third[0], ("two */".to_string(), "comment"));
        assert_eq!(third[1], ("select".to_string(), "keyword"), "lower case too");
    }

    #[test]
    fn sql_dialects_quote_their_way() {
        let names = |l: &Vec<(std::ops::Range<usize>, u8)>, text: &str| -> Vec<(String, &'static str)> {
            let c: Vec<char> = text.chars().collect();
            l.iter().map(|(r, h)| (c[r.clone()].iter().collect(), super::NAMES[*h as usize])).collect()
        };
        // PostgreSQL: an array index isn't a name; $$ strings, over lines.
        let pg = "select tags[1] from t; do $$ begin\nraise 'x'; end $$;";
        let s = super::sql(pg, false);
        let first = names(&s[0], pg.lines().next().unwrap());
        assert!(first.contains(&("1".to_string(), "number")), "{first:?}");
        assert!(first.iter().any(|(t, n)| t.starts_with("$$ begin") && *n == "string"), "{first:?}");
        assert_eq!(names(&s[1], "raise 'x'; end $$;")[0], ("raise 'x'; end $$".to_string(), "string"));
        // SQL Server: [names].
        let ms = "select [order] from t";
        assert!(names(&super::sql(ms, true)[0], ms).contains(&("[order]".to_string(), "property")));
    }

    #[test]
    fn csv_columns_take_turns_in_colors() {
        let s = super::columns("a,b,\"c,d\"\nx;y", b',');
        let cols: Vec<u8> = s[0].iter().map(|(_, h)| *h).filter(|h| *h >= super::COLUMN_BASE).collect();
        assert_eq!(cols, [200, 201, 202], "the quoted comma stays in its column");
        assert_eq!(s[1].len(), 1, "a new line starts at the first column again");
    }

    use super::{Lang, highlight, is_comment};

    #[test]
    fn highlights_typescript() {
        let spans = highlight(Lang::TypeScript, "// hi\nconst x: number = 1;\n").expect("ts query compiles");
        assert!(spans[0].iter().any(|(_, h)| is_comment(*h)));
        assert!(!spans[1].is_empty());
    }

    #[test]
    fn highlights_terraform() {
        let src = "# note\nresource \"aws_s3_bucket\" \"logs\" {\n  bucket = \"logs-${var.env}\"\n  count  = 2\n}\n";
        let spans = highlight(Lang::Terraform, src).expect("hcl query compiles");
        let name_at = |row: usize, col: usize| spans[row].iter().find(|(r, _)| r.contains(&col)).map(|(_, h)| super::name(*h));
        assert_eq!(name_at(0, 0), Some("comment"));
        assert_eq!(name_at(1, 0), Some("keyword"), "block type");
        assert_eq!(name_at(1, 10), Some("type"), "block label");
        assert_eq!(name_at(2, 2), Some("property"), "attribute name");
        assert_eq!(name_at(2, 12), Some("string"));
        assert_eq!(name_at(2, 19), Some("variable.builtin"), "var in an interpolation");
        assert_eq!(name_at(3, 11), Some("number"));
        let map = highlight(Lang::Terraform, "tags = { Name = var.x }\n").unwrap();
        assert_eq!(map[0].iter().find(|(r, _)| r.contains(&9)).map(|(_, h)| super::name(*h)), Some("property"), "map keys");
    }

    #[test]
    fn all_languages_compile() {
        for lang in [Lang::Tsx, Lang::JavaScript, Lang::Json, Lang::Css, Lang::Html, Lang::Rust, Lang::Python, Lang::Go, Lang::Bash, Lang::Yaml, Lang::Toml, Lang::Terraform, Lang::Java, Lang::CSharp, Lang::Php, Lang::Ruby, Lang::Swift, Lang::Kotlin] {
            assert!(highlight(lang, "x").is_some(), "{lang:?} failed to build");
        }
    }

    /// The color's name on each word looked for (its first occurrence).
    fn colors(lang: Lang, text: &str, words: &[&str]) -> Vec<&'static str> {
        let spans = highlight(lang, text).unwrap();
        words
            .iter()
            .map(|w| {
                let (row, line) = text.lines().enumerate().find(|(_, l)| l.contains(w)).unwrap_or_else(|| panic!("{w}"));
                let col = line[..line.find(w).unwrap()].chars().count();
                spans[row].iter().rfind(|(r, _)| r.contains(&col)).map_or("", |(_, h)| super::name(*h))
            })
            .collect()
    }

    #[test]
    fn the_newer_languages_are_colored() {
        let kt = "package shop.books\n\n// Shelves\n@Serializable\ndata class Book(val title: String, val price: Int = 12)\n\nfun total(books: List<Book>): Int {\n    val found = books.filter { it.price > 0 }\n    println(\"All: ${found.size}\")\n    return if (found.isEmpty()) 0 else 1\n}\n";
        assert_eq!(
            colors(Lang::Kotlin, kt, &["package", "// Shelves", "@Serializable", "data", "Book(", "title", "String", "12", "total", "filter", "it.", "\"All", "${", "return", "println"]),
            ["keyword", "comment", "attribute", "keyword", "type", "property", "type", "number", "function", "function.method", "variable.builtin", "string", "punctuation.special", "keyword", "function"]
        );
        let cs = "using System;\n// All of them\npublic class Shelf\n{\n    public int Count(string name) { return 3; }\n    string s = \"x\";\n}\n";
        assert_eq!(colors(Lang::CSharp, cs, &["using", "// All", "class", "Shelf", "Count", "3", "\"x"]), ["keyword", "comment", "keyword", "type", "function", "number", "string"]);
        let rb = "# Shelves\nclass Shelf\n  def count(name)\n    \"#{name}\"\n  end\nend\n";
        assert_eq!(colors(Lang::Ruby, rb, &["# Shelves", "class", "def", "end"]), ["comment", "keyword", "keyword", "keyword"]);
        let sw = "// Shelves\nstruct Shelf {\n    let count: Int = 3\n    func add(_ b: String) -> Bool { return true }\n}\n";
        assert_eq!(colors(Lang::Swift, sw, &["// Shelves", "struct", "let", "3", "func", "return"]), ["comment", "keyword", "keyword", "number", "keyword", "keyword"]);
        // PHP, and the page it's in.
        let php = "<h1 class=\"big\">Shelf</h1>\n<?php\n// Shelves\nfunction total(int $n) { return $n + 3; }\n?>\n<p>end</p>\n";
        assert_eq!(colors(Lang::Php, php, &["h1", "class", "// Shelves", "function", "return", "3", "p>end"]), ["tag", "attribute", "comment", "keyword", "keyword", "number", "tag"]);
    }

    #[test]
    fn the_newer_languages_are_known_by_name() {
        for (name, lang) in [("Shelf.cs", Lang::CSharp), ("index.php", Lang::Php), ("shelf.rb", Lang::Ruby), ("Gemfile", Lang::Ruby), ("Shelf.swift", Lang::Swift), ("build.gradle.kts", Lang::Kotlin)] {
            assert_eq!(super::detect(std::path::Path::new(name)), Some(lang), "{name}");
        }
    }
}

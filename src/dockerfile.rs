//! Dockerfiles, read line by line: their colors, what Docker would refuse or warn about, and
//! what can be typed next. One reading (`read`) for all three; nothing is kept.

use crate::complete::{Item, Kind};
use crate::editor::{Diag, Severity};
use crate::highlight::{LineSpans, index};
use std::ops::Range;
use std::path::Path;

/// `Dockerfile`, `Dockerfile.dev`, `web.dockerfile`, `Containerfile`. (Not `dockerfile.rs`: code
/// about them.)
pub fn is_file(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
    let other = ["dockerignore", "containerignore", "rs", "go", "js", "ts", "py", "rb", "java", "md", "txt", "json", "yml", "yaml", "toml", "html", "sh"];
    match name.split_once('.') {
        None => name == "dockerfile" || name == "containerfile",
        Some(("dockerfile" | "containerfile", ext)) => !other.contains(&ext.rsplit('.').next().unwrap_or(ext)),
        _ => name.ends_with(".dockerfile") || name.ends_with(".containerfile"),
    }
}

/// The instructions, with the flags each one takes.
const INSTRUCTIONS: [(&str, &[&str]); 18] = [
    ("FROM", &["platform"]),
    ("RUN", &["mount", "network", "security", "device"]),
    ("COPY", &["from", "chown", "chmod", "link", "parents", "exclude"]),
    ("ADD", &["keep-git-dir", "checksum", "chown", "chmod", "link", "exclude", "unpack"]),
    ("CMD", &[]),
    ("ENTRYPOINT", &[]),
    ("ENV", &[]),
    ("ARG", &[]),
    ("WORKDIR", &[]),
    ("EXPOSE", &[]),
    ("VOLUME", &[]),
    ("USER", &[]),
    ("LABEL", &[]),
    ("HEALTHCHECK", &["interval", "timeout", "start-period", "start-interval", "retries"]),
    ("SHELL", &[]),
    ("STOPSIGNAL", &[]),
    ("ONBUILD", &[]),
    ("MAINTAINER", &[]),
];

/// Images people start from, for the suggestions after FROM.
const IMAGES: [&str; 26] = [
    "alpine", "busybox", "debian:stable-slim", "ubuntu:24.04", "scratch", "node:22-alpine", "node:22-slim", "python:3.13-slim", "python:3.13-alpine", "golang:1.25-alpine", "rust:1-slim", "nginx:alpine", "httpd:alpine", "caddy:alpine", "postgres:17-alpine", "mysql:9", "mariadb:11", "mongo:8", "redis:8-alpine", "rabbitmq:4-management", "eclipse-temurin:21-jre", "eclipse-temurin:21-jdk", "php:8.4-fpm-alpine", "ruby:3.4-slim", "oven/bun:1", "gcr.io/distroless/static-debian12",
];

/// A word of an instruction, where it is.
#[derive(Clone, Debug, PartialEq)]
struct Word {
    row: usize,
    /// Char columns.
    at: Range<usize>,
    text: String,
}

/// An instruction with everything it goes on with over the next lines.
#[derive(Clone, Debug)]
struct Step {
    /// In capitals, as written in the documentation.
    name: String,
    word: Word,
    words: Vec<Word>,
    /// What it's part of: `HEALTHCHECK … CMD x` is read as the check's command.
    heredocs: Vec<Heredoc>,
}

#[derive(Clone, Debug)]
struct Heredoc {
    end: String,
    rows: Range<usize>,
    closed: bool,
}

struct File {
    steps: Vec<Step>,
    comments: Vec<(usize, Range<usize>)>,
    /// `# syntax=…`, `# escape=…`, `# check=…` at the top.
    directives: Vec<(usize, Range<usize>)>,
    /// The `\` lines go on after.
    joins: Vec<(usize, usize)>,
    /// The file ends in the middle of an instruction.
    unfinished: Option<usize>,
}

/// Splits a line's words: quotes and `${…}` keep spaces, `[…]` of an exec form is several words.
fn words(row: usize, c: &[char], from: usize, to: usize) -> Vec<Word> {
    let mut out = Vec::new();
    let mut i = from;
    while i < to {
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let mut quote = None;
        let mut braces = 0;
        while i < to && (quote.is_some() || braces > 0 || !c[i].is_whitespace()) {
            match (c[i], quote) {
                ('\\', _) if i + 1 < to => i += 1,
                (q, Some(open)) if q == open => quote = None,
                (_, Some(_)) => {}
                ('"' | '\'', None) => quote = Some(c[i]),
                ('{', None) if i > start && c[i - 1] == '$' => braces += 1,
                ('}', None) if braces > 0 => braces -= 1,
                _ => {}
            }
            i += 1;
        }
        out.push(Word { row, at: start..i, text: c[start..i].iter().collect() });
    }
    out
}

fn read(text: &str) -> File {
    let lines: Vec<Vec<char>> = text.split('\n').map(|l| l.trim_end_matches('\r').chars().collect()).collect();
    let mut f = File { steps: Vec::new(), comments: Vec::new(), directives: Vec::new(), joins: Vec::new(), unfinished: None };
    let mut escape = '\\';
    let mut top = true;
    let mut open: Option<Step> = None;
    let mut row = 0;
    while row < lines.len() {
        let c = &lines[row];
        let first = c.iter().position(|x| !x.is_whitespace());
        let Some(first) = first else {
            // An empty line inside an instruction is allowed (Docker warns of it).
            top = false;
            row += 1;
            continue;
        };
        if c[first] == '#' {
            let said: String = c[first + 1..].iter().collect();
            let directive = said.split_once('=').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).filter(|(k, _)| matches!(k.as_str(), "syntax" | "escape" | "check"));
            match directive.filter(|_| top && open.is_none()) {
                Some((k, v)) => {
                    if k == "escape" && v == "`" {
                        escape = '`';
                    }
                    f.directives.push((row, first..c.len()));
                }
                None => {
                    top = false;
                    f.comments.push((row, first..c.len()));
                }
            }
            row += 1;
            continue;
        }
        top = false;
        let last = c.iter().rposition(|x| !x.is_whitespace()).unwrap_or(first);
        let joined = c[last] == escape;
        if joined {
            f.joins.push((row, last));
        }
        let end = if joined { last } else { last + 1 };
        let mut w = words(row, c, first, end);
        let step = match open.take() {
            Some(mut s) => {
                s.words.append(&mut w);
                s
            }
            None => {
                let word = if w.is_empty() { Word { row, at: first..first, text: String::new() } } else { w.remove(0) };
                Step { name: word.text.to_uppercase(), word, words: w, heredocs: Vec::new() }
            }
        };
        let mut step = step;
        row += 1;
        if joined {
            open = Some(step);
            continue;
        }
        // `RUN <<EOF` … `EOF`: what's between is the instruction's.
        if matches!(step.name.as_str(), "RUN" | "COPY" | "ADD") {
            for end in step.words.iter().filter_map(|w| heredoc(&w.text)).collect::<Vec<_>>() {
                let from = row;
                while row < lines.len() && lines[row].iter().collect::<String>().trim_start_matches('\t') != end {
                    row += 1;
                }
                let closed = row < lines.len();
                step.heredocs.push(Heredoc { end, rows: from..row, closed });
                if closed {
                    row += 1;
                }
            }
        }
        f.steps.push(step);
    }
    if let Some(s) = open {
        f.unfinished = f.joins.last().map(|j| j.0);
        f.steps.push(s);
    }
    f
}

/// `<<EOF`, `<<-"EOF"`, `2<<EOF`: the word that ends it.
fn heredoc(word: &str) -> Option<String> {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix("<<")?;
    let name = rest.trim_start_matches('-').trim_matches(['"', '\'']);
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then(|| name.to_string())
}

// ---------------------------------------------------------------- colors

pub fn highlight(text: &str) -> LineSpans {
    let f = read(text);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: LineSpans = vec![Vec::new(); lines.len()];
    let (keyword, comment, string, number, property, operator) = (index("keyword"), index("comment"), index("string"), index("number"), index("property"), index("operator"));
    let (image, stage, flag, variable, command, special) = (index("type"), index("label"), index("attribute"), index("variable.builtin"), index("function"), index("punctuation.special"));
    for (row, at) in &f.comments {
        out[*row].push((at.clone(), comment));
    }
    for (row, at) in &f.directives {
        out[*row].push((at.clone(), special));
    }
    for (row, col) in &f.joins {
        out[*row].push((*col..*col + 1, operator));
    }
    // A word's variables and quotes over the color it has as a whole.
    let paint = |out: &mut LineSpans, w: &Word, whole: Option<u8>| {
        let c: Vec<char> = w.text.chars().collect();
        let mut put = |from: usize, to: usize, color: Option<u8>| {
            if let Some(color) = color.filter(|_| to > from) {
                out[w.row].push((w.at.start + from..w.at.start + to, color));
            }
        };
        let (mut i, mut from, mut quote) = (0, 0, None);
        while i < c.len() {
            let now = if quote.is_some() { Some(string) } else { whole };
            if c[i] == '$' && quote != Some('\'') && c.get(i + 1).is_some_and(|n| n.is_alphabetic() || *n == '_' || *n == '{') {
                put(from, i, now);
                let start = i;
                if c[i + 1] == '{' {
                    while i < c.len() && c[i] != '}' {
                        i += 1;
                    }
                    i = (i + 1).min(c.len());
                } else {
                    i += 1;
                    while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                        i += 1;
                    }
                }
                put(start, i, Some(variable));
                from = i;
                continue;
            }
            match quote {
                Some(q) if c[i] == q => {
                    put(from, i + 1, Some(string));
                    (quote, from) = (None, i + 1);
                }
                None if c[i] == '"' || c[i] == '\'' => {
                    put(from, i, whole);
                    (quote, from) = (Some(c[i]), i);
                }
                _ => {}
            }
            i += if c[i] == '\\' { 2 } else { 1 };
        }
        put(from.min(c.len()), c.len(), if quote.is_some() { Some(string) } else { whole });
    };
    // Shell: the program at the start of each command, options, what joins them.
    let shell = |out: &mut LineSpans, words: &[Word]| {
        let mut starts = true;
        for w in words {
            let t = w.text.as_str();
            if matches!(t, "&&" | "||" | "|" | ";" | "&" | "(" | ")" | "{" | "}" | "!") || t.starts_with(">") || t.starts_with("2>") || t.starts_with("<") {
                paint(out, w, Some(operator));
                starts = !t.contains(['>', '<']);
            } else if matches!(t, "if" | "then" | "else" | "elif" | "fi" | "for" | "in" | "do" | "done" | "while" | "until" | "case" | "esac" | "set" | "export") {
                paint(out, w, Some(keyword));
                starts = matches!(t, "then" | "else" | "do" | "if" | "while" | "until" | "elif");
            } else if starts && t.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_')) {
                paint(out, w, Some(property)); // NAME=value before a command
            } else if starts {
                paint(out, w, Some(command));
                starts = t.ends_with(';');
            } else {
                paint(out, w, t.starts_with('-').then_some(flag));
                starts = t.ends_with(';');
            }
        }
    };
    for s in &f.steps {
        out[s.word.row].push((s.word.at.clone(), keyword));
        let flags = s.words.iter().take_while(|w| w.text.starts_with("--")).count();
        for w in &s.words[..flags] {
            let name = w.text.split('=').next().unwrap_or_default().chars().count();
            out[w.row].push((w.at.start..w.at.start + name, flag));
            let value: String = w.text.chars().skip(name + 1).collect();
            if !value.is_empty() {
                out[w.row].push((w.at.start + name..w.at.start + name + 1, operator));
                paint(&mut out, &Word { row: w.row, at: w.at.start + name + 1..w.at.end, text: value }, Some(if w.text.starts_with("--from=") { stage } else { string }));
            }
        }
        let args = &s.words[flags..];
        let exec = args.first().is_some_and(|w| w.text.starts_with('['));
        match s.name.as_str() {
            "FROM" => {
                for (i, w) in args.iter().enumerate() {
                    let color = match i {
                        0 => image,
                        1 => keyword,
                        _ => stage,
                    };
                    paint(&mut out, w, Some(color));
                }
            }
            "ENV" | "ARG" | "LABEL" => {
                for w in args {
                    match w.text.split_once('=') {
                        Some((k, v)) => {
                            let n = k.chars().count();
                            paint(&mut out, &Word { row: w.row, at: w.at.start..w.at.start + n, text: k.into() }, Some(property));
                            out[w.row].push((w.at.start + n..w.at.start + n + 1, operator));
                            paint(&mut out, &Word { row: w.row, at: w.at.start + n + 1..w.at.end, text: v.into() }, Some(string));
                        }
                        None => paint(&mut out, w, Some(property)),
                    }
                }
            }
            "EXPOSE" => args.iter().for_each(|w| paint(&mut out, w, Some(number))),
            "ONBUILD" | "HEALTHCHECK" => {
                if let Some(w) = args.first() {
                    out[w.row].push((w.at.clone(), keyword));
                }
                if args.get(1).is_some_and(|w| w.text.starts_with('[')) { args[1..].iter().for_each(|w| paint(&mut out, w, None)) } else { shell(&mut out, args.get(1..).unwrap_or_default()) }
            }
            "RUN" | "CMD" | "ENTRYPOINT" if !exec => shell(&mut out, args),
            _ => args.iter().for_each(|w| paint(&mut out, w, None)),
        }
        for h in &s.heredocs {
            for row in h.rows.clone() {
                let c: Vec<char> = lines[row].trim_end_matches('\r').chars().collect();
                if s.name != "RUN" {
                    out[row].push((0..c.len(), string));
                } else if let Some(at) = c.iter().position(|x| !x.is_whitespace()).filter(|i| c[*i] == '#') {
                    out[row].push((at..c.len(), comment));
                } else {
                    shell(&mut out, &words(row, &c, 0, c.len()));
                }
            }
            if h.closed {
                out[h.rows.end].push((0..lines[h.rows.end].trim_end_matches('\r').chars().count(), special));
            }
        }
    }
    for row in &mut out {
        row.sort_by_key(|s| s.0.start);
    }
    out
}

// ---------------------------------------------------------------- problems

/// The closest instruction to a misspelled one.
fn meant(word: &str) -> Option<&'static str> {
    let far = |a: &str, b: &str| {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut d: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.iter().enumerate() {
            let mut last = d[0];
            d[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let now = d[j + 1];
                d[j + 1] = (last + (x != y) as usize).min(d[j] + 1).min(now + 1);
                last = now;
            }
        }
        d[b.len()]
    };
    INSTRUCTIONS.iter().map(|i| (far(word, i.0), i.0)).filter(|(d, _)| *d <= 2).min().map(|x| x.1)
}

fn is_secret(name: &str) -> bool {
    let n = name.to_uppercase();
    ["PASSWORD", "PASSWD", "SECRET", "TOKEN", "API_KEY", "APIKEY", "PRIVATE_KEY", "ACCESS_KEY"].iter().any(|w| n.contains(w))
}

/// The variables in a word: `$NAME`, `${NAME}`, `${NAME:-other}`.
fn variables(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '$' {
            let from = if c.get(i + 1) == Some(&'{') { i + 2 } else { i + 1 };
            let name: String = c[from.min(c.len())..].iter().take_while(|x| x.is_alphanumeric() || **x == '_').collect();
            i = from + name.chars().count();
            if !name.is_empty() {
                out.push(name);
            }
        } else {
            i += 1;
        }
    }
    out
}

/// A file another tool makes the Dockerfile from (`{{#if …}}`, `{% if … %}`): colored, not checked.
fn is_template(text: &str) -> bool {
    text.lines().map(str::trim_start).any(|l| ["{{", "{%", "<%"].iter().any(|t| l.starts_with(t)))
}

pub fn check(text: &str) -> Vec<Diag> {
    if is_template(text) {
        return Vec::new();
    }
    let f = read(text);
    let mut out: Vec<Diag> = Vec::new();
    let mut say = |w: &Word, severity: Severity, message: String| out.push(Diag { row: w.row, col: w.at.start, end_row: w.row, end_col: w.at.end, severity, message, source: "docker".into() });
    let mut stages: Vec<String> = Vec::new();
    // ARGs before the first FROM: the only variables a FROM knows.
    let mut global: Vec<String> = ["TARGETPLATFORM", "TARGETOS", "TARGETARCH", "TARGETVARIANT", "BUILDPLATFORM", "BUILDOS", "BUILDARCH", "BUILDVARIANT"].map(String::from).to_vec();
    let mut begun = false;
    // CMD, ENTRYPOINT and HEALTHCHECK of the stage being read.
    let mut last: Vec<(String, Word)> = Vec::new();
    for s in &f.steps {
        let Some((_, known)) = INSTRUCTIONS.iter().find(|i| i.0 == s.name) else {
            say(&s.word, Severity::Error, match meant(&s.name) {
                Some(m) => format!("`{}` isn't an instruction. Did you mean `{m}`?", s.word.text),
                None => format!("`{}` isn't an instruction", s.word.text),
            });
            continue;
        };
        let flags = s.words.iter().take_while(|w| w.text.starts_with("--")).count();
        for w in &s.words[..flags] {
            let name = w.text[2..].split('=').next().unwrap_or_default();
            if s.name != "HEALTHCHECK" && known.is_empty() {
                break; // `CMD --port 80`: its own words
            }
            if !known.contains(&name) {
                say(w, Severity::Error, format!("{} has no `--{name}`: it takes {}", s.name, known.iter().map(|k| format!("--{k}")).collect::<Vec<_>>().join(", ")));
            }
        }
        let args = &s.words[flags..];
        if !begun && !matches!(s.name.as_str(), "FROM" | "ARG") {
            say(&s.word, Severity::Error, "A Dockerfile starts with FROM (only ARG may come before it)".into());
            begun = true; // said once
        }
        if args.is_empty() && s.heredocs.is_empty() {
            say(&s.word, Severity::Error, format!("{} needs something after it", s.name));
            continue;
        }
        match s.name.as_str() {
            "FROM" => {
                begun = true;
                last.clear();
                for v in variables(&args[0].text) {
                    if !global.contains(&v) {
                        say(&args[0], Severity::Warning, format!("`{v}` isn't known here: an ARG before the first FROM gives it"));
                    }
                }
                match args.len() {
                    1 => stages.push(String::new()),
                    3 if args[1].text.eq_ignore_ascii_case("as") => {
                        let name = args[2].text.to_lowercase();
                        if stages.contains(&name) {
                            say(&args[2], Severity::Error, format!("There's already a stage called `{name}`"));
                        }
                        stages.push(name);
                    }
                    _ => {
                        say(&args[1], Severity::Error, "FROM is written `FROM image` or `FROM image AS name`".into());
                        stages.push(String::new());
                    }
                }
            }
            "ARG" | "ENV" | "LABEL" => {
                if s.name == "ENV" && !args[0].text.contains('=') {
                    say(&args[0], Severity::Warning, "Written `ENV NAME=value` now: without `=` it's the old way".into());
                }
                for w in args {
                    let (k, v) = w.text.split_once('=').unwrap_or((&w.text, ""));
                    if s.name == "ARG" && !begun {
                        global.push(k.to_string());
                    }
                    if s.name != "LABEL" && is_secret(k) && !v.trim_matches(['"', '\'']).is_empty() && !v.starts_with('$') {
                        say(w, Severity::Warning, format!("`{k}` stays readable in the image. Give it when the container runs, or with `RUN --mount=type=secret`"));
                    }
                }
            }
            "COPY" | "ADD" => {
                let own: usize = args.iter().filter(|w| heredoc(&w.text).is_some()).count();
                let json = args[0].text.starts_with('[');
                if args.len() < 2 && !(json && args[0].text.contains(',')) {
                    say(&args[0], Severity::Error, format!("{} needs where from and where to", s.name));
                } else if !json && args.len() - own > 2 && !args.last().is_some_and(|w| w.text.trim_matches('"').ends_with('/') || w.text == "." || w.text.contains('$')) {
                    say(args.last().unwrap_or(&args[0]), Severity::Error, "With several files, where to is a folder: it ends with `/`".into());
                }
                if let Some(w) = s.words[..flags].iter().find(|w| w.text.starts_with("--from=")) {
                    let from = w.text[7..].trim_matches('"').to_lowercase();
                    let known = from.parse::<usize>().is_ok_and(|n| n + 1 < stages.len().max(1)) || stages.iter().rev().skip(1).any(|s| *s == from) || from.contains(['/', ':', '.', '$', '@']);
                    if !known && !from.is_empty() {
                        say(w, Severity::Warning, format!("No stage above is called `{from}`: Docker looks for an image by that name"));
                    }
                }
            }
            "CMD" | "ENTRYPOINT" | "HEALTHCHECK" => {
                if let Some(i) = last.iter().position(|(n, _)| *n == s.name) {
                    let (_, before) = last.remove(i);
                    say(&before, Severity::Warning, format!("Only the last {} of a stage counts: this one does nothing", s.name));
                }
                last.push((s.name.clone(), s.word.clone()));
                let form = if s.name == "HEALTHCHECK" { args.get(1..).unwrap_or_default() } else { args };
                if s.name == "HEALTHCHECK" && !matches!(args[0].text.to_uppercase().as_str(), "CMD" | "NONE") {
                    say(&args[0], Severity::Error, "HEALTHCHECK is followed by CMD (or NONE)".into());
                }
                exec_form(form, &mut say);
            }
            "SHELL" => {
                if !args[0].text.starts_with('[') {
                    say(&args[0], Severity::Error, "SHELL is written as a list: `SHELL [\"/bin/bash\", \"-c\"]`".into());
                } else {
                    exec_form(args, &mut say);
                }
            }
            "RUN" => exec_form(args, &mut say),
            "EXPOSE" => {
                for w in args.iter().filter(|w| !w.text.contains('$')) {
                    let (port, kind) = w.text.split_once('/').unwrap_or((&w.text, "tcp"));
                    if port.split('-').any(|p| p.parse::<u16>().is_err()) || !matches!(kind.to_lowercase().as_str(), "tcp" | "udp" | "sctp") {
                        say(w, Severity::Error, format!("`{}` isn't a port: write `8080` or `53/udp`", w.text));
                    }
                }
            }
            "WORKDIR" => {
                let dir = args[0].text.trim_matches(['"', '\'']);
                if !dir.starts_with(['/', '$', '\\']) && !dir.contains(':') {
                    say(&args[0], Severity::Info, "Starts from the image's own folder: a full path (`/app`) is safer".into());
                }
            }
            "MAINTAINER" => say(&s.word, Severity::Warning, "MAINTAINER is the old way: `LABEL org.opencontainers.image.authors=\"…\"`".into()),
            _ => {}
        }
        for h in s.heredocs.iter().filter(|h| !h.closed) {
            say(&s.word, Severity::Error, format!("The text begun with `<<{}` isn't closed: a line with only `{}` ends it", h.end, h.end));
        }
    }
    if let Some(row) = f.unfinished {
        let col = f.joins.last().map_or(0, |j| j.1);
        say(&Word { row, at: col..col + 1, text: String::new() }, Severity::Warning, "Nothing comes after this `\\`".into());
    }
    out.sort_by_key(|d| (d.row, d.col));
    out
}

/// `["a", "b"]` that isn't a JSON list is run as shell text, brackets and all.
fn exec_form(args: &[Word], say: &mut impl FnMut(&Word, Severity, String)) {
    let Some(first) = args.first().filter(|w| w.text.starts_with('[') && !w.text.starts_with("[[") && w.text != "[") else { return };
    let whole = args.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    if serde_json::from_str::<Vec<String>>(&whole).is_err() {
        let why = if whole.contains('\'') { "it takes double quotes" } else { "a quote, a comma or the `]` is missing" };
        say(first, Severity::Warning, format!("Not a list Docker can read ({why}): it would run as shell text"));
    }
}

// ---------------------------------------------------------------- suggestions

/// What can be typed at the cursor: the text it replaces and the choices. `before`: the file up
/// to the cursor.
pub fn suggest(before: &str, dir: Option<&Path>) -> Option<(String, Vec<Item>)> {
    let f = read(before);
    let line = before.rsplit('\n').next().unwrap_or_default();
    let typed: String = line.rsplit(|c: char| c.is_whitespace()).next().unwrap_or_default().to_string();
    let goes_on = before.len() > line.len() && before[..before.len() - line.len()].trim_end().ends_with('\\');
    if line.trim_start().starts_with('#') {
        return None;
    }
    let matching = |all: Vec<String>, kind: Kind, prefix: &str| -> Option<(String, Vec<Item>)> {
        let p = prefix.to_lowercase();
        let mut items: Vec<Item> = all.into_iter().filter(|l| l.to_lowercase().starts_with(&p) && l.to_lowercase() != p).map(|l| Item { label: l, kind, suffix: "", back: 0 }).collect();
        items.dedup_by(|a, b| a.label == b.label);
        items.truncate(60);
        (!items.is_empty()).then(|| (prefix.to_string(), items))
    };
    // The start of a line: an instruction (in small letters too).
    if !goes_on && line.trim_start() == typed {
        if typed.is_empty() {
            return None;
        }
        return matching(INSTRUCTIONS.iter().map(|i| i.0.to_string()).filter(|i| i != "MAINTAINER").collect(), Kind::Keyword, &typed);
    }
    // A variable, anywhere.
    if let Some(at) = typed.rfind('$') {
        let name = typed[at + 1..].trim_start_matches('{');
        if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            let mut known: Vec<String> = f.steps.iter().filter(|s| matches!(s.name.as_str(), "ARG" | "ENV")).flat_map(|s| s.words.iter().map(|w| w.text.split('=').next().unwrap_or_default().to_string())).collect();
            known.sort();
            known.dedup();
            return matching(known, Kind::Attr, name);
        }
    }
    let step = f.steps.last()?;
    let stages = || -> Vec<String> { f.steps.iter().filter(|s| s.name == "FROM" && s.word.row != step.word.row).filter_map(|s| s.words.iter().rev().find(|_| s.words.iter().any(|w| w.text.eq_ignore_ascii_case("as"))).map(|w| w.text.clone())).collect() };
    let args: Vec<&Word> = step.words.iter().skip_while(|w| w.text.starts_with("--")).collect();
    let nth = args.len().saturating_sub(!typed.is_empty() as usize);
    if let Some(from) = typed.strip_prefix("--from=") {
        return matching(stages(), Kind::Type, from);
    }
    if let Some(flag) = typed.strip_prefix("--").filter(|f| !f.contains('=') && nth == 0) {
        let known = INSTRUCTIONS.iter().find(|i| i.0 == step.name)?.1;
        return matching(known.iter().map(|k| format!("{k}{}", if matches!(*k, "link" | "parents") { "" } else { "=" })).collect(), Kind::Attr, flag);
    }
    match step.name.as_str() {
        "FROM" if nth == 0 && !typed.is_empty() => matching(stages().into_iter().chain(IMAGES.map(String::from)).collect(), Kind::Type, &typed),
        "FROM" if nth == 1 && !typed.is_empty() => matching(vec!["AS".into()], Kind::Keyword, &typed),
        "COPY" | "ADD" if !step.words.iter().any(|w| w.text.starts_with("--from=")) && !typed.is_empty() => paths(&typed, dir?),
        "HEALTHCHECK" if nth == 0 && !typed.is_empty() => matching(vec!["CMD".into(), "NONE".into()], Kind::Keyword, &typed),
        _ => None,
    }
}

/// The files beside the Dockerfile, for COPY.
fn paths(typed: &str, dir: &Path) -> Option<(String, Vec<Item>)> {
    let (folder, name) = typed.rsplit_once('/').map_or(("", typed), |(f, n)| (f, n));
    if folder.split('/').any(|p| p == "..") || folder.starts_with('/') {
        return None;
    }
    let low = name.to_lowercase();
    let mut items: Vec<Item> = std::fs::read_dir(dir.join(folder))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let hidden = n.starts_with('.') && !name.starts_with('.');
            let is_dir = e.file_type().ok()?.is_dir();
            (!hidden && n.to_lowercase().starts_with(&low) && n != "node_modules" && n != name).then(|| Item { label: n, kind: if is_dir { Kind::Folder } else { Kind::File }, suffix: if is_dir { "/" } else { "" }, back: 0 })
        })
        .collect();
    items.sort_by(|a, b| (a.kind != Kind::Folder, &a.label).cmp(&(b.kind != Kind::Folder, &b.label)));
    items.truncate(60);
    (!items.is_empty()).then(|| (name.to_string(), items))
}

/// `.dockerignore`: comments, what's let back in (`!`), and wildcards.
pub fn highlight_ignore(text: &str) -> LineSpans {
    let (comment, operator, special) = (index("comment"), index("operator"), index("string.special"));
    text.split('\n')
        .map(|l| {
            let c: Vec<char> = l.trim_end_matches('\r').chars().collect();
            let Some(first) = c.iter().position(|x| !x.is_whitespace()) else { return Vec::new() };
            if c[first] == '#' {
                return vec![(first..c.len(), comment)];
            }
            c.iter().enumerate().filter_map(|(i, x)| match x {
                '!' if i == first => Some((i..i + 1, operator)),
                '*' | '?' | '[' | ']' => Some((i..i + 1, special)),
                _ => None,
            }).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "# syntax=docker/dockerfile:1\nARG NODE=22\nFROM node:${NODE}-alpine AS build\nWORKDIR /app\nCOPY package*.json ./\nRUN npm ci && \\\n    # the shop's pages\n    npm run build\nFROM nginx:alpine\nCOPY --from=build /app/dist /usr/share/nginx/html\nRUN <<EOF\necho ready\nEOF\nEXPOSE 80 443/tcp\nHEALTHCHECK --interval=30s CMD wget -q localhost || exit 1\nCMD [\"nginx\", \"-g\", \"daemon off;\"]\n";

    fn said(text: &str) -> Vec<(usize, String)> {
        check(text).into_iter().map(|d| (d.row, d.message)).collect()
    }

    #[test]
    fn a_good_file_has_no_problems_and_its_colors() {
        assert_eq!(said(GOOD), []);
        let spans = highlight(GOOD);
        let of = |row: usize| -> Vec<(String, &'static str)> {
            let c: Vec<char> = GOOD.split('\n').nth(row).unwrap().chars().collect();
            spans[row].iter().map(|(r, h)| (c[r.clone()].iter().collect(), crate::highlight::name(*h))).collect()
        };
        let has = |row: usize, text: &str, name: &str| assert!(of(row).contains(&(text.to_string(), crate::highlight::name(index(name)))), "{text} in {:?}", of(row));
        has(0, "# syntax=docker/dockerfile:1", "punctuation.special");
        has(1, "NODE", "property");
        has(2, "FROM", "keyword");
        has(2, "node:", "type");
        has(2, "${NODE}", "variable.builtin");
        has(2, "build", "label");
        has(5, "npm", "function");
        has(5, "&&", "operator");
        has(6, "# the shop's pages", "comment");
        has(9, "--from", "attribute");
        has(9, "build", "label");
        has(11, "echo", "function");
        has(12, "EOF", "punctuation.special");
        has(13, "443/tcp", "number");
        has(14, "CMD", "keyword");
        has(15, "\"nginx\"", "string");
        // No span goes past its line, or over another.
        for (row, l) in GOOD.split('\n').enumerate() {
            let mut end = 0;
            for (r, _) in &spans[row] {
                assert!(r.start >= end && r.end <= l.chars().count(), "row {row}: {r:?} {:?}", spans[row]);
                end = r.end;
            }
        }
    }

    #[test]
    fn what_docker_would_refuse_is_said() {
        assert!(said("FORM alpine")[0].1.contains("Did you mean `FROM`?"));
        assert!(said("RUN ls")[0].1.contains("starts with FROM"));
        assert!(said("FROM a AS x\nFROM b AS x")[0].1.contains("already a stage"));
        assert!(said("FROM a\nCOPY --form=x a b")[0].1.contains("has no `--form`"));
        assert!(said("FROM a\nCOPY x")[0].1.contains("where from and where to"));
        assert!(said("FROM a\nCOPY a b c")[0].1.contains("ends with `/`"));
        assert_eq!(said("FROM a\nCOPY a b ./\nCOPY [\"a b\", \"/c\"]\nCOPY --from=alpine:3 /a /b"), []);
        assert!(said("FROM a AS one\nCOPY --from=two /a /b")[0].1.contains("No stage above"));
        assert!(said("FROM a\nCMD ['a', 'b']")[0].1.contains("double quotes"));
        assert_eq!(said("FROM a\nCMD a\nCMD b"), [(1, "Only the last CMD of a stage counts: this one does nothing".to_string())]);
        assert_eq!(said("FROM a\nCMD a\nFROM b\nCMD b"), [], "one for each stage");
        assert!(said("FROM a\nEXPOSE http")[0].1.contains("isn't a port"));
        assert!(said("FROM a\nENV DB_PASSWORD=hunter2")[0].1.contains("stays readable"));
        assert_eq!(said("FROM a\nARG DB_PASSWORD\nENV PASSWORD_FILE=$X"), []);
        assert!(said("FROM $BASE")[0].1.contains("an ARG before the first FROM"));
        assert!(said("FROM a\nRUN <<EOF\nls")[0].1.contains("isn't closed"));
        assert!(said("FROM a\nRUN ls \\\n")[0].1.contains("Nothing comes after"));
        assert!(said("FROM a\nHEALTHCHECK curl x")[0].1.contains("followed by CMD"));
        assert_eq!(said("FROM a\nCMD --port 80"), [], "its own words, not Docker's");
        assert_eq!(said(""), []);
        assert_eq!(said("{{#if node}}\nFROM node\n{{/if}}\nEXPOSE {{ port }}"), [], "a template isn't one yet");
    }

    #[test]
    fn what_can_come_next_is_offered() {
        let labels = |t: &str| suggest(t, None).map(|(p, i)| (p, i.into_iter().map(|i| i.label).collect::<Vec<_>>()));
        assert_eq!(labels("fr"), Some(("fr".into(), vec!["FROM".into()])));
        assert_eq!(labels("FROM a AS build\nFROM b\nCOPY --from="), Some((String::new(), vec!["build".into()])));
        assert!(labels("FROM node").unwrap().1.contains(&"node:22-alpine".to_string()));
        assert_eq!(labels("FROM a\nCOPY --ch"), Some(("ch".into(), vec!["chown=".into(), "chmod=".into()])));
        assert_eq!(labels("ARG NODE=1\nFROM a:$NO"), Some(("NO".into(), vec!["NODE".into()])));
        assert_eq!(labels("FROM a\nRUN npm ci && \\\n  c"), None, "still the same instruction");
        assert_eq!(labels("# fr"), None);
        let dir = std::env::temp_dir().join(format!("oskl-dockerfile-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("server.js"), "").unwrap();
        let (_, items) = suggest("FROM a\nCOPY s", Some(&dir)).unwrap();
        assert_eq!(items.iter().map(|i| (i.label.as_str(), i.suffix)).collect::<Vec<_>>(), [("src", "/"), ("server.js", "")]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Files of one's own, to find false alarms: `OSKL_DOCKER_FILES="a/Dockerfile:b/compose.yaml"`.
    #[test]
    fn real_files_are_read() {
        for f in std::env::var("OSKL_DOCKER_FILES").unwrap_or_default().split(':').filter(|f| !f.is_empty()).map(Path::new) {
            let Ok(text) = std::fs::read_to_string(f) else { continue };
            let found = if is_file(f) { check(&text) } else { crate::composefile::check(&text) };
            for d in found {
                println!("{:?} {}:{} {}", d.severity, f.display(), d.row + 1, d.message);
            }
            if is_file(f) {
                assert_eq!(highlight(&text).len(), text.split('\n').count());
            }
        }
    }

    #[test]
    fn its_files_are_known() {
        for n in ["Dockerfile", "dockerfile", "Dockerfile.dev", "web.Dockerfile", "Containerfile"] {
            assert!(is_file(Path::new(n)), "{n}");
        }
        for n in ["Dockerfile.dockerignore", "docker.rs", "dockerfile.rs", "compose.yaml"] {
            assert!(!is_file(Path::new(n)), "{n}");
        }
    }
}

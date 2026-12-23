//! C and C++ without a language server: compile errors on save from `clang -fsyntax-only` when
//! the project has a `compile_commands.json` (its flags make the errors right; the parser alone
//! can't expand a project's macros, so it isn't asked for errors as you type), `#include`
//! lines that open their header, and declarations read by the grammar for go to definition.

use crate::definition::Target;
use crate::editor::Diag;
use crate::highlight::Lang;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// C or C++ (headers too), by the highlighter's reading of the name.
pub fn lang(path: &Path) -> Option<Lang> {
    crate::highlight::detect(path).filter(|l| matches!(l, Lang::C | Lang::Cpp))
}

// ---------------------------------------------------------------- #include

/// The SDK's headers and the usual install places: where `<header>` is looked for.
fn system_dirs() -> &'static [PathBuf] {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        if !cfg!(target_os = "macos") {
            return compiler_dirs();
        }
        let sdk = std::process::Command::new("/usr/bin/xcrun")
            .args(["--show-sdk-path"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
            .filter(|p| p.is_dir());
        let mut dirs = Vec::new();
        if let Some(s) = sdk {
            dirs.push(s.join("usr/include/c++/v1"));
            dirs.push(s.join("usr/include"));
        }
        dirs.extend(["/opt/homebrew/include", "/usr/local/include"].map(PathBuf::from));
        dirs.into_iter().filter(|d| d.is_dir()).collect()
    })
}

/// The folders the installed compiler looks in, C++'s first (outside macOS).
fn compiler_dirs() -> Vec<PathBuf> {
    let said = ["c++", "clang++", "cc", "clang"].iter().find_map(|c| {
        let out = crate::system::command(c).args(["-E", "-v", "-x", if c.ends_with("++") { "c++" } else { "c" }, if cfg!(windows) { "NUL" } else { "/dev/null" }]).env("LC_ALL", "C").stdin(std::process::Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stderr).into_owned())
    });
    let listed = said.iter().flat_map(|s| s.lines()).skip_while(|l| !l.starts_with("#include <")).skip(1).take_while(|l| l.starts_with(' ')).map(|l| PathBuf::from(l.trim()));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in listed.chain(["/usr/local/include", "/usr/include"].map(PathBuf::from)).filter(|d| d.is_dir()) {
        let d = crate::system::canonical(&d).unwrap_or(d);
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

/// The file `#include "spec"` or `<spec>` in `from` means: beside it, in the project's usual
/// include folders, anywhere in the project ending with that path, then the system's.
pub fn resolve_include(spec: &str, from: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let found = |p: PathBuf| p.is_file().then_some(p);
    if let Some(f) = from.parent().and_then(|d| found(d.join(spec))) {
        return Some(f);
    }
    if let Some(r) = root {
        for d in ["include", "src", "inc", "lib", ""] {
            if let Some(f) = found(r.join(d).join(spec)) {
                return Some(f);
            }
        }
        if let Some(f) = ends_with(r, spec) {
            return Some(f);
        }
    }
    system_dirs().iter().find_map(|d| found(d.join(spec)))
}

/// A file in the project whose path ends with `spec` (`util/str.h`), skipping hidden folders,
/// dependencies and build output.
fn ends_with(root: &Path, spec: &str) -> Option<PathBuf> {
    let want = Path::new(spec);
    let (mut stack, mut seen) = (vec![root.to_path_buf()], 0);
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 50_000 {
                return None;
            }
            let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target" | "build" | "out" | "dist" | "Pods") {
                        stack.push(p);
                    }
                }
                Ok(_) if p.ends_with(want) => return Some(p),
                _ => {}
            }
        }
    }
    None
}

// ---------------------------------------------------------------- declarations

/// Where `text` (a C or C++ file at `path`) declares `name`: a function with a body, a struct,
/// class, enum, typedef, namespace or macro, as the outline reads them.
pub fn declared_in(path: &Path, text: &str, name: &str) -> Option<(usize, usize)> {
    let last = |s: &str| s.rsplit("::").next().unwrap_or(s).trim_start_matches('~').to_string();
    crate::symbols::of(path, text).into_iter().find(|s| last(&s.name) == name).map(|s| (s.row, s.col))
}

/// Go to definition for a name in a C or C++ file: this file first, then the headers it
/// includes (one level), else None (the project-wide search takes over).
pub fn find(text: &str, name: &str, file: &Path, root: Option<&Path>) -> Option<Target> {
    if let Some((row, col)) = declared_in(file, text, name) {
        return Some(Target { path: file.to_path_buf(), row, col });
    }
    for spec in includes(text) {
        let Some(h) = resolve_include(&spec, file, root) else { continue };
        if system_dirs().iter().any(|d| h.starts_with(d)) {
            continue;
        }
        let Ok(t) = std::fs::read_to_string(&h) else { continue };
        if let Some((row, col)) = declared_in(&h, &t, name) {
            return Some(Target { path: h, row, col });
        }
    }
    None
}

/// The headers a file includes, in order.
fn includes(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
            let close = match rest.chars().next()? {
                '"' => '"',
                '<' => '>',
                _ => return None,
            };
            rest[1..].split(close).next().map(str::to_string)
        })
        .collect()
}

// ---------------------------------------------------------------- compile errors on save

/// The project's compilation database: at its top, or in `build/`.
fn compile_db(root: &Path) -> Option<PathBuf> {
    ["compile_commands.json", "build/compile_commands.json"].into_iter().map(|p| root.join(p)).find(|p| p.is_file())
}

/// The compiler's arguments for `file` from the database, without its output and the file
/// itself (they're given again), or None when the file isn't in it.
fn flags_for(db: &Path, file: &Path) -> Option<(PathBuf, Vec<String>)> {
    let list: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(db).ok()?).ok()?;
    let canon = |p: &Path| crate::system::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(file);
    for e in list {
        let dir = PathBuf::from(e.get("directory")?.as_str()?);
        let f = dir.join(e.get("file")?.as_str()?);
        if canon(&f) != want {
            continue;
        }
        let args: Vec<String> = match e.get("arguments").and_then(|a| a.as_array()) {
            Some(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            None => shell_words(e.get("command")?.as_str()?),
        };
        let mut out = Vec::new();
        let mut skip = false;
        for a in args.into_iter().skip(1) {
            if std::mem::take(&mut skip) {
                continue;
            }
            match a.as_str() {
                "-o" | "-MF" | "-MT" | "-MQ" => skip = true,
                "-c" | "-MD" | "-MMD" => {}
                _ if canon(&dir.join(&a)) == want => {}
                _ => out.push(a),
            }
        }
        return Some((dir, out));
    }
    None
}

/// A command line split as a shell would (quotes and backslashes), for `command` entries.
fn shell_words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut esc, mut any) = (Vec::new(), String::new(), None::<char>, false, false);
    for c in s.chars() {
        if esc {
            cur.push(c);
            esc = false;
        } else if c == '\\' && quote != Some('\'') {
            esc = true;
        } else if let Some(q) = quote {
            if c == q { quote = None } else { cur.push(c) }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            any = true;
        } else if c.is_whitespace() {
            if !cur.is_empty() || any {
                out.push(std::mem::take(&mut cur));
            }
            any = false;
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

/// Compile errors for a saved C or C++ file, from `clang -fsyntax-only` with the project's own
/// flags. None when the project has no compilation database or the file isn't in it (without
/// its flags the errors would be mostly missing headers).
pub fn clang_check(root: &Path, file: &Path) -> Option<Result<(String, Vec<Diag>), String>> {
    let db = compile_db(root)?;
    let (dir, flags) = flags_for(&db, file)?;
    let clang = if lang(file) == Some(Lang::C) { "clang" } else { "clang++" };
    let mut run = crate::system::command(if cfg!(target_os = "macos") { "/usr/bin/xcrun" } else { clang });
    if cfg!(target_os = "macos") {
        run.arg(clang);
    }
    let out = run
        .args(["-fsyntax-only", "-fno-color-diagnostics", "-fno-caret-diagnostics"])
        .args(&flags)
        .arg(file)
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => return Some(Err(format!("clang: {e}"))),
    };
    let text = String::from_utf8_lossy(&out.stderr);
    Some(Ok(("clang".into(), parse_clang(&text, file, &dir))))
}

/// `file:line:col: error: message` lines for `file` (notes about other files left out).
fn parse_clang(text: &str, file: &Path, dir: &Path) -> Vec<Diag> {
    use crate::editor::Severity;
    let canon = |p: &Path| crate::system::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(file);
    text.lines()
        .filter_map(|l| {
            let (path, rest) = crate::system::split_place(l);
            let mut parts = rest.splitn(4, ':');
            let (row, col, kind, msg) = (parts.next()?.parse::<usize>().ok()?, parts.next()?.parse::<usize>().ok()?, parts.next()?.trim(), parts.next()?.trim());
            let severity = match kind {
                "error" | "fatal error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => return None,
            };
            (canon(&dir.join(path)) == want).then(|| Diag { row: row - 1, col: col - 1, end_row: row - 1, end_col: col - 1, severity, message: msg.to_string(), source: "clang".into() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oskl-cfam-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn c_and_cpp_are_colored_and_outlined() {
        assert_eq!(crate::highlight::detect(Path::new("a.c")), Some(Lang::C));
        for f in ["a.h", "a.cpp", "a.cc", "a.hpp"] {
            assert_eq!(crate::highlight::detect(Path::new(f)), Some(Lang::Cpp), "{f}");
        }
        let src = "#include <stdio.h>\nint add(int a, int b) { return a + b; }\nint main(void) { printf(\"%d\", add(1, 2)); }\n";
        let spans = crate::highlight::highlight(Lang::C, src).expect("the C query compiles");
        assert!(spans.iter().flatten().count() > 5);
        let cpp = "namespace app {\nstruct Point { int x; };\nclass Shape {\npublic:\n  virtual double area() const;\n  ~Shape();\n};\ndouble Shape::area() const { return 0; }\nstatic int *make(int n) { return nullptr; }\n}\n#define MAX(a, b) ((a) > (b) ? (a) : (b))\n";
        assert!(crate::highlight::highlight(Lang::Cpp, cpp).is_some(), "the C++ query compiles");
        let names: Vec<(String, &str)> = crate::symbols::of(Path::new("a.cpp"), cpp).into_iter().map(|s| (s.name, s.kind)).collect();
        for want in [("app", "namespace"), ("Point", "struct"), ("Shape", "class"), ("area", "method"), ("~Shape", "method"), ("Shape::area", "function"), ("make", "function"), ("MAX", "macro")] {
            assert!(names.iter().any(|(n, k)| n == want.0 && *k == want.1), "{want:?} in {names:?}");
        }
    }

    #[test]
    fn includes_open_their_header_and_names_their_declaration() {
        let d = tmp("inc");
        std::fs::create_dir_all(d.join("include/lib")).unwrap();
        std::fs::write(d.join("include/lib/str.h"), "#pragma once\ntypedef struct Str { char *p; } Str;\nint str_len(const Str *s) { return 0; }\n").unwrap();
        std::fs::write(d.join("main.c"), "#include \"lib/str.h\"\n#include <stdio.h>\nint main(void) { return str_len(0); }\n").unwrap();
        let main = d.join("main.c");
        assert_eq!(resolve_include("lib/str.h", &main, Some(&d)), Some(d.join("include/lib/str.h")));
        if !system_dirs().is_empty() {
            assert!(resolve_include("stdio.h", &main, Some(&d)).is_some_and(|p| p.ends_with("stdio.h")), "a system header");
        }
        let text = std::fs::read_to_string(&main).unwrap();
        let t = find(&text, "str_len", &main, Some(&d)).expect("through the include");
        assert_eq!((t.path.clone(), t.row), (d.join("include/lib/str.h"), 2));
        assert_eq!(find(&text, "main", &main, Some(&d)).map(|t| t.row), Some(2));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clang_reports_errors_with_the_projects_flags() {
        let d = tmp("clang");
        std::fs::write(d.join("a.c"), "#include \"cfg.h\"\nint main(void) { return VALUE + missing; }\n").unwrap();
        std::fs::create_dir_all(d.join("conf")).unwrap();
        std::fs::write(d.join("conf/cfg.h"), "#define VALUE 1\n").unwrap();
        assert!(clang_check(&d, &d.join("a.c")).is_none(), "no compilation database: no compile check");
        let db = format!(r#"[{{"directory": "{0}", "command": "cc -Iconf -c a.c -o a.o", "file": "a.c"}}]"#, d.display());
        std::fs::write(d.join("compile_commands.json"), db).unwrap();
        let Some(Ok((tool, diags))) = clang_check(&d, &d.join("a.c")) else { return };
        assert_eq!(tool, "clang");
        assert_eq!(diags.len(), 1, "only the unknown name: the header is found through -Iconf: {diags:?}");
        assert!(diags[0].message.contains("missing") && diags[0].row == 1, "{diags:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn command_lines_split_like_a_shell() {
        assert_eq!(shell_words(r#"cc -DNAME="a b" -I'x y' file.c"#), ["cc", "-DNAME=a b", "-Ix y", "file.c"]);
    }
}

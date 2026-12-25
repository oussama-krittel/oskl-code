//! Go to definition without a language server: ⌘-click (or F12) on a name or an import path.
//!
//! In order: an import path opens the module; a name imported from a module jumps to its export
//! there (following re-exports); a name defined in this file jumps to that line; anything else is
//! looked up across the project in the background. Rust paths have their own resolver
//! (`rust_def`).

use crate::buffer::Buffer;
use regex::Regex;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub path: PathBuf,
    pub row: usize,
    pub col: usize,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

const CODE_EXTS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "rs", "py", "go", "css", "scss", "java", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx", "cs", "php", "rb", "swift", "kt", "kts"];

/// What ⌘ over `pos` points at: the import string, or the name.
pub enum Hit {
    /// The module spec inside an import's quotes, and its range.
    Module(String, Range<usize>),
    Name(String, Range<usize>),
}

pub fn hit_at(buf: &Buffer, pos: usize) -> Option<Hit> {
    let (row, col) = buf.pos_to_rc(pos);
    let line: Vec<char> = buf.line(row).chars().collect();
    let start = buf.line_start(row);
    if let Some((spec, r)) = import_string(&line, col) {
        return Some(Hit::Module(spec, start + r.start..start + r.end));
    }
    if col > line.len() {
        return None;
    }
    let mut a = col;
    while a > 0 && is_ident(line[a - 1]) {
        a -= 1;
    }
    let mut b = col;
    while b < line.len() && is_ident(line[b]) {
        b += 1;
    }
    if a == b || line[a].is_ascii_digit() {
        return None;
    }
    Some(Hit::Name(line[a..b].iter().collect(), start + a..start + b))
}

/// The quoted module of an import/export/require on this line, when `col` is inside it.
fn import_string(line: &[char], col: usize) -> Option<(String, Range<usize>)> {
    let text: String = line.iter().collect();
    let re = re(r#"(?:\bfrom|\bimport|\brequire\(|\bimport\(|\bjest\.mock\()\s*['"]([^'"]+)['"]|^\s*#\s*include\s*[<"]([^>"]+)[>"]"#);
    for c in re.captures_iter(&text) {
        let m = c.get(1).or(c.get(2))?;
        let a = text[..m.start()].chars().count();
        let b = a + m.as_str().chars().count();
        if col + 1 >= a && col <= b + 1 {
            return Some((m.as_str().to_string(), a..b));
        }
    }
    None
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

/// The file an import spec points at: relative, a tsconfig path alias, a package.json `#import`,
/// or a package (its `exports`, types first, as TypeScript reads them).
pub fn resolve_module(spec: &str, from: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let dir = from.parent()?;
    if spec.starts_with('.') || spec.starts_with('/') {
        return resolve_file(&dir.join(spec));
    }
    if let Some((p, target)) = crate::complete::aliases(from, root).into_iter().find(|(p, _)| spec.starts_with(p.as_str()))
        && let Some(f) = resolve_file(&target.join(&spec[p.len()..]))
    {
        return Some(f);
    }
    if spec.starts_with('#') {
        return package_import(spec, dir);
    }
    if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/"))
        && let Some(r) = root
    {
        let base = if r.join("src").is_dir() { r.join("src").join(rest) } else { r.join(rest) };
        if let Some(f) = resolve_file(&base) {
            return Some(f);
        }
    }
    package(spec, dir)
}

fn read_json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// `#name` through the nearest package.json's `imports`.
fn package_import(spec: &str, dir: &Path) -> Option<PathBuf> {
    let mut d = Some(dir);
    while let Some(here) = d {
        if let Some(pkg) = read_json(&here.join("package.json")) {
            let target = subpath(&pkg["imports"], spec)?;
            return resolve_file(&here.join(target));
        }
        d = here.parent();
    }
    None
}

/// A package from the nearest node_modules up: its `exports` for the subpath, else the folder.
fn package(spec: &str, dir: &Path) -> Option<PathBuf> {
    let mut parts = spec.splitn(if spec.starts_with('@') { 3 } else { 2 }, '/');
    let name = if spec.starts_with('@') { format!("{}/{}", parts.next()?, parts.next()?) } else { parts.next()?.to_string() };
    let rest = parts.next().unwrap_or("");
    let mut d = Some(dir);
    while let Some(here) = d {
        let pkg_dir = here.join("node_modules").join(&name);
        if pkg_dir.is_dir() {
            if let Some(pkg) = read_json(&pkg_dir.join("package.json"))
                && !pkg["exports"].is_null()
            {
                let key = if rest.is_empty() { ".".to_string() } else { format!("./{rest}") };
                let exports = &pkg["exports"];
                // `"exports": "./x.js"` or conditions only: that's ".".
                let map = if exports.is_string() || exports.as_object().is_some_and(|o| !o.keys().any(|k| k.starts_with('.'))) { serde_json::json!({ ".": exports }) } else { exports.clone() };
                if let Some(t) = subpath(&map, &key)
                    && let Some(f) = resolve_file(&pkg_dir.join(t))
                {
                    return Some(f);
                }
            }
            // Its own @types package, else the folder (its "types" / "main" / index).
            if rest.is_empty() {
                let types = here.join("node_modules/@types").join(name.trim_start_matches('@').replace('/', "__"));
                return resolve_file(&pkg_dir).or_else(|| resolve_file(&types));
            }
            return resolve_file(&pkg_dir.join(rest));
        }
        d = here.parent();
    }
    None
}

/// The target `map` gives `key` (exact, or a `*` pattern, the longest first), conditions read
/// types first.
fn subpath(map: &serde_json::Value, key: &str) -> Option<String> {
    let obj = map.as_object()?;
    if let Some(v) = obj.get(key) {
        return condition(v).map(String::from);
    }
    let mut best: Option<(usize, String)> = None;
    for (k, v) in obj {
        let Some((pre, post)) = k.split_once('*') else { continue };
        if key.starts_with(pre) && key.ends_with(post) && key.len() >= pre.len() + post.len() && best.as_ref().is_none_or(|(l, _)| pre.len() > *l) {
            let star = &key[pre.len()..key.len() - post.len()];
            if let Some(t) = condition(v) {
                best = Some((pre.len(), t.replace('*', star)));
            }
        }
    }
    best.map(|(_, t)| t)
}

/// A target or conditions (`types`, `import`, `node`, `require`, `default`…): the first that applies.
fn condition(v: &serde_json::Value) -> Option<&str> {
    match v {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Array(a) => a.iter().find_map(condition),
        serde_json::Value::Object(o) => ["types", "typings", "import", "module", "node", "require", "default"].iter().find_map(|k| o.get(*k).and_then(condition)),
        _ => None,
    }
}

/// `a/./b/../c` → `a/c` (without asking the disk), so a file opens as one tab.
fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn resolve_file(base: &Path) -> Option<PathBuf> {
    let base = &normalize(base);
    let s = base.to_string_lossy();
    // TypeScript imports name the compiled file: `./x.js` for x.ts, `.mjs` for .mts…
    for (js, ts) in [(".js", &[".ts", ".tsx", ".d.ts"][..]), (".jsx", &[".tsx"][..]), (".mjs", &[".mts", ".d.mts"][..]), (".cjs", &[".cts", ".d.cts"][..])] {
        if let Some(stem) = s.strip_suffix(js) {
            for t in ts {
                let p = PathBuf::from(format!("{stem}{t}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    for ext in ["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "json"] {
        let p = PathBuf::from(format!("{s}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    if base.is_dir() {
        if let Some(pkg) = std::fs::read_to_string(base.join("package.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            for key in ["types", "typings", "module", "main", "react-native"] {
                if let Some(entry) = pkg[key].as_str()
                    && let Some(p) = resolve_file(&base.join(entry))
                {
                    return Some(p);
                }
            }
        }
        for name in ["index.ts", "index.tsx", "index.d.ts", "index.js", "index.jsx"] {
            if base.join(name).is_file() {
                return Some(base.join(name));
            }
        }
    }
    None
}

/// One name brought in by an import: `local` here, `imported` in the module (`default`, `*`).
#[derive(Debug, PartialEq)]
pub(crate) struct Binding {
    pub local: String,
    pub imported: String,
    pub spec: String,
}

pub(crate) fn imports(text: &str) -> Vec<Binding> {
    let mut out = Vec::new();
    let imp = re(r#"(?s)\bimport\s+(?:type\s+)?([^;'"]*?)\s+from\s*['"]([^'"]+)['"]"#);
    for c in imp.captures_iter(text) {
        let (clause, spec) = (&c[1], c[2].to_string());
        let (head, braces) = match clause.find('{') {
            Some(i) => (&clause[..i], Some(&clause[i + 1..clause.rfind('}').unwrap_or(clause.len())])),
            None => (clause, None),
        };
        for part in head.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if let Some(ns) = part.strip_prefix("* as ") {
                out.push(Binding { local: ns.trim().into(), imported: "*".into(), spec: spec.clone() });
            } else if part.chars().all(is_ident) {
                out.push(Binding { local: part.into(), imported: "default".into(), spec: spec.clone() });
            }
        }
        for item in braces.unwrap_or("").split(',').map(|s| s.trim().trim_start_matches("type ").trim()).filter(|s| !s.is_empty()) {
            let (imported, local) = item.split_once(" as ").map(|(a, b)| (a.trim(), b.trim())).unwrap_or((item, item));
            out.push(Binding { local: local.into(), imported: imported.into(), spec: spec.clone() });
        }
    }
    let req = re(r#"\b(?:const|let|var)\s+(\{[^}]*\}|[\w$]+)\s*=\s*require\(\s*['"]([^'"]+)['"]\s*\)"#);
    for c in req.captures_iter(text) {
        let spec = c[2].to_string();
        let lhs = &c[1];
        if let Some(inner) = lhs.strip_prefix('{') {
            for item in inner.trim_end_matches('}').split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let (imported, local) = item.split_once(':').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((item, item));
                out.push(Binding { local: local.into(), imported: imported.into(), spec: spec.clone() });
            }
        } else {
            out.push(Binding { local: lhs.into(), imported: "default".into(), spec });
        }
    }
    out
}

/// Where `name` is declared in `text` (not counting the occurrence at `skip`), as (row, col).
fn declaration(text: &str, name: &str, skip: Option<usize>) -> Option<(usize, usize)> {
    let n = regex::escape(name);
    let patterns = [
        // function/class/const… (with export/default/async/declare in front), and other languages.
        format!(r"(?m)\b(?:function\*?|class|interface|type|enum|namespace|module|const|let|var|fn|struct|trait|mod|def|func|macro_rules!)\s+({n})\b"),
        // Methods: `  name(args) {` and `async name() {`, object/class members `name = (` / `name: (`.
        format!(r"(?m)^[ \t]*(?:(?:public|private|protected|static|readonly|async|get|set|override)\s+)*({n})\s*(?:<[^>]*>)?\([^)]*\)\s*(?::\s*[^{{=]+)?\{{\s*$"),
        format!(r"(?m)^[ \t]*(?:(?:public|private|protected|static|readonly)\s+)*({n})\s*[:=]\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*=>"),
        // A constructor's parameter property: `private readonly name: Type`.
        format!(r"(?m)\b(?:public|private|protected|readonly)\s+(?:readonly\s+)?({n})\s*[?!]?\s*:"),
        // Destructured or plain parameters/bindings: `const { name }`, `[name, setName]`.
        format!(r"(?m)\b(?:const|let|var)\s*[\{{\[][^=]*?\b({n})\b[^=]*?[\}}\]]\s*="),
        // Kotlin, Swift, C# and Ruby, at a line's start (these are words people write, too).
        format!(r"(?m)^[ \t]*(?:@?\w+[ \t]+)*(?:fun|val|object|typealias|record|protocol|actor|extension|delegate)[ \t]+(?:<[^>]*>[ \t]*)?(?:[\w<>?]+\.)?({n})\b"),
        format!(r"(?m)^[ \t]*def[ \t]+self\.({n})\b"),
        // C#: `public async Task<int> Name(`, its brace on the next line.
        format!(r"(?m)^[ \t]*(?:(?:public|private|protected|internal|static|async|override|virtual|abstract|sealed|partial|extern|unsafe)[ \t]+)+[\w<>\[\],.?]+(?:[ \t]*[\w<>\[\],.?]+)*[ \t]+({n})[ \t]*(?:<[^>]*>)?\("),
    ];
    for p in &patterns {
        for c in re(p).captures_iter(text) {
            let m = c.get(1)?;
            let at = text[..m.start()].chars().count();
            if Some(at) == skip {
                continue;
            }
            let row = text[..m.start()].matches('\n').count();
            let col = text[..m.start()].rsplit('\n').next().unwrap_or("").chars().count();
            return Some((row, col));
        }
    }
    None
}

fn row_col(text: &str, byte: usize) -> (usize, usize) {
    (text[..byte].matches('\n').count(), text[..byte].rsplit('\n').next().unwrap_or("").chars().count())
}

/// Where module `file` exports `name` (`default` for the default export), following re-exports.
pub(crate) fn export_in(file: &Path, name: &str, root: Option<&Path>, depth: u32) -> Option<Target> {
    let text = std::fs::read_to_string(file).ok()?;
    let at = |byte: usize| {
        let (row, col) = row_col(&text, byte);
        Some(Target { path: file.to_path_buf(), row, col })
    };
    let n = regex::escape(name);
    if name == "default" {
        let d = re(r"(?m)\bexport\s+default\s+(?:async\s+)?(?:function\*?\s+|class\s+|abstract\s+class\s+)?([\w$]+)?");
        if let Some(c) = d.captures(&text) {
            // `export default Foo;` points at Foo's declaration.
            if let Some(id) = c.get(1)
                && !matches!(id.as_str(), "function" | "class")
                && let Some((row, col)) = declaration(&text, id.as_str(), Some(text[..id.start()].chars().count()))
            {
                return Some(Target { path: file.to_path_buf(), row, col });
            }
            return at(c.get(1).map_or(c.get(0)?.start(), |m| m.start()));
        }
        let reexport = re(r#"(?m)\bexport\s*\{[^}]*\bdefault\b[^}]*\}\s*from\s*['"]([^'"]+)['"]"#);
        if let Some(c) = reexport.captures(&text)
            && depth < 6
            && let Some(next) = resolve_module(&c[1], file, root)
        {
            return export_in(&next, "default", root, depth + 1);
        }
        return Some(Target { path: file.to_path_buf(), row: 0, col: 0 });
    }
    let direct = re(&format!(
        r"(?m)\bexport\s+(?:declare\s+)?(?:default\s+)?(?:async\s+)?(?:function\*?|class|abstract\s+class|interface|type|enum|const\s+enum|namespace|const|let|var)\s+({n})\b"
    ));
    if let Some(c) = direct.captures(&text) {
        return at(c.get(1)?.start());
    }
    // `export { a, b as name }` — local declaration of the original name, or a re-export.
    let list = re(r#"(?s)\bexport\s+(?:type\s+)?\{([^}]*)\}\s*(?:from\s*['"]([^'"]+)['"])?"#);
    for c in list.captures_iter(&text) {
        for item in c[1].split(',').map(|s| s.trim().trim_start_matches("type ").trim()) {
            let (orig, exported) = item.split_once(" as ").map(|(a, b)| (a.trim(), b.trim())).unwrap_or((item, item));
            if exported != name {
                continue;
            }
            if let Some(spec) = c.get(2) {
                if depth < 6
                    && let Some(next) = resolve_module(spec.as_str(), file, root)
                {
                    return export_in(&next, orig, root, depth + 1).or_else(|| Some(Target { path: next, row: 0, col: 0 }));
                }
            } else if let Some((row, col)) = declaration(&text, orig, None) {
                return Some(Target { path: file.to_path_buf(), row, col });
            }
        }
    }
    // `export * from './x'`: look in each.
    if depth < 6 {
        let star = re(r#"(?m)\bexport\s+\*\s+from\s*['"]([^'"]+)['"]"#);
        for c in star.captures_iter(&text) {
            if let Some(next) = resolve_module(&c[1], file, root)
                && let Some(t) = export_in(&next, name, root, depth + 1)
                && (t.row, t.col) != (0, 0)
            {
                return Some(t);
            }
        }
    }
    // CommonJS: `module.exports.name =` / `exports.name =`.
    if let Some(m) = re(&format!(r"(?m)\b(?:module\.)?exports\.({n})\s*=")).captures(&text).and_then(|c| c.get(1)) {
        return at(m.start());
    }
    declaration(&text, name, None).map(|(row, col)| Target { path: file.to_path_buf(), row, col })
}

pub enum Found {
    At(Target),
    /// Not in this file or its imports: worth a project-wide search for this name.
    Search(String),
    /// The name is its own declaration (or nothing to go to).
    Nothing,
}

/// Resolves what's under `pos` in `buf` (the file at `file`).
pub fn find(buf: &Buffer, pos: usize, file: Option<&Path>, root: Option<&Path>) -> Found {
    let Some(hit) = hit_at(buf, pos) else { return Found::Nothing };
    let text = buf.text();
    match hit {
        Hit::Module(spec, _) if file.is_some_and(|f| crate::cfamily::lang(f).is_some()) => match file.and_then(|f| crate::cfamily::resolve_include(&spec, f, root)) {
            Some(path) => Found::At(Target { path, row: 0, col: 0 }),
            None => Found::Nothing,
        },
        Hit::Module(spec, _) => match file.and_then(|f| resolve_module(&spec, f, root)) {
            Some(path) => Found::At(Target { path, row: 0, col: 0 }),
            None => Found::Nothing,
        },
        Hit::Name(name, range) => {
            let here = file.map(Path::to_path_buf).unwrap_or_default();
            // Java: packages and imports.
            if let Some(f) = file.filter(|f| f.extension().is_some_and(|e| e == "java")) {
                if let Some(t) = crate::java::find(&text, range.clone(), &name, f, root) {
                    return Found::At(t);
                }
                // A package in an import isn't anywhere; other names may be members elsewhere.
                let line = buf.line(buf.pos_to_rc(range.start).0);
                let t = line.trim_start();
                return if t.starts_with("import ") || t.starts_with("package ") { Found::Nothing } else { Found::Search(name) };
            }
            // C and C++: what the grammar declares, here and in the included headers.
            if let Some(f) = file.filter(|f| crate::cfamily::lang(f).is_some()) {
                return crate::cfamily::find(&text, &name, f, root).map_or(Found::Search(name), Found::At);
            }
            let rust = file.filter(|f| f.extension().is_some_and(|e| e == "rs"));
            // Rust paths (`use a::b`, `a::b::c`) and names their `use`s bring in.
            if let Some(f) = rust
                && let Some(t) = crate::rust_def::find(&text, range.clone(), &name, f)
            {
                return Found::At(t);
            }
            // `ns.member` where ns is `import * as ns` (or a default import object).
            let before: String = buf.rope.slice(range.start.saturating_sub(200)..range.start).chars().collect();
            let qualifier = before.strip_suffix('.').map(|b| b.chars().rev().take_while(|c| is_ident(*c)).collect::<String>().chars().rev().collect::<String>());
            let bindings = imports(&text);
            if let (Some(q), Some(f)) = (qualifier.as_deref(), file)
                && let Some(b) = bindings.iter().find(|b| b.local == q)
                && let Some(module) = resolve_module(&b.spec, f, root)
            {
                return export_in(&module, &name, root, 0).map_or(Found::Search(name), Found::At);
            }
            // `this.service.method`, `dto.field`: through the declared types.
            if rust.is_none()
                && let (Some(chain), Some(f)) = (crate::js_types::receiver_chain(&before), file)
            {
                let at = text.char_indices().nth(range.start).map_or(text.len(), |(b, _)| b);
                if let Some(t) = crate::js_types::member_target(&text, f, root, &chain, &name, at) {
                    return Found::At(t);
                }
            }
            if qualifier.is_none()
                && let Some(b) = bindings.iter().find(|b| b.local == name)
            {
                let Some(module) = file.and_then(|f| resolve_module(&b.spec, f, root)) else {
                    return Found::Nothing;
                };
                if b.imported == "*" {
                    return Found::At(Target { path: module, row: 0, col: 0 });
                }
                return Found::At(export_in(&module, &b.imported, root, 0).unwrap_or(Target { path: module, row: 0, col: 0 }));
            }
            if qualifier.is_none()
                && let Some((row, col)) = declaration(&text, &name, Some(range.start))
            {
                return Found::At(Target { path: here, row, col });
            }
            // The declaration itself: it "goes" to itself, like VS Code.
            if qualifier.is_none()
                && let Some((row, col)) = declaration(&text, &name, None)
            {
                return Found::At(Target { path: here, row, col });
            }
            // Rust: maybe from one of the file's `use x::*`.
            if let Some(f) = rust
                && qualifier.is_none()
                && let Some(t) = crate::rust_def::from_globs(&text, range.clone(), &name, f)
            {
                return Found::At(t);
            }
            // A member or a global: look across the project.
            Found::Search(name)
        }
    }
}

/// Project-wide: the first declaration of `name` in the project's code files (exports first;
/// only exports when `exported_only`). Runs off the UI thread; skips node_modules, build output
/// and hidden folders.
pub fn search_project(root: &Path, name: &str, skip: Option<&Path>, exported_only: bool) -> Option<Target> {
    const MAX_FILES: usize = 20_000;
    const MAX_SIZE: u64 = 1_000_000;
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0;
    let mut fallback: Option<Target> = None;
    let n = regex::escape(name);
    let exported = re(&format!(
        r"(?m)\bexport\s+(?:declare\s+)?(?:default\s+)?(?:async\s+)?(?:function\*?|class|abstract\s+class|interface|type|enum|namespace|const|let|var)\s+({n})\b|\bpub(?:\([^)]*\))?\s+(?:async\s+)?(?:fn|struct|enum|trait|type|const|mod)\s+({n})\b|\bpublic\s+(?:(?:abstract|final|sealed|static)\s+)*(?:class|interface|enum|record)\s+({n})\b"
    ));
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let fname = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !fname.starts_with('.') && !matches!(fname.as_str(), "node_modules" | "target" | "dist" | "build" | "out" | "coverage" | "Pods" | "vendor" | "__pycache__") {
                    stack.push(p);
                }
                continue;
            }
            if Some(p.as_path()) == skip || !p.extension().is_some_and(|x| CODE_EXTS.contains(&x.to_string_lossy().as_ref())) {
                continue;
            }
            if e.metadata().map(|m| m.len() > MAX_SIZE).unwrap_or(true) {
                continue;
            }
            seen += 1;
            if seen > MAX_FILES {
                return fallback;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            if !text.contains(name) {
                continue;
            }
            // C and C++: a definition (a body), not a prototype or a use.
            if crate::cfamily::lang(&p).is_some() {
                if let Some((row, col)) = crate::cfamily::declared_in(&p, &text, name) {
                    return Some(Target { path: p, row, col });
                }
                continue;
            }
            if let Some(m) = exported.captures(&text).and_then(|c| c.get(1).or(c.get(2)).or(c.get(3))) {
                let (row, col) = row_col(&text, m.start());
                return Some(Target { path: p, row, col });
            }
            if fallback.is_none()
                && !exported_only
                && let Some((row, col)) = declaration(&text, name, None)
            {
                fallback = Some(Target { path: p.clone(), row, col });
            }
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oskl-def-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_import_bindings() {
        let b = imports("import React, { useState as useS, type FC } from 'react';\nimport * as api from \"./api\";\nconst { join } = require('path');");
        assert!(b.contains(&Binding { local: "React".into(), imported: "default".into(), spec: "react".into() }));
        assert!(b.contains(&Binding { local: "useS".into(), imported: "useState".into(), spec: "react".into() }));
        assert!(b.contains(&Binding { local: "FC".into(), imported: "FC".into(), spec: "react".into() }));
        assert!(b.contains(&Binding { local: "api".into(), imported: "*".into(), spec: "./api".into() }));
        assert!(b.contains(&Binding { local: "join".into(), imported: "join".into(), spec: "path".into() }));
    }

    #[test]
    fn finds_local_declarations() {
        let text = "const a = 1;\nfunction greet(n: string) {\n  return n;\n}\nclass Box {\n  open(x) {\n  }\n}\ngreet('x');\nconst [count, setCount] = useState(0);\n";
        assert_eq!(declaration(text, "greet", None), Some((1, 9)));
        assert_eq!(declaration(text, "open", None), Some((5, 2)));
        assert_eq!(declaration(text, "setCount", None), Some((9, 14)));
        assert_eq!(declaration(text, "Box", None), Some((4, 6)));
    }

    #[test]
    fn follows_imports_into_other_files() {
        let d = tmp("imports");
        std::fs::create_dir_all(d.join("src/ui")).unwrap();
        std::fs::write(d.join("src/ui/Button.tsx"), "import x from 'y';\n\nexport function Button() {\n  return null;\n}\nexport default function Card() {}\n").unwrap();
        std::fs::write(d.join("src/ui/index.ts"), "export * from './Button';\nexport { default as Card } from './Button';\n").unwrap();
        std::fs::write(d.join("src/app.tsx"), "").unwrap();
        let app = d.join("src/app.tsx");
        let buf = Buffer::new("import { Button, Card } from './ui';\nimport Btn from './ui/Button';\n<Button />\n<Card />\n<Btn />\n");
        let go = |needle: &str, nth: usize| {
            let text = buf.text();
            let byte = text.match_indices(needle).nth(nth).unwrap().0;
            match find(&buf, text[..byte].chars().count() + 1, Some(&app), Some(&d)) {
                Found::At(t) => Some((t.path.file_name().unwrap().to_string_lossy().to_string(), t.row, t.col)),
                _ => None,
            }
        };
        assert_eq!(go("Button", 2), Some(("Button.tsx".into(), 2, 16)), "through export * in index.ts");
        assert_eq!(go("Card", 1), Some(("Button.tsx".into(), 5, 24)), "a re-exported default");
        assert_eq!(go("Btn", 1), Some(("Button.tsx".into(), 5, 24)), "a default import");
        assert_eq!(go("./ui'", 0), Some(("index.ts".into(), 0, 0)), "the import path opens the module");
        assert_eq!(go("./ui/Button", 0), Some(("Button.tsx".into(), 0, 0)));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn rust_paths_and_globs() {
        let d = tmp("rust");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
        std::fs::write(d.join("src/main.rs"), "mod ui;\nmod theme;\n").unwrap();
        std::fs::write(d.join("src/theme.rs"), "pub fn fg() {}\npub mod prelude {\n    pub fn accent() {}\n}\n").unwrap();
        let file = d.join("src/ui.rs");
        let buf = Buffer::new("use crate::theme::{self, fg};\nuse crate::theme::*;\nfn f() {\n    theme::fg();\n    prelude::accent();\n}\n");
        let go = |needle: &str, nth: usize| {
            let text = buf.text();
            let byte = text.match_indices(needle).nth(nth).unwrap().0;
            match find(&buf, text[..byte].chars().count() + 1, Some(&file), Some(&d)) {
                Found::At(t) => Some((t.path.file_name().unwrap().to_string_lossy().to_string(), t.row, t.col)),
                _ => None,
            }
        };
        assert_eq!(go("theme", 0), Some(("theme.rs".into(), 0, 0)), "a module in a use path");
        assert_eq!(go("fg", 1), Some(("theme.rs".into(), 0, 7)), "a path in code");
        assert_eq!(go("prelude", 0), Some(("theme.rs".into(), 1, 8)), "an inline module, through a glob");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn members_aliases_and_packages_like_typescript() {
        let d = tmp("members");
        let w = |p: &str, t: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w("package.json", r##"{ "type": "module", "imports": { "#/*": "./src/*" } }"##);
        w("tsconfig.json", r#"{ "compilerOptions": { "paths": { "@app/*": ["./src/*"] } } }"#);
        w("src/services/base.service.ts", "export abstract class BaseService {\n  protected log(msg: string) {}\n}\n");
        w("src/services/order.service.ts", "import { BaseService } from './base.service.js';\nimport { OrderRepo } from '@app/repo/order.repo.js';\n\nexport class OrderService extends BaseService {\n  constructor(private readonly repo: OrderRepo) {\n    super();\n  }\n\n  async listOrders(q: string): Promise<string[]> {\n    this.log(q);\n    return [];\n  }\n\n  getRepo(): OrderRepo {\n    return this.repo;\n  }\n}\n");
        w("src/repo/order.repo.ts", "export class OrderRepo {\n  findAll() {\n    return [];\n  }\n}\n");
        w("src/models/dto/order.dto.ts", "export class ListOrdersQueryDto {\n  page?: number;\n  @IsString()\n  status!: string;\n}\n");
        w("src/models/dto/index.ts", "export * from './order.dto.js';\n");
        w("node_modules/@acme/kit/package.json", r#"{ "name": "@acme/kit", "exports": { "./core/*": { "types": "./dist/core/*.d.ts", "import": "./dist/core/*.js" } } }"#);
        w("node_modules/@acme/kit/dist/core/errors.d.ts", "export declare const HttpErrors: {};\n");
        w("node_modules/@acme/kit/dist/core/errors.js", "export const HttpErrors = {};\n");
        let src = "import { OrderService } from '#/services/order.service.js';\nimport { ListOrdersQueryDto } from './models/dto/index.js';\nimport { HttpErrors } from '@acme/kit/core/errors';\n\nexport class C {\n  constructor(\n    private readonly orderService: OrderService,\n  ) {}\n\n  async run(query: ListOrdersQueryDto) {\n    this.orderService.getRepo().findAll();\n    this.orderService.log('x');\n    const repo = this.orderService.getRepo();\n    return this.orderService\n      .listOrders(String(query.page) + query.status);\n  }\n}\n";
        w("src/controller.ts", src);
        let file = d.join("src/controller.ts");
        let buf = Buffer::new(src);
        let go = |needle: &str, nth: usize| {
            let byte = src.match_indices(needle).nth(nth).unwrap().0;
            match find(&buf, src[..byte].chars().count() + 1, Some(&file), Some(&d)) {
                Found::At(t) => Some((crate::system::slashed(t.path.strip_prefix(&d).unwrap()), t.row, t.col)),
                _ => None,
            }
        };
        assert_eq!(go("listOrders", 0), Some(("src/services/order.service.ts".into(), 8, 8)), "a method through an injected service (across a line break)");
        assert_eq!(go("orderService", 1), Some(("src/controller.ts".into(), 6, 21)), "this.orderService: the constructor's property");
        assert_eq!(go("page", 0), Some(("src/models/dto/order.dto.ts".into(), 1, 2)), "a field through a parameter's type");
        assert_eq!(go("status", 0), Some(("src/models/dto/order.dto.ts".into(), 3, 2)), "a decorated field");
        assert_eq!(go("getRepo", 0), Some(("src/services/order.service.ts".into(), 13, 2)));
        assert_eq!(go("log", 0), Some(("src/services/base.service.ts".into(), 1, 12)), "inherited, from the class it extends");
        assert_eq!(go("OrderService", 0), Some(("src/services/order.service.ts".into(), 3, 13)), "a #/ import (package.json imports)");
        assert_eq!(go("ListOrdersQueryDto", 0), Some(("src/models/dto/order.dto.ts".into(), 0, 13)), "index.js → index.ts and export *");
        assert_eq!(go("HttpErrors", 0), Some(("node_modules/@acme/kit/dist/core/errors.d.ts".into(), 0, 21)), "a package's exports, its types");
        assert_eq!(go("'#/services", 0).map(|t| t.0), Some("src/services/order.service.ts".into()), "the import path opens the module");
        // In the service: this.repo (a parameter property), and a member of its type.
        let svc = std::fs::read_to_string(d.join("src/services/order.service.ts")).unwrap();
        let sbuf = Buffer::new(&svc);
        let sfile = d.join("src/services/order.service.ts");
        let byte = svc.find("this.log").unwrap() + 5;
        assert!(matches!(find(&sbuf, svc[..byte].chars().count() + 1, Some(&sfile), Some(&d)), Found::At(t) if t.path.ends_with("base.service.ts")));
        let byte = svc.find("this.repo;").unwrap() + 5;
        assert!(matches!(find(&sbuf, svc[..byte].chars().count() + 1, Some(&sfile), Some(&d)), Found::At(t) if t.path.ends_with("order.service.ts") && t.row == 4));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn searches_the_project_for_the_rest() {
        let d = tmp("search");
        std::fs::create_dir_all(d.join("src/lib")).unwrap();
        std::fs::create_dir_all(d.join("node_modules/x")).unwrap();
        std::fs::write(d.join("node_modules/x/index.ts"), "export function formatMoney() {}").unwrap();
        std::fs::write(d.join("src/lib/money.ts"), "// money\nexport const formatMoney = (n: number) => n;\n").unwrap();
        let t = search_project(&d, "formatMoney", None, true).expect("found");
        assert_eq!((t.path.ends_with("src/lib/money.ts"), t.row, t.col), (true, 1, 13));
        std::fs::write(d.join("src/lib/util.ts"), "const helper = 1;\n").unwrap();
        assert_eq!(search_project(&d, "helper", None, true), None, "a local in another file isn't a target");
        assert!(search_project(&d, "helper", None, false).is_some());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_newer_languages_declare_their_own_ways() {
        let row = |text: &str, name: &str| declaration(text, name, None).map(|(r, _)| r);
        let kt = "// val price\nclass Shelf(val books: Int)\n@JvmStatic\ninternal suspend fun <T> total(a: T): Int = 3\nprivate val limit = 3\nobject Shop\nfun String.shout() = this\n";
        assert_eq!(["Shelf", "total", "limit", "Shop", "shout", "price"].map(|n| row(kt, n)), [Some(1), Some(3), Some(4), Some(5), Some(6), None]);
        let cs = "public record Book(string Title);\npublic class Shelf\n{\n    public async Task<List<int>> Count(string name)\n    {\n        return Count(name);\n    }\n}\n";
        assert_eq!(["Book", "Shelf", "Count"].map(|n| row(cs, n)), [Some(0), Some(1), Some(3)]);
        assert_eq!(["Shelf", "all", "add"].map(|n| row("class Shelf\n  def self.all\n  end\n  def add(b)\n  end\nend\n", n)), [Some(0), Some(1), Some(3)]);
        assert_eq!(["Counts", "Shelf", "add"].map(|n| row("protocol Counts {}\nfinal actor Shelf {\n  func add(b: Int) {}\n}\n", n)), [Some(0), Some(1), Some(2)]);
        assert_eq!(["Counts", "add"].map(|n| row("<?php\ntrait Counts {\n  public function add($b)\n  {\n  }\n}\n", n)), [Some(1), Some(2)]);
    }
}

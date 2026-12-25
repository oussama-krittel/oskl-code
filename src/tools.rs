//! Formatters, linters and shell commands, all run as external CLIs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

static SHELL_PATH: OnceLock<Option<String>> = OnceLock::new();
/// Which Docker the shell is set to, read with its PATH.
static DOCKER_HOST: OnceLock<String> = OnceLock::new();

/// Apps launched from Finder get a minimal PATH. Ask the user's login shell
/// for the real one once, like VS Code does.
pub fn init_shell_path() {
    shell_path();
}

/// The user's login-shell PATH (resolved once). Every tool launch waits for it, so the
/// first lint/type-check after starting from Finder doesn't run without `node` on PATH.
fn shell_path() -> Option<&'static String> {
    SHELL_PATH
        .get_or_init(|| {
            // (Windows gives every app the whole PATH, and a terminal its shell's. `TERM` alone doesn't
            // say it was one: opened again after an update, the app had it from its own terminals.)
            if cfg!(windows) || (std::env::var_os("TERM").is_some() && !bare(&std::env::var("PATH").unwrap_or_default())) {
                return None;
            }
            let shell = std::env::var("SHELL").unwrap_or_else(|_| crate::system::SHELL.into());
            // Markers around PATH so shell startup chatter can't corrupt it.
            let out = Command::new(shell)
                .args(["-lic", "printf '__OSKL_PATH__%s__OSKL_END__%s__OSKL_DOCKER__' \"$PATH\" \"$DOCKER_HOST\""])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let start = text.find("__OSKL_PATH__")? + "__OSKL_PATH__".len();
            let end = text[start..].find("__OSKL_END__")? + start;
            let path = text[start..end].trim().to_string();
            if let Some((host, _)) = text[end + "__OSKL_END__".len()..].split_once("__OSKL_DOCKER__").filter(|(h, _)| !h.trim().is_empty()) {
                DOCKER_HOST.set(host.trim().to_string()).ok();
            }
            (!path.is_empty()).then_some(path)
        })
        .as_ref()
}

/// Only the system's own folders: what the Dock, or a desktop's menu, starts an app with.
fn bare(path: &str) -> bool {
    std::env::split_paths(path).all(|d| ["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin", "/usr/local/sbin", "/usr/games", "/usr/local/games", "/snap/bin"].iter().any(|s| d == Path::new(s)))
}

/// The Docker the shell is set to (`DOCKER_HOST`), when the app itself doesn't have it.
pub(crate) fn shell_docker_host() -> Option<String> {
    shell_path();
    if std::env::var_os("DOCKER_HOST").is_some() { None } else { DOCKER_HOST.get().cloned() }
}

/// The login-shell PATH if it has been resolved already (never waits).
pub(crate) fn shell_path_ready() -> Option<&'static String> {
    SHELL_PATH.get().and_then(|p| p.as_ref())
}

pub(crate) fn command(program: &Path) -> Command {
    let mut cmd = crate::system::command(program);
    if let Some(path) = shell_path() {
        cmd.env("PATH", path);
    }
    cmd.env("NO_COLOR", "1").env("FORCE_COLOR", "0");
    cmd
}

/// For the tests: the project's folder. (Built on one system and run on another, it's said at the start.)
#[cfg(test)]
pub fn project() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from).unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into())
}

/// For the tests, which start thousands: `sh` or `git` by its full path (a bare name copies this
/// whole program first), and with the real git found before the slow one macOS puts in its place.
#[cfg(test)]
pub fn quick(name: &str) -> Command {
    let git = crate::git::program();
    let mut c = if name == "git" { Command::new(git) } else { Command::new(if cfg!(unix) { "/bin/sh" } else { "sh" }) };
    if cfg!(unix) && let Some(dir) = git.parent().filter(|d| d.is_absolute()) {
        c.env("PATH", format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default()));
    }
    c
}

pub(crate) fn search_path() -> Vec<PathBuf> {
    let path = match shell_path() {
        Some(p) => p.clone(),
        None => std::env::var("PATH").unwrap_or_default(),
    };
    std::env::split_paths(&path).collect()
}

/// The file `name` runs from in a folder. On Windows a program's name ends in one of a few ways
/// (npm's own are `.cmd`).
pub(crate) fn runs_from(dir: &Path, name: &str) -> Option<PathBuf> {
    if !cfg!(windows) || Path::new(name).extension().is_some_and(|e| e == "exe" || e == "cmd" || e == "bat") {
        return Some(dir.join(name)).filter(|p| p.is_file());
    }
    ["exe", "cmd", "bat"].iter().map(|e| dir.join(format!("{name}.{e}"))).find(|p| p.is_file())
}

/// Finds `name` in node_modules/.bin walking up from `dir` to `root`, then on PATH.
fn find_tool(name: &str, dir: &Path, root: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if let Some(found) = runs_from(&d.join("node_modules/.bin"), name) {
            return Some(found);
        }
        if d == root {
            break;
        }
        cur = d.parent();
    }
    search_path().into_iter().find_map(|p| runs_from(&p, name)).or_else(|| usual_places(name))
}

/// Where a tool is installed without being on PATH: rustup's, Go's, Xcode's.
fn usual_places(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut dirs = vec![home.join(".cargo/bin")];
    match name {
        "rustfmt" | "cargo" => {
            let mut chains: Vec<PathBuf> = std::fs::read_dir(home.join(".rustup/toolchains")).into_iter().flatten().flatten().map(|e| e.path().join("bin")).collect();
            // The stable one first.
            chains.sort_by_key(|p| !crate::system::slashed(p).contains("/stable-"));
            dirs.extend(chains);
        }
        "gofmt" | "go" => dirs.push("/usr/local/go/bin".into()),
        "clang-format" | "swift-format" => dirs.extend(["/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin".into(), "/Library/Developer/CommandLineTools/usr/bin".into()]),
        _ => {}
    }
    dirs.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into(), home.join("go/bin"), home.join(".local/bin")]);
    #[cfg(windows)]
    {
        let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
        dirs.extend(["Go/bin", "LLVM/bin", "Git/usr/bin", "nodejs"].map(|d| programs.join(d)));
        dirs.extend(std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("npm")));
    }
    dirs.into_iter().find_map(|d| runs_from(&d, name))
}

/// The folder a file's formatter runs in: the one with its settings (what it ignores is read from
/// there only), else the package's, whatever bigger folder is open here.
fn format_dir(dir: &Path, root: &Path) -> PathBuf {
    let up: Vec<&Path> = dir.ancestors().take_while(|d| d.starts_with(root)).collect();
    let up = if up.is_empty() { dir.ancestors().collect() } else { up };
    let with = |names: &[&str]| up.iter().find(|d| names.iter().any(|n| d.join(n).exists())).map(|d| d.to_path_buf());
    with(&[".prettierignore"])
        .or_else(|| with(&[PRETTIER_CONFIG, BIOME_CONFIG].concat()))
        .or_else(|| with(&["package.json", "Cargo.toml", "go.mod", "pyproject.toml", ".git"]))
        .unwrap_or_else(|| root.to_path_buf())
}

/// The Rust edition of the crate a file is in (its layout rules follow it).
fn rust_edition(dir: &Path) -> String {
    let edition = |d: &Path| std::fs::read_to_string(d.join("Cargo.toml")).ok()?.lines().find_map(|l| l.trim().strip_prefix("edition")?.trim().strip_prefix('=')?.trim().trim_matches('"').parse::<u32>().ok());
    dir.ancestors().find_map(edition).unwrap_or(2024).to_string()
}

/// What to run for a Python file: the first one the project's virtual environment or the Mac has.
fn python_formatter(p: &str, dir: &Path, root: &Path) -> Option<(PathBuf, &'static str, Vec<String>)> {
    let find = |name: &str| dir.ancestors().take_while(|d| d.starts_with(root)).flat_map(|d| [d.join(".venv"), d.join("venv")]).find_map(|d| runs_from(&d.join(if cfg!(windows) { "Scripts" } else { "bin" }), name)).or_else(|| find_tool(name, dir, root));
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    find("ruff")
        .map(|b| (b, "ruff", args(&["format", "--stdin-filename", p, "-"])))
        .or_else(|| find("black").map(|b| (b, "black", args(&["-q", "--stdin-filename", p, "-"]))))
        .or_else(|| find("autopep8").map(|b| (b, "autopep8", args(&["-"]))))
        .or_else(|| find("yapf").map(|b| (b, "yapf", Vec::new())))
}

fn has_config(dir: &Path, root: &Path, names: &[&str]) -> bool {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if names.iter().any(|n| d.join(n).exists()) {
            return true;
        }
        if d == root {
            break;
        }
        cur = d.parent();
    }
    false
}

const BIOME_CONFIG: &[&str] = &["biome.json", "biome.jsonc"];
const PRETTIER_CONFIG: &[&str] = &[
    ".prettierrc", ".prettierrc.json", ".prettierrc.js", ".prettierrc.cjs", ".prettierrc.mjs",
    ".prettierrc.yaml", ".prettierrc.yml", ".prettierrc.toml", "prettier.config.js", "prettier.config.cjs", "prettier.config.mjs",
];
const ESLINT_CONFIG: &[&str] = &[
    "eslint.config.js", "eslint.config.mjs", "eslint.config.cjs", "eslint.config.ts",
    ".eslintrc", ".eslintrc.js", ".eslintrc.cjs", ".eslintrc.json", ".eslintrc.yml",
];

fn ext(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase()
}

fn is_web(ext: &str) -> bool {
    matches!(ext, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "json" | "jsonc" | "json5" | "css" | "scss" | "less" | "html" | "htm" | "vue" | "svelte" | "md" | "markdown" | "mdx" | "yaml" | "yml" | "graphql")
}

pub struct ToolOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub tool: String,
}

fn run(cmd: Command, tool: String, stdin: Option<&str>, cwd: &Path) -> ToolOutput {
    run_within(cmd, tool, stdin, cwd, None)
}

/// `run`, ended when it takes longer than `limit`.
/// Runs a program for so long at most; whether it ended well.
#[cfg(target_os = "macos")]
pub fn done_within(cmd: Command, limit: std::time::Duration) -> bool {
    run_within(cmd, String::new(), None, &std::env::temp_dir(), Some(limit)).ok
}

fn run_within(mut cmd: Command, tool: String, stdin: Option<&str>, cwd: &Path, limit: Option<std::time::Duration>) -> ToolOutput {
    cmd.current_dir(cwd).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ToolOutput { ok: false, stdout: String::new(), stderr: e.to_string(), tool },
    };
    let mut child = child;
    let writer = stdin.map(|text| {
        let mut pipe = child.stdin.take().unwrap();
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        })
    });
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let pid = child.id();
    let watch = limit.map(|limit| {
        std::thread::spawn(move || {
            if wait.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                #[cfg(windows)]
                crate::system::windows::end_tree(pid);
                #[cfg(not(windows))]
                Command::new(if cfg!(target_os = "macos") { "/bin/kill" } else { "kill" }).args(["-9", &pid.to_string()]).status().ok();
            }
        })
    });
    let out = child.wait_with_output();
    drop(done);
    if let Some(w) = watch {
        let _ = w.join();
    }
    if let Some(w) = writer {
        let _ = w.join();
    }
    match out {
        Ok(o) => ToolOutput {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
            tool,
        },
        Err(e) => ToolOutput { ok: false, stdout: String::new(), stderr: e.to_string(), tool },
    }
}

/// How long a formatter may take before the file is saved without it.
const FORMAT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether files like this one can be formatted at all (with the right tool installed).
pub fn can_format(path: &Path) -> bool {
    let e = ext(path);
    is_web(&e) || matches!(e.as_str(), "java" | "rs" | "go" | "py" | "pyi" | "swift" | "sh" | "bash" | "zsh" | "lua" | "toml" | "sql" | "psql" | "pgsql" | "tsql") || matches!(e.as_str(), "tf" | "tfvars" | "hcl" | "tftest") || is_c(&e)
}

fn is_c(e: &str) -> bool {
    matches!(e, "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "c++" | "hh" | "hxx" | "h++" | "ipp" | "tpp" | "inl" | "ino" | "m" | "mm")
}

/// SQL laid out by the app itself. Refused when anything but spaces and capitals would change.
fn format_sql(e: &str, text: &str) -> Result<(String, String), String> {
    use crate::db::Kind;
    let kind = if e == "tsql" { Kind::SqlServer } else { Kind::Postgres };
    let out = crate::db::format::format_sql(kind, text) + "\n";
    let same = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    if same(&out) != same(text) {
        return Err("This SQL can't be laid out without changing it.".into());
    }
    Ok((out, "built-in SQL formatter".into()))
}

/// Formats `text` (the unsaved buffer) for `path`. Returns the formatted text.
pub fn format(root: &Path, path: &Path, text: &str) -> Result<(String, String), String> {
    if text.trim().is_empty() {
        return Ok((text.to_string(), "nothing".into()));
    }
    if text.lines().any(|l| l.starts_with("<<<<<<< ")) {
        return Err("Resolve the merge conflicts first".into());
    }
    let dir = path.parent().unwrap_or(root);
    let cwd = format_dir(dir, root);
    let e = ext(path);
    let p = path.to_string_lossy().to_string();
    let (cmd, name) = if is_web(&e) {
        let yaml = matches!(e.as_str(), "yml" | "yaml");
        // Biome doesn't format YAML; Prettier does.
        let biome = find_tool("biome", dir, root).filter(|_| !yaml);
        let prettier = find_tool("prettier", dir, root);
        let use_biome = biome.is_some() && (has_config(dir, root, BIOME_CONFIG) || !has_config(dir, root, PRETTIER_CONFIG) || prettier.is_none());
        if use_biome {
            let mut c = command(biome.as_ref().unwrap());
            c.args(["format", &format!("--stdin-file-path={p}")]);
            (c, "biome")
        } else if let Some(prettier) = prettier {
            let mut c = command(&prettier);
            c.args(["--stdin-filepath", &p]);
            (c, "prettier")
        } else if matches!(e.as_str(), "json") {
            // Built-in JSON formatter keeps key order; files with comments need a real formatter.
            let indent = if text.contains("\n    \"") && !text.contains("\n  \"") { "    " } else { "  " };
            return crate::datafiles::format_json(text, indent)
                .map(|out| (out, "built-in JSON formatter".to_string()))
                .ok_or_else(|| "Can't format: the JSON has errors (or comments — install Prettier or Biome for JSONC).".to_string());
        } else if yaml {
            return Err(missing_web(dir, root, "Install Prettier to format YAML (npm i -D prettier)."));
        } else {
            return Err(missing_web(dir, root, "No formatter found: install Prettier (npm i -D prettier) or Biome in the project"));
        }
    } else {
        if e == "java" {
            let (c, name) = crate::java::format_command(path, dir, root)?;
            let out = run_within(c, name.to_string(), Some(text), &cwd, Some(FORMAT_LIMIT));
            return if out.ok && !out.stdout.is_empty() { Ok((out.stdout, out.tool)) } else { Err(format!("{} failed:\n{}{}", out.tool, out.stderr, out.stdout)) };
        }
        if matches!(e.as_str(), "sql" | "psql" | "pgsql" | "tsql") {
            return format_sql(&e, text);
        }
        if matches!(e.as_str(), "py" | "pyi") {
            let Some((bin, name, args)) = python_formatter(&p, dir, root) else { return Err(format!("No Python formatter found. Install one: {}", crate::system::to_install("ruff", "ruff"))) };
            let mut c = command(&bin);
            c.args(args);
            return finish(run_within(c, name.into(), Some(text), &cwd, Some(FORMAT_LIMIT)));
        }
        let (name, args): (&str, Vec<String>) = match e.as_str() {
            "rs" => ("rustfmt", vec!["--emit".into(), "stdout".into(), "--edition".into(), rust_edition(dir)]),
            "go" => ("gofmt", vec![]),
            "swift" => ("swift-format", vec!["format".into(), "-".into()]),
            "toml" => ("taplo", vec!["fmt".into(), "-".into()]),
            "sh" | "bash" | "zsh" => ("shfmt", vec!["-".into()]),
            "lua" => ("stylua", vec!["-".into()]),
            // Terraform's own formatter (or OpenTofu's), reading stdin with `-`.
            "tf" | "tfvars" | "hcl" | "tftest" => {
                let name = if find_tool("terraform", dir, root).is_some() || find_tool("tofu", dir, root).is_none() { "terraform" } else { "tofu" };
                (name, vec!["fmt".into(), "-no-color".into(), "-".into()])
            }
            c if is_c(c) => ("clang-format", vec![format!("--assume-filename={p}")]),
            _ => return Err(format!("No formatter configured for .{e} files")),
        };
        let Some(bin) = find_tool(name, dir, root) else {
            let brew = match name {
                "gofmt" => "go",
                "rustfmt" => "rustup",
                n => n,
            };
            return Err(format!("{name} not found. Install it: {}", crate::system::to_install(name, brew)));
        };
        let mut c = command(&bin);
        c.args(args);
        (c, name)
    };
    finish(run_within(cmd, name.to_string(), Some(text), &cwd, Some(FORMAT_LIMIT)))
}

/// Why a web file has no formatter: the project may ask for one that isn't installed yet.
fn missing_web(dir: &Path, root: &Path, otherwise: &str) -> String {
    let asked = dir.ancestors().take_while(|d| d.starts_with(root)).any(|d| std::fs::read_to_string(d.join("package.json")).is_ok_and(|t| t.contains("\"prettier\"") || t.contains("\"@biomejs/biome\"")));
    if asked { "The project's formatter isn't installed: run npm install (or pnpm, yarn, bun) in it".into() } else { otherwise.into() }
}

fn finish(out: ToolOutput) -> Result<(String, String), String> {
    if out.ok && !out.stdout.is_empty() {
        Ok((out.stdout, out.tool))
    } else {
        Err(format!("{} failed:\n{}{}", out.tool, out.stderr, out.stdout))
    }
}

/// Lints `target` (a file, or the whole project when None).
pub fn lint(root: &Path, target: Option<&Path>) -> ToolOutput {
    let dir = target.and_then(|t| t.parent()).unwrap_or(root);
    let target_arg = target.map(|t| t.to_string_lossy().to_string()).unwrap_or_else(|| ".".into());
    let e = target.map(ext).unwrap_or_default();
    if target.is_none() || is_web(&e) {
        let eslint = find_tool("eslint", dir, root).filter(|_| has_config(dir, root, ESLINT_CONFIG));
        if let Some(eslint) = eslint {
            let mut c = command(&eslint);
            c.args([&target_arg]);
            return run(c, "eslint".into(), None, root);
        }
        if let Some(biome) = find_tool("biome", dir, root) {
            let mut c = command(&biome);
            c.args(["lint", "--colors=off", &target_arg]);
            return run(c, "biome lint".into(), None, root);
        }
    }
    let (name, args): (&str, Vec<String>) = match e.as_str() {
        "rs" => ("cargo", vec!["clippy".into(), "--message-format=short".into()]),
        "py" => ("ruff", vec!["check".into(), target_arg.clone()]),
        "sh" | "bash" | "zsh" => ("shellcheck", vec!["-f".into(), "gcc".into(), target_arg.clone()]),
        "go" => ("go", vec!["vet".into(), "./...".into()]),
        _ => {
            return ToolOutput {
                ok: false,
                stdout: String::new(),
                stderr: "No linter found. Install ESLint or Biome for JS/TS.".into(),
                tool: "lint".into(),
            };
        }
    };
    match find_tool(name, dir, root) {
        Some(bin) => {
            let mut c = command(&bin);
            c.args(args);
            run(c, name.into(), None, root)
        }
        None => ToolOutput { ok: false, stdout: String::new(), stderr: format!("{name} not found on PATH"), tool: name.into() },
    }
}

pub fn shell(root: &Path, line: &str) -> ToolOutput {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = command(Path::new("cmd.exe"));
        // As typed: `/s` takes off the outer quotes and leaves the ones inside alone.
        c.raw_arg(format!("/d /s /c \"{line}\""));
        return run(c, line.into(), None, root);
    }
    #[cfg(not(windows))]
    {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| crate::system::SHELL.into());
    let mut c = command(Path::new(&shell));
    c.args(["-c", line]);
    run(c, line.into(), None, root)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentStyle {
    Line(&'static str),
    Block(&'static str, &'static str),
}

/// How ⌘/ comments a line, per language (by file name first, then extension).
pub fn comment_style(path: Option<&Path>) -> CommentStyle {
    use CommentStyle::*;
    let Some(path) = path else { return Line("//") };
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let hash_names = [
        "dockerfile", "makefile", "gnumakefile", "procfile", "gemfile", "rakefile", "podfile", "brewfile", "vagrantfile",
        ".gitignore", ".gitattributes", ".gitmodules", ".dockerignore", ".npmrc", ".yarnrc", ".editorconfig", ".prettierignore",
        ".eslintignore", ".zshrc", ".zprofile", ".zshenv", ".bashrc", ".bash_profile", ".profile", ".envrc", "codeowners",
        ".htaccess", "requirements.txt", "pipfile", ".flake8", ".pylintrc", ".tool-versions", ".nvmrc", "caddyfile",
    ];
    if name.starts_with(".env") || crate::dockerfile::is_file(path) || hash_names.contains(&name.as_str()) {
        return Line("#");
    }
    match ext(path).as_str() {
        "py" | "pyi" | "sh" | "bash" | "zsh" | "fish" | "rb" | "toml" | "yaml" | "yml" | "pl" | "pm" | "r" | "conf" | "cfg"
        | "properties" | "mk" | "cmake" | "tf" | "tfvars" | "hcl" | "nix" | "ps1" | "graphql" | "gql" | "jl" | "ex" | "exs"
        | "cr" | "nim" | "coffee" | "dockerfile" | "env" | "gitignore" | "prisma" => Line("#"),
        "sql" | "lua" | "hs" | "elm" | "ada" => Line("--"),
        "ini" | "lisp" | "clj" | "cljs" | "el" | "scm" | "asm" | "s" => Line(";"),
        "tex" | "sty" | "erl" | "hrl" => Line("%"),
        "vim" => Line("\""),
        "bat" | "cmd" => Line("REM"),
        "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte" | "md" | "mdx" | "markdown" | "plist" | "xaml" | "csproj" => Block("<!--", "-->"),
        "css" => Block("/*", "*/"),
        // JS/TS/JSX, Rust, Go, C-family, Swift, Kotlin, Java, SCSS/LESS, JSON(C)…
        _ => Line("//"),
    }
}

pub fn find_named(name: &str, dir: &Path, root: &Path) -> Option<PathBuf> {
    find_tool(name, dir, root)
}

/// ESLint, only when the project actually configures it.
pub fn find_eslint(dir: &Path, root: &Path) -> Option<PathBuf> {
    find_tool("eslint", dir, root).filter(|_| has_config(dir, root, ESLINT_CONFIG))
}

/// Runs a tool: (exited successfully, stdout, stderr). Diagnostic formats are printed on stdout.
pub fn run_tool(bin: &Path, args: &[&str], cwd: &Path) -> (bool, String, String) {
    let mut c = command(bin);
    c.args(args);
    let out = run(c, String::new(), None, cwd);
    (out.ok, out.stdout, out.stderr)
}

#[cfg(test)]
mod tests {

    #[cfg(unix)]
    #[test]
    fn a_path_of_the_systems_alone_is_not_a_shells() {
        for p in ["/usr/bin:/bin:/usr/sbin:/sbin", "/usr/local/bin:/usr/bin:/bin"] {
            assert!(super::bare(p), "{p}: the shell is asked");
        }
        assert!(!super::bare("/opt/homebrew/bin:/usr/bin:/bin") && !super::bare("/home/sam/.cargo/bin:/usr/bin"));
    }
    use super::{CommentStyle::*, comment_style};
    use std::path::Path;

    #[test]
    fn comment_styles_per_language() {
        let st = |p: &str| comment_style(Some(Path::new(p)));
        assert_eq!(st(".env"), Line("#"));
        assert_eq!(st(".env.local"), Line("#"));
        assert_eq!(st("app.yml"), Line("#"));
        assert_eq!(st("Dockerfile"), Line("#"));
        assert_eq!(st("index.html"), Block("<!--", "-->"));
        assert_eq!(st("site.css"), Block("/*", "*/"));
        assert_eq!(st("site.scss"), Line("//"));
        assert_eq!(st("app.tsx"), Line("//"));
        assert_eq!(st("q.sql"), Line("--"));
        assert_eq!(st("README.md"), Block("<!--", "-->"));
    }
}

#[cfg(test)]
mod live_format {
    /// Formats a messy TS snippet with the project's formatter (OSKL_TS_PROJECT, skipped otherwise).
    #[test]
    fn formats_with_project_tool() {
        let Ok(dir) = std::env::var("OSKL_TS_PROJECT") else { return };
        let root = std::path::PathBuf::from(dir);
        let file = root.join("src/app.ts");
        let (out, tool) = super::format(&root, &file, "const   x={a:1,b:2}\nexport   function f( ){return x}\n").expect("formats");
        println!("{tool}:\n{out}");
        assert!(out.contains("const x = { a: 1, b: 2 };"));
    }
}

#[cfg(test)]
mod terraform_tests {
    /// Runs only where terraform (or tofu) is installed.
    #[test]
    fn formats_java_when_a_formatter_is_installed() {
        let dir = std::env::temp_dir().join(format!("oskl-fmt-java-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("A.java");
        match super::format(&dir, &file, "class A{void f(){int x=1;}}\n") {
            // (Older clang-formats keep the short method on one line.)
            Ok((out, _)) => assert!(out.starts_with("class A {\n  void f() {") && out.contains("int x = 1;") && out.ends_with("}\n}\n"), "{out}"),
            Err(e) => assert!(e.contains("No Java formatter"), "{e}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn formats_terraform() {
        let dir = std::env::temp_dir().join(format!("oskl-tf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.tf");
        match super::format(&dir, &file, "resource \"a\" \"b\" {\nx=1\n  longer_name=\"y\"\n}\n") {
            Ok((out, tool)) => {
                assert_eq!(out, "resource \"a\" \"b\" {\n  x           = 1\n  longer_name = \"y\"\n}\n");
                assert!(tool.contains("terraform") || tool.contains("tofu"), "{tool}");
            }
            Err(e) => assert!(e.contains("not found"), "only a missing tool may fail: {e}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

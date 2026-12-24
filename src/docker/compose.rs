//! Compose projects: those with containers, and those only a file in the project's folder tells
//! of. What Compose does is done by `docker compose` (or the older `docker-compose`), told which
//! engine like everything else.

use super::{Container, Engine};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A project: its name, where it is, and the files that describe it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub folder: Option<PathBuf>,
    /// The first is the main one. None that are still there: only its containers are known.
    pub files: Vec<PathBuf>,
}

/// The names Compose looks for, in its order, and what adds to each.
const MAIN: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"];
const MORE: [&str; 4] = ["compose.override.yaml", "compose.override.yml", "docker-compose.override.yml", "docker-compose.override.yaml"];

impl Project {
    /// The project a Compose file is of. (Another variant, `compose.dev.yaml`, is used alone.)
    pub fn of_file(file: &Path) -> Project {
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut files = vec![file.to_path_buf()];
        if file.file_name().is_some_and(|n| MAIN.iter().any(|m| n == *m)) {
            files.extend(MORE.iter().map(|m| folder.join(m)).find(|p| p.is_file()));
        }
        let text = std::fs::read_to_string(file).unwrap_or_default();
        Project { name: name(&text, &folder), folder: Some(folder), files }
    }

    /// The project containers say they're part of.
    pub fn of_containers(name: &str, all: &[Container]) -> Project {
        let one = all.iter().find(|c| c.project.as_deref() == Some(name));
        let files: Vec<PathBuf> = one.map(|c| c.files.iter().filter(|f| f.is_file()).cloned().collect()).unwrap_or_default();
        Project { name: name.to_string(), folder: one.and_then(|c| c.folder.clone()), files }
    }

    /// The services its files name.
    pub fn services(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in &self.files {
            for (s, _) in crate::composefile::services(&std::fs::read_to_string(f).unwrap_or_default()) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out
    }
}

/// The name Compose gives a project: the file's own, `COMPOSE_PROJECT_NAME` in `.env`, else the
/// folder's, in small letters without what it doesn't take.
fn name(text: &str, folder: &Path) -> String {
    let env = || std::fs::read_to_string(folder.join(".env")).ok()?.lines().find_map(|l| l.trim().strip_prefix("COMPOSE_PROJECT_NAME=").map(|v| v.trim().trim_matches(['"', '\'']).to_string()));
    crate::composefile::name(text).or_else(env).unwrap_or_else(|| {
        let n: String = folder.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        n.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_')).collect::<String>().trim_start_matches(['-', '_']).to_string()
    })
}

/// The projects in these folders, up to three levels in (not where packages are).
pub fn find(roots: &[PathBuf]) -> Vec<Project> {
    fn walk(dir: &Path, deep: usize, out: &mut Vec<Project>) {
        let all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        let main = MAIN.iter().map(|m| dir.join(m)).find(|p| all.contains(p));
        // Without a main one, each of the others is a way to start it: the first by name.
        let file = main.or_else(|| {
            let mut others: Vec<&PathBuf> = all.iter().filter(|p| crate::composefile::is_file(p) && !p.file_name().is_some_and(|n| MORE.iter().any(|m| n == *m)) && p.is_file()).collect();
            others.sort();
            others.first().map(|p| p.to_path_buf())
        });
        if let Some(f) = file {
            let p = Project::of_file(&f);
            if !out.iter().any(|o| o.name == p.name) {
                out.push(p);
            }
        }
        if deep == 0 || out.len() > 40 {
            return;
        }
        let mut dirs: Vec<PathBuf> = all.into_iter().filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.') || matches!(&*n.to_string_lossy(), "node_modules" | "target" | "vendor" | "dist" | "build" | "venv"))).collect();
        dirs.sort();
        dirs.iter().for_each(|d| walk(d, deep - 1, out));
    }
    let mut out = Vec::new();
    roots.iter().for_each(|r| walk(r, 3, &mut out));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Makes what isn't there or has changed, and starts it all.
    Up,
    /// The same with its images built again.
    Rebuild,
    /// Newer images, then as Up.
    Pull,
    /// Stops and deletes its containers and networks. Its volumes stay.
    Down,
    /// Everything it writes, as it's written.
    Logs,
}

impl Do {
    pub fn doing(self) -> &'static str {
        match self {
            Do::Up => "Starting…",
            Do::Rebuild => "Building…",
            Do::Pull => "Updating its images…",
            Do::Down => "Taking it down…",
            Do::Logs => "",
        }
    }

    fn words(self) -> &'static [&'static str] {
        match self {
            Do::Up => &["up", "--detach"],
            Do::Rebuild => &["up", "--detach", "--build"],
            Do::Pull => &["up", "--detach", "--pull", "always"],
            Do::Down => &["down"],
            Do::Logs => &["logs", "--follow", "--tail", "500"],
        }
    }
}

/// How Compose is run here: `docker compose`, or the older program of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Plugin(PathBuf),
    Alone(PathBuf),
}

/// Looked for once: neither is there on some computers (a Homebrew `docker` comes without).
pub fn tool() -> Option<&'static Tool> {
    static FOUND: OnceLock<Tool> = OnceLock::new();
    if let Some(t) = FOUND.get() {
        return Some(t);
    }
    let plugin = super::program().filter(|d| super::run(super::quiet(crate::tools::command(d)).args(["compose", "version"]), 10).is_ok()).map(Tool::Plugin);
    let found = plugin.or_else(|| super::find("docker-compose", &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]).map(Tool::Alone))?;
    Some(FOUND.get_or_init(|| found))
}

/// What to say when there's none.
pub fn missing() -> String {
    format!("Docker Compose isn't installed. {}", if cfg!(target_os = "macos") { "Install it with: brew install docker-compose, then follow what it says at the end." } else { "It's the package docker-compose-plugin, or in Docker Desktop." })
}

/// The program and its arguments for something done to a project.
pub fn command(tool: &Tool, e: &Engine, p: &Project, what: Do) -> (PathBuf, Vec<String>) {
    let mut args = Vec::new();
    let program = match tool {
        Tool::Plugin(d) => {
            args.extend(e.towards());
            args.push("compose".into());
            d.clone()
        }
        Tool::Alone(d) => {
            args.extend(e.towards());
            d.clone()
        }
    };
    args.extend(["--project-name".into(), p.name.clone()]);
    for f in &p.files {
        args.extend(["--file".into(), f.to_string_lossy().into_owned()]);
    }
    if let Some(d) = p.folder.as_ref().filter(|_| !p.files.is_empty()) {
        args.extend(["--project-directory".into(), d.to_string_lossy().into_owned()]);
    }
    args.extend(what.words().iter().map(|w| w.to_string()));
    (program, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_found_and_named_as_compose_does() {
        let dir = std::env::temp_dir().join(format!("oskl-compose-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let put = |p: &str, t: &str| {
            let p = dir.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        put("My Shop.v2/compose.yaml", "services:\n  web:\n    image: a\n");
        put("My Shop.v2/compose.override.yaml", "services:\n  web:\n    ports: []\n  db:\n    image: b\n");
        put("My Shop.v2/docker-compose.yml", "services: {}\n");
        put("named/docker-compose.yml", "name: bookshelf\nservices: {}\n");
        put("env/compose.yml", "services: {}\n");
        put("env/.env", "A=1\nCOMPOSE_PROJECT_NAME=\"from-env\"\n");
        put("other/docker-compose.local.yml", "services: {}\n");
        put("node_modules/x/compose.yml", "services: {}\n");
        let all = find(std::slice::from_ref(&dir));
        assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["myshopv2", "from-env", "bookshelf", "other"]);
        assert_eq!(all[0].files, [dir.join("My Shop.v2/compose.yaml"), dir.join("My Shop.v2/compose.override.yaml")]);
        assert_eq!(all[0].services(), ["web", "db"]);
        let e = Engine { name: "colima".into(), host: "unix:///x".into(), current: true, context: Some("colima".into()) };
        let (_, args) = command(&Tool::Plugin("docker".into()), &e, &all[2], Do::Up);
        let file = dir.join("named").join("docker-compose.yml").to_string_lossy().into_owned();
        assert_eq!(args, ["--context", "colima", "compose", "--project-name", "bookshelf", "--file", &file, "--project-directory", &dir.join("named").to_string_lossy(), "up", "--detach"]);
        let gone = Project { name: "old".into(), ..Default::default() };
        let (_, args) = command(&Tool::Alone("docker-compose".into()), &Engine { context: None, ..e }, &gone, Do::Logs);
        assert_eq!(args[..4], ["--host", "unix:///x", "--project-name", "old"], "known by its containers alone");
        std::fs::remove_dir_all(&dir).ok();
    }
}

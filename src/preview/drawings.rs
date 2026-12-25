//! Diagrams on a page that isn't a preview (a note): drawn from their text by the same code, in the
//! background. While a new one is made, or when its text can't be drawn, the last good one stays. A
//! page's drawings are its own: gone (pictures, files) once it doesn't show them.

use super::*;
use std::collections::{HashMap, HashSet};

pub struct Drawings {
    owner: u64,
    images: Entity<RetainAllImageCache>,
    /// What each place on the page shows: which drawing, and its text.
    shown: HashMap<usize, (u64, Diagram, String)>,
    /// Being drawn, by place: one at a time, so typing doesn't line up a drawing per letter.
    busy: HashSet<usize>,
    /// The places drawn in this frame, and the pictures they're made of.
    seen: HashSet<usize>,
    tiles: HashSet<PathBuf>,
    /// Every drawing made and not let go of yet, and the pictures decoded.
    made: HashMap<u64, PathBuf>,
    decoded: HashSet<PathBuf>,
}

impl Drawings {
    pub fn new(cx: &mut App) -> Drawings {
        let images = RetainAllImageCache::new(cx);
        let owner = images.entity_id().as_u64();
        Drawings { owner, images, shown: HashMap::new(), busy: HashSet::new(), seen: HashSet::new(), tiles: HashSet::new(), made: HashMap::new(), decoded: HashSet::new() }
    }

    /// The pictures' cache of this page: other pictures on it can use it too.
    pub fn images(&self) -> &Entity<RetainAllImageCache> {
        &self.images
    }

    /// The diagram of `src` at a place of the page, no wider than `wide` (None: there's none yet),
    /// and what's wrong with the text. `mine` finds these in the view.
    pub fn draw<T: 'static>(&mut self, place: usize, src: &str, wide: f32, mine: fn(&mut T) -> &mut Drawings, cx: &mut Context<T>) -> (Option<AnyElement>, Option<String>) {
        self.seen.insert(place);
        if src.trim().is_empty() {
            self.shown.remove(&place);
            return (None, None);
        }
        let mut wrong = None;
        match mermaid_job(src, self.owner) {
            Err(key) => match DIAGRAMS.lock().unwrap().get(&key).cloned() {
                Some(Ok(d)) => {
                    self.made.insert(key, d.path.clone());
                    self.shown.insert(place, (key, d, src.to_string()));
                }
                Some(Err(e)) => wrong = Some(e),
                None => {}
            },
            Ok(job) => {
                if self.busy.insert(place) {
                    let draw = cx.background_executor().spawn(async move { job.draw() });
                    cx.spawn(async move |view, cx| {
                        let _ = draw.await;
                        view.update(cx, |v, cx| {
                            mine(v).busy.remove(&place);
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
        let el = self.shown.get(&place).map(|(_, d, src)| {
            let md = Markdown(vec![Block::Mermaid(Ok(d.clone()), src.clone())]);
            let (el, tiles) = md.render_wide(&self.images, wide);
            self.tiles.extend(tiles);
            el
        });
        (el, wrong)
    }

    /// Before a frame.
    pub fn begin(&mut self) {
        self.seen.clear();
        self.tiles.clear();
    }

    /// Blocks came or went: places are other ones now. (What's shown is found again by its text.)
    pub fn moved(&mut self) {
        self.shown.clear();
    }

    /// After a frame: what isn't shown any more is let go of. `others`: the page's other pictures.
    pub fn settle(&mut self, others: HashSet<PathBuf>, window: &mut Window, cx: &mut App) {
        self.shown.retain(|place, _| self.seen.contains(place));
        let keep: HashSet<u64> = self.shown.values().map(|s| s.0).collect();
        let gone: Vec<PathBuf> = self.made.extract_if(|k, _| !keep.contains(k)).map(|(_, p)| p).collect();
        for path in gone {
            forget_diagram(&path, window, cx);
        }
        let now: HashSet<PathBuf> = self.tiles.iter().cloned().chain(others).collect();
        if now != self.decoded {
            self.images.update(cx, |c, cx| {
                for p in self.decoded.difference(&now) {
                    c.remove(&Resource::Path(Arc::from(p.as_path())), window, cx);
                }
            });
            self.decoded = now;
        }
    }

    #[cfg(test)]
    pub fn made(&self) -> Vec<PathBuf> {
        self.made.values().cloned().collect()
    }
}

/// The page closed: its files go too. (The pictures go with their cache.)
impl Drop for Drawings {
    fn drop(&mut self) {
        for path in self.made.values() {
            DIAGRAMS.lock().unwrap().retain(|_, v| v.as_ref().map_or(true, |x| x.path != *path));
            let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().map(|s| s.to_string_lossy().to_string())) else { continue };
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().starts_with(&stem) {
                    std::fs::remove_file(e.path()).ok();
                }
            }
        }
    }
}

/// How a text that's Mermaid starts: what kind of diagram it is.
pub fn is_mermaid(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%"));
    let Some(first) = lines.next() else { return false };
    let word = first.split([' ', ':', ';']).next().unwrap_or("");
    let rest = first[word.len()..].trim_start_matches([' ', ';']).trim();
    lines.next().is_some()
        && match word {
            // (Words of their own too: the direction, or nothing, must follow.)
            "graph" | "flowchart" | "flowchart-elk" => ["TB", "TD", "BT", "RL", "LR"].iter().any(|d| rest.trim_end_matches(';').split(' ').next() == Some(*d)),
            "pie" => rest.is_empty() || rest.starts_with("title") || rest.starts_with("showData"),
            "timeline" | "journey" | "gantt" | "mindmap" | "kanban" | "architecture-beta" | "packet-beta" | "radar-beta" | "treemap-beta" | "block-beta" | "sankey-beta" | "xychart-beta" => rest.is_empty() || word == "xychart-beta",
            "sequenceDiagram" | "classDiagram" | "classDiagram-v2" | "stateDiagram" | "stateDiagram-v2" | "erDiagram" | "gitGraph" | "quadrantChart" | "requirementDiagram" | "C4Context" | "C4Container" | "C4Component" | "zenuml" => true,
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mermaid_is_known_by_its_first_line() {
        for yes in ["flowchart LR\n  A --> B", "graph TD;\nA-->B;", "%% a note\nsequenceDiagram\n  A->>B: hi", "pie title Books\n  \"Atlases\" : 3", "erDiagram\n  A ||--o{ B : has", "gantt\n  title Plan"] {
            assert!(super::is_mermaid(yes), "{yes}");
        }
        for no in ["graph of the year\nmore", "flowchart LR", "timeline of the shop\n1990", "pie recipe\napples", "# Title\ntext", "", "gantt charts are nice\nyes"] {
            assert!(!super::is_mermaid(no), "{no}");
        }
    }
}

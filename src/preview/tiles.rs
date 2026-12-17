use super::*;

thread_local! {
    /// Pixels per point of the display the window is on (2 on a Retina screen).
    static DISPLAY: std::cell::Cell<f32> = const { std::cell::Cell::new(2.) };
}

pub fn set_display_scale(scale: f32) {
    DISPLAY.with(|d| d.set(scale));
}

/// The step a diagram is drawn at to show at `scale` times its size: about one picture pixel
/// per screen pixel (shrunk much more than that, thin lines go missing). GPUI draws an SVG at
/// twice its size, so half of it. In steps of a tenth, so resizing doesn't make a new picture
/// every frame.
pub(super) fn step_for(scale: f32) -> f32 {
    let want = scale * DISPLAY.with(|d| d.get()) / 2.;
    ((want.max(0.1).log2() * 8. - 0.01).ceil() / 8.).exp2()
}

/// `step_for`, within the pixel budget.
pub(super) fn sharp_step(d: &Diagram, scale: f32, zoomed: bool) -> f32 {
    let max = if zoomed { MAX_SHARP_PIXELS_ZOOMED } else { MAX_SHARP_PIXELS };
    step_for(scale).min((max / (d.w * d.h).max(1.)).sqrt())
}

/// The visible area grown by `screens` of its height above and below.
pub(super) fn around(area: Bounds<Pixels>, screens: f32) -> Bounds<Pixels> {
    let reach = area.size.height * screens;
    Bounds::new(point(area.left(), area.top() - reach), size(area.size.width, area.size.height + reach * 2.))
}

/// One tile of a diagram drawn at some step: its file, and where it sits in the drawing (pixels).
#[derive(Clone)]
pub(super) struct Tile {
    pub(super) path: PathBuf,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

/// Tiles are at most this many pixels a side, within GPUI's standard 1024-pixel textures.
pub(super) const TILE: f32 = 1024.;

/// A diagram drawn at `step`, as tiles of at most TILE pixels (each an SVG of its part, written
/// once); a diagram that fits is one tile.
pub(super) fn tiles(d: &Diagram, step: f32) -> Vec<Tile> {
    tiles_within(d, step, (0., 0., d.w, d.h))
}

/// The tiles that cover a part of it: left, top, right and bottom, in its own size.
pub(super) fn tiles_within(d: &Diagram, step: f32, (left, top, right, bottom): (f32, f32, f32, f32)) -> Vec<Tile> {
    let (rw, rh) = ((d.w * step).max(1.).ceil(), (d.h * step).max(1.).ceil());
    let (cols, rows) = ((rw / TILE).ceil() as usize, (rh / TILE).ceil() as usize);
    let mut svg: Option<Option<String>> = None;
    let span = |from: f32, to: f32, n: usize| ((from * step / TILE).max(0.) as usize)..((to * step / TILE).ceil().max(0.) as usize).min(n);
    let mut out = Vec::new();
    for r in span(top, bottom, rows) {
        for c in span(left, right, cols) {
            let (x, y) = (c as f32 * TILE, r as f32 * TILE);
            let (w, h) = ((rw - x).min(TILE), (rh - y).min(TILE));
            let path = d.path.with_extension(format!("x{}.t{c}-{r}.svg", (step * 100.).round() as u32));
            if !path.exists()
                && let Some(text) = svg.get_or_insert_with(|| std::fs::read_to_string(&d.path).ok())
            {
                std::fs::write(&path, crop_svg(text, d.w, d.h, step, (x, y, w, h))).ok();
            }
            out.push(Tile { path, x, y, w, h });
        }
    }
    out
}

/// The part (x, y, w, h, in pixels at `step`) of an SVG `w0` x `h0` drawn at `step` times its
/// size, as an SVG of its own: the same drawing seen through a smaller viewBox.
pub(super) fn crop_svg(svg: &str, w0: f32, h0: f32, step: f32, (x, y, w, h): (f32, f32, f32, f32)) -> String {
    let Some(end) = svg.find('>') else { return svg.to_string() };
    let Some(start) = svg[..end].find("<svg") else { return svg.to_string() };
    let mut head = svg[start..end].to_string();
    let attr = |head: &str, name: &str| -> Option<String> {
        let at = head.find(&format!(" {name}=\""))? + name.len() + 3;
        head[at..].split('"').next().map(String::from)
    };
    let vb: Vec<f32> = attr(&head, "viewBox").map(|v| v.split([' ', ',']).filter_map(|n| n.parse().ok()).collect()).unwrap_or_default();
    let (vx, vy, vw, vh) = if vb.len() == 4 { (vb[0], vb[1], vb[2], vb[3]) } else { (0., 0., w0, h0) };
    // SVG units per pixel at this step.
    let (ux, uy) = (vw / (w0 * step), vh / (h0 * step));
    for name in ["width", "height", "viewBox", "preserveAspectRatio", "style"] {
        if let Some(at) = head.find(&format!(" {name}=\"")) {
            let rest = at + name.len() + 3;
            if let Some(close) = head[rest..].find('"') {
                head.replace_range(at..rest + close + 1, "");
            }
        }
    }
    head.push_str(&format!(" viewBox=\"{} {} {} {}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"", vx + x * ux, vy + y * uy, w * ux, h * uy));
    format!("{}{}{}", &svg[..start], head, &svg[end..])
}

/// An SVG's size: its width/height, else its viewBox.
pub(super) fn svg_size(svg: &str) -> Option<(f32, f32)> {
    let head = &svg[..svg.find('>')?];
    let attr = |name: &str| {
        let at = head.find(&format!(" {name}=\""))? + name.len() + 3;
        head[at..].split('"').next()
    };
    let num = |v: &str| v.trim_end_matches("px").parse::<f32>().ok();
    if let (Some(w), Some(h)) = (attr("width").and_then(num), attr("height").and_then(num)) {
        return Some((w, h));
    }
    let vb: Vec<f32> = attr("viewBox")?.split([' ', ',']).filter_map(|v| v.parse().ok()).collect();
    (vb.len() == 4).then(|| (vb[2], vb[3]))
}

/// A page's diagram drawn to `file`.
/// The page's diagrams in order (none where one failed or is still being drawn).
pub(super) fn diagram_order(blocks: &[Block]) -> Vec<Option<Diagram>> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Mermaid(d, _) => out.push(d.as_ref().ok().cloned()),
            Block::MermaidPending => out.push(None),
            Block::Quote(_, inner) | Block::Footnote(_, inner) => out.extend(diagram_order(inner)),
            Block::List(_, items) => out.extend(items.iter().flat_map(|i| diagram_order(&i.blocks))),
            _ => {}
        }
    }
    out
}

pub(super) fn find_diagram(blocks: &[Block], file: &Path) -> Option<Diagram> {
    blocks.iter().find_map(|b| match b {
        Block::Mermaid(Ok(d), _) if d.path == file => Some(d.clone()),
        Block::Mermaid(Ok(d), _) if d.stand_in.as_ref().is_some_and(|s| s.path == file) => d.stand_in.as_deref().cloned(),
        Block::Quote(_, inner) | Block::Footnote(_, inner) => find_diagram(inner, file),
        Block::List(_, items) => items.iter().find_map(|i| find_diagram(&i.blocks, file)),
        _ => None,
    })
}

/// The diagram files a page shows (in lists and quotes too).
pub(super) fn diagram_files(blocks: &[Block]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Mermaid(Ok(d), _) => {
                out.push(d.path.clone());
                out.extend(d.stand_in.as_ref().map(|s| s.path.clone()));
            }
            Block::Quote(_, inner) | Block::Footnote(_, inner) => out.extend(diagram_files(inner)),
            Block::List(_, items) => out.extend(items.iter().flat_map(|i| diagram_files(&i.blocks))),
            _ => {}
        }
    }
    out
}

/// Frees a diagram no longer shown: its decoded picture, its file, and its cache entry.
pub(super) fn forget_diagram(path: &Path, window: &mut Window, cx: &mut App) {
    release(path, window, cx);
    std::fs::remove_file(path).ok();
    // Its sharp copies (name.x200.svg…).
    if let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().map(|s| s.to_string_lossy().to_string())) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&format!("{stem}.x")) && name.ends_with(".svg") {
                release(&e.path(), window, cx);
                std::fs::remove_file(e.path()).ok();
            }
        }
    }
    DIAGRAMS.lock().unwrap().retain(|_, v| v.as_ref().map(|x| x.path.as_path() != path).unwrap_or(true));
}

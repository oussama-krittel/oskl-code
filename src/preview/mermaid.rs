use super::*;

// ---------------------------------------------------------------- Mermaid

/// Diagrams drawn, by their text and colors: unchanged ones aren't drawn again while typing.
pub(super) static DIAGRAMS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, Result<Diagram, String>>>> = std::sync::LazyLock::new(Default::default);
/// Diagrams being drawn now (so a page rebuilt meanwhile doesn't start them again).
pub(super) static DRAWING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<u64>>> = std::sync::LazyLock::new(Default::default);

thread_local! {
    /// Diagrams the page being built waits for: the preview draws them in the background.
    pub(super) static PENDING: std::cell::RefCell<Vec<DiagramJob>> = Default::default();
    /// The page's diagrams before this rebuild, in order: each stands in for the one in its
    /// place until that one is drawn and loaded.
    pub(super) static PREVIOUS: std::cell::RefCell<Vec<Option<Diagram>>> = Default::default();
}

/// A diagram to draw: its text, and the theme's colors (taken on the main thread).
pub(super) struct DiagramJob {
    pub(super) key: u64,
    pub(super) src: String,
    pub(super) config: serde_json::Value,
}

impl DiagramJob {
    /// Draws it to an SVG file (pure Rust, no browser), keeps the result, and returns it.
    pub(super) fn draw(self) -> Result<Diagram, String> {
        let key = self.key;
        let result = render(&self.src, self.config).and_then(|svg| {
            let (w, h) = svg_size(&svg).ok_or("the drawing has no size")?;
            let path = std::env::temp_dir().join(format!("oskl-mermaid-{}-{key:x}.svg", std::process::id()));
            std::fs::write(&path, &svg).map_err(|e| e.to_string())?;
            Ok(Diagram { path, w, h, stand_in: None })
        });
        DIAGRAMS.lock().unwrap().insert(key, result.clone());
        DRAWING.lock().unwrap().remove(&key);
        result
    }
}

/// A Mermaid diagram in the theme's colors, if it's drawn already; otherwise it's queued
/// for the preview to draw in the background, and the page shows a placeholder meanwhile.
pub(super) fn mermaid(src: &str) -> Option<Result<Diagram, String>> {
    let job = match mermaid_job(src, 0) {
        Ok(job) => job,
        Err(key) => return DIAGRAMS.lock().unwrap().get(&key).cloned(),
    };
    if DRAWING.lock().unwrap().insert(job.key) {
        PENDING.with(|p| p.borrow_mut().push(job));
    }
    None
}

/// The job to draw a diagram, or its key when it's drawn already.
/// `owner`: 0 for pages, which share a drawing; a tab's own id keeps its files apart from
/// theirs, so either can close.
pub(super) fn mermaid_job(src: &str, owner: u64) -> Result<DiagramJob, u64> {
    let bg = theme::bg_editor().to_rgb();
    let dark = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b < 0.5;
    let hex = |c: Hsla| {
        let c = c.to_rgb();
        format!("#{:02x}{:02x}{:02x}", (c.r * 255.).round() as u8, (c.g * 255.).round() as u8, (c.b * 255.).round() as u8)
    };
    let key = hash(&format!("{src}\u{0}{owner}\u{0}{}\u{0}{}\u{0}{}", hex(theme::bg_editor()), hex(theme::fg()), hex(theme::accent())));
    if DIAGRAMS.lock().unwrap().contains_key(&key) {
        return Err(key);
    }
    Ok(DiagramJob { key, src: src.to_string(), config: diagram_config(dark, &hex) })
}

/// A Mermaid diagram as an SVG on a light page, its text turned into shapes so any viewer
/// shows it (exports). None when it can't be drawn.
pub(crate) fn mermaid_svg(src: &str) -> Option<String> {
    render(src, serde_json::json!({ "theme": "neutral", "look": "classic", "layout": "dagre", "fontFamily": FONT })).ok()
}

const FONT: &str = if cfg!(target_os = "macos") { "Helvetica, Arial, sans-serif" } else { "DejaVu Sans" };
const EMOJI: &str = if cfg!(target_os = "macos") { "Apple Color Emoji" } else if cfg!(windows) { "Segoe UI Emoji" } else { "Noto Color Emoji" };

/// `src` laid out as Mermaid does and drawn as an SVG, its text as shapes.
fn render(src: &str, config: serde_json::Value) -> Result<String, String> {
    let page = config["themeVariables"]["background"].as_str().map(String::from);
    let grid = config["themeVariables"]["gridColor"].as_str().unwrap_or("#c8c8c8").to_string();
    use merman::{MermaidEngine, Renderer, SourcePresentationConfig, svg::SvgPipeline};
    // A diagram the renderer can't handle shows its source, never takes the app down.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Today's date, for a Gantt chart's line; the rest stays the same from draw to draw.
        let clock = merman::model::runtime::RuntimePolicy::deterministic().try_with_system_clock().and_then(|p| p.try_with_system_time_zone()).map_err(|e| e.to_string())?;
        let renderer = Renderer::builder()
            .with_svg_pipeline(SvgPipeline::resvg_safe())
            .with_line_width_measurer(|text, style| text_width(text, style.font_size, style.font_weight.as_deref()))
            .build()
            .map_err(|e| e.to_string())?
            .with_presentation_engine(MermaidEngine::new().with_site_config(SourcePresentationConfig::from_value(config)).with_runtime_policy(clock));
        let svg = renderer.render_svg(src).map_err(|e| e.to_string().lines().next().unwrap_or("not valid Mermaid").to_string())?;
        // usvg takes `currentColor` (a Gantt chart's grid) for black.
        let svg = svg.svg().replace("currentColor", &grid);
        let svg = outline_text(&emoji_in_emoji_font(&svg)).unwrap_or(svg);
        Ok(match page {
            Some(page) => on_page(svg, &page),
            None => svg,
        })
    }))
    .unwrap_or_else(|_| Err("the renderer couldn't draw this diagram".into()))
}

/// The drawing on the page's color: shown scaled, the edges of a see-through picture get a
/// dark fringe (grey boxes around labels, rough text).
pub(super) fn on_page(mut svg: String, color: &str) -> String {
    let Some(end) = svg.find("<svg").and_then(|at| svg[at..].find('>').map(|e| at + e + 1)) else { return svg };
    // Far past any drawing, wherever its viewBox starts.
    svg.insert_str(end, &format!("<rect x=\"-100000\" y=\"-100000\" width=\"1000000\" height=\"1000000\" fill=\"{color}\"/>"));
    svg
}

/// How wide a line of text is as `outline_text` draws it, so boxes fit their labels.
pub(super) fn text_width(text: &str, size: f64, weight: Option<&str>) -> Option<f64> {
    if text.is_empty() {
        return Some(0.);
    }
    let weight = weight.unwrap_or("normal");
    // Between two bars, so spaces at the ends count. Measured at 100 px: a width grows with the size.
    let at_100 = width_at_100(text, weight)? - width_at_100("", weight)?;
    Some(at_100 * size / 100.)
}

/// `|text|` at 100 px. Kept for every diagram: they share most of their words.
fn width_at_100(text: &str, weight: &str) -> Option<f64> {
    static WIDTHS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<(String, String), f64>>> = std::sync::LazyLock::new(Default::default);
    let key = (text.to_string(), weight.to_string());
    if let Some(w) = WIDTHS.lock().unwrap().get(&key) {
        return Some(*w);
    }
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><text xml:space=\"preserve\" y=\"100\" font-family=\"{FONT}\" font-weight=\"{weight}\" font-size=\"100\">|{escaped}|</text></svg>");
    let tree = usvg::Tree::from_str(&emoji_in_emoji_font(&svg), &svg_options()).ok()?;
    fn first_text(g: &usvg::Group) -> Option<f64> {
        g.children().iter().find_map(|n| match n {
            usvg::Node::Text(t) => Some(t.bounding_box().width() as f64),
            usvg::Node::Group(g) => first_text(g),
            _ => None,
        })
    }
    let w = first_text(tree.root())?;
    WIDTHS.lock().unwrap().insert(key, w);
    Some(w)
}

/// A diagram drawn right away (tests).
#[cfg(test)]
pub(super) fn mermaid_now(src: &str) -> Result<Diagram, String> {
    match mermaid_job(src, 0) {
        Ok(job) => job.draw(),
        Err(key) => DIAGRAMS.lock().unwrap()[&key].clone(),
    }
}

/// Mermaid's settings with the theme's own colors: its background and text, nodes tinted with
/// its accent, notes with its yellow, and the theme's hues for charts, mind maps and branches.
pub(super) fn diagram_config(dark: bool, hex: &dyn Fn(Hsla) -> String) -> serde_json::Value {
    let bg = theme::bg_editor();
    let blend = |a: Hsla, t: f32| -> Hsla {
        let (a, b) = (a.to_rgb(), bg.to_rgb());
        gpui::Rgba { r: b.r + (a.r - b.r) * t, g: b.g + (a.g - b.g) * t, b: b.b + (a.b - b.b) * t, a: 1. }.into()
    };
    let mix = |a: Hsla, t: f32| hex(blend(a, t));
    let (accent, added, modified, deleted) = (theme::accent(), theme::git_added(), theme::git_modified(), theme::git_deleted());
    let (fill, edge) = if dark { (0.2, 0.65) } else { (0.1, 0.55) };
    let (text, strong, line, faint) = (hex(theme::fg()), hex(theme::fg_bright()), hex(theme::fg_dim()), mix(theme::fg(), if dark { 0.05 } else { 0.04 }));
    let (node, border, group) = (mix(accent, fill), mix(accent, edge), hex(theme::border_input()));
    let (note, note_edge) = (mix(modified, fill), mix(modified, edge));
    let colors: Vec<(&str, String)> = vec![
        ("fontFamily", FONT.into()), ("fontSize", "14px".into()), ("background", hex(bg)),
        ("primaryColor", node.clone()), ("primaryBorderColor", border.clone()), ("primaryTextColor", strong.clone()), ("textColor", text.clone()), ("titleColor", strong.clone()), ("lineColor", line.clone()),
        ("secondaryColor", mix(added, fill)), ("secondaryTextColor", strong.clone()), ("tertiaryColor", note.clone()), ("tertiaryTextColor", strong.clone()),
        ("edgeLabelBackground", hex(bg)), ("clusterBkg", faint.clone()), ("clusterBorder", group.clone()),
        ("compositeBackground", faint.clone()), ("compositeTitleBackground", node.clone()), ("altBackground", faint.clone()),
        ("noteBkgColor", note.clone()), ("noteBorderColor", note_edge.clone()), ("noteTextColor", strong.clone()),
        ("actorBkg", node.clone()), ("actorBorder", border.clone()), ("actorTextColor", strong.clone()), ("actorLineColor", group.clone()),
        ("signalColor", line.clone()), ("signalTextColor", text.clone()), ("labelBoxBkgColor", node.clone()), ("labelBoxBorderColor", group.clone()), ("labelTextColor", strong.clone()), ("loopTextColor", text.clone()),
        ("activationBkgColor", mix(accent, fill * 1.6)), ("activationBorderColor", border.clone()), ("sequenceNumberColor", hex(theme::on(theme::fg_dim()))),
        ("relationLabelBackground", hex(bg)), ("rowOdd", hex(bg)), ("rowEven", faint.clone()), ("attributeBackgroundColorOdd", hex(bg)), ("attributeBackgroundColorEven", faint.clone()),
        ("pieTitleTextColor", strong.clone()), ("pieLegendTextColor", text.clone()), ("pieStrokeColor", hex(bg)), ("pieOuterStrokeColor", group.clone()), ("pieOuterStrokeWidth", "1px".into()), ("pieOpacity", "1".into()),
        ("pieTitleTextSize", "18px".into()), ("pieSectionTextSize", "14px".into()), ("pieLegendTextSize", "14px".into()), ("pieSectionTextColor", strong.clone()),
        ("gridColor", group.clone()), ("sectionBkgColor", faint.clone()), ("altSectionBkgColor", hex(bg)), ("sectionBkgColor2", faint.clone()), ("todayLineColor", hex(deleted)), ("vertLineColor", line.clone()),
        ("taskBkgColor", node.clone()), ("taskBorderColor", border.clone()), ("taskTextColor", strong.clone()), ("taskTextLightColor", strong.clone()), ("taskTextDarkColor", strong.clone()), ("taskTextOutsideColor", text.clone()), ("taskTextClickableColor", hex(theme::accent_text())),
        ("activeTaskBkgColor", mix(accent, fill * 2.)), ("activeTaskBorderColor", border.clone()), ("doneTaskBkgColor", mix(added, fill)), ("doneTaskBorderColor", mix(added, edge)),
        ("critBkgColor", mix(deleted, fill)), ("critBorderColor", mix(deleted, edge)),
        ("commitLabelColor", text.clone()), ("commitLabelBackground", faint.clone()), ("tagLabelColor", strong.clone()), ("tagLabelBackground", note.clone()), ("tagLabelBorder", note_edge.clone()),
        ("errorBkgColor", mix(deleted, fill)), ("errorTextColor", strong.clone()),
    ];
    let mut vars: serde_json::Map<String, serde_json::Value> = colors.into_iter().map(|(k, v)| (k.to_string(), v.into())).collect();
    vars.insert("darkMode".into(), dark.into());
    // Charts, mind maps, timelines and git branches: one hue per part.
    let hues: Vec<Hsla> = [accent, added, modified, deleted].into_iter().chain(theme::lane_colors()).chain([theme::ref_remote(), theme::fg_dim()]).collect();
    for (i, hue) in hues.iter().enumerate() {
        vars.insert(format!("pie{}", i + 1), mix(*hue, 0.5).into());
        for name in ["cScale", "fillType", "venn"] {
            vars.insert(format!("{name}{i}"), mix(*hue, if dark { 0.35 } else { 0.25 }).into());
        }
        vars.insert(format!("cScaleLabel{i}"), strong.clone().into());
        vars.insert(format!("cScaleInv{i}"), mix(*hue, edge).into());
        vars.insert(format!("git{i}"), mix(*hue, 0.8).into());
        vars.insert(format!("gitInv{i}"), hex(bg).into());
        vars.insert(format!("gitBranchLabel{i}"), hex(theme::on(blend(*hue, 0.8))).into());
    }
    vars.insert("xyChart".into(), serde_json::json!({ "backgroundColor": hex(bg), "plotColorPalette": hues.iter().map(|h| mix(*h, 0.6)).collect::<Vec<_>>().join(", ") }));
    serde_json::json!({
        "theme": "base", "look": "classic", "layout": "dagre", "fontFamily": FONT, "themeVariables": vars, "maxEdges": 5000, "maxTextSize": 500_000,
        // Mermaid's full dates run into each other at this width; a chart can still set its own.
        "gantt": { "axisFormat": "%b %d" },
    })
}

/// Puts each emoji in a span of Apple's emoji font, so it's drawn from that font even where
/// the text's font, shaping the whole label, gives up on it.
pub(super) fn emoji_in_emoji_font(svg: &str) -> String {
    let joins = |c: char| matches!(c as u32, 0xFE0F | 0x200D | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F);
    let is_emoji = |c: char, next: Option<char>| {
        let u = c as u32;
        ((0x1F000..=0x1FAFF).contains(&u) && !(0x1F3FB..=0x1F3FF).contains(&u))
            || matches!(u, 0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE | 0x2614 | 0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA | 0x26AB | 0x26BD | 0x26BE | 0x26C4 | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2 | 0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C | 0x2B50 | 0x2B55)
            || (u > 0x7F && next == Some('\u{FE0F}'))
    };
    let mut out = String::with_capacity(svg.len());
    let mut chars = svg.chars().peekable();
    let mut in_tag = false;
    while let Some(c) = chars.next() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ => {}
        }
        if in_tag || !is_emoji(c, chars.peek().copied()) {
            out.push(c);
            continue;
        }
        out.push_str(&format!("<tspan font-family=\"{EMOJI}\">"));
        out.push(c);
        while let Some(&n) = chars.peek().filter(|&&n| joins(n)) {
            out.push(n);
            chars.next();
            if n == '\u{200D}' {
                if let Some(m) = chars.next() {
                    out.push(m);
                }
            }
        }
        out.push_str("</tspan>");
    }
    out
}

/// The system's fonts, for drawing diagrams' text (loaded the first time one is drawn).
pub(super) static DIAGRAM_FONTS: std::sync::LazyLock<Arc<usvg::fontdb::Database>> = std::sync::LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    #[cfg(not(target_os = "macos"))]
    for f in crate::theme::own_fonts() {
        db.load_font_data(f.into_owned());
    }
    db.set_sans_serif_family(if cfg!(target_os = "macos") { "Helvetica" } else { "DejaVu Sans" });
    // Each font file mapped once and kept: otherwise it's opened again for every label and
    // letter, which held up the whole app while a page of diagrams was drawn.
    for id in db.faces().map(|f| f.id).collect::<Vec<_>>() {
        // SAFETY: the system's font files don't change under a running app.
        unsafe { db.make_shared_face_data(id) };
    }
    Arc::new(db)
});

/// The diagram with its text turned into shapes (emoji into their pictures), so it draws the
/// same anywhere. GPUI's SVG drawing, missing a character in the text's font (an emoji),
/// takes the first font that has it: macOS's last-resort font, which has a box for every
/// character, so the whole label became boxes. Here the fallback skips the system's hidden
/// fonts (named with a dot) and tries Apple's emoji font first.
pub(crate) fn outline_text(svg: &str) -> Option<String> {
    let tree = usvg::Tree::from_str(svg, &svg_options()).ok()?;
    Some(tree.to_string(&usvg::WriteOptions::default()))
}

fn svg_options() -> usvg::Options<'static> {
    let fallback = usvg::FontResolver::default_fallback_selector();
    usvg::Options {
        fontdb: DIAGRAM_FONTS.clone(),
        font_resolver: usvg::FontResolver {
            select_font: usvg::FontResolver::default_font_selector(),
            select_fallback: Box::new(move |c, used, db| {
                let named = |db: &usvg::fontdb::Database, keep: &dyn Fn(&str) -> bool| -> Vec<usvg::fontdb::ID> {
                    db.faces().filter(|f| !f.families.iter().any(|(n, _)| keep(n))).map(|f| f.id).collect()
                };
                // The emoji font if it has it, else any font that isn't a hidden one.
                let not_emoji = named(db, &|n| n == EMOJI);
                let hidden = named(db, &|n| !n.starts_with('.'));
                fallback(c, &[used, &not_emoji].concat(), db).or_else(|| fallback(c, &[used, &hidden].concat(), db))
            }),
        },
        ..Default::default()
    }
}

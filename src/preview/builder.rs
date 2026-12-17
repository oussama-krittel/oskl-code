use super::*;

impl Builder {
    pub(super) fn push_block(&mut self, b: Block) {
        match self.stack.last_mut() {
            Some(Frame::Quote(_, v)) | Some(Frame::Item(_, v, _)) | Some(Frame::Note(_, v)) => v.push(b),
            Some(Frame::Table(..)) => {}
            _ => {
                self.out.push(b);
                self.lines.push(self.top);
            }
        }
    }

    /// The source line (0-based) of a byte of the text.
    pub(super) fn line_at(&self, at: usize) -> usize {
        self.base + self.newlines.partition_point(|n| *n < at)
    }

    /// The text read so far becomes a paragraph (also for tight list items), then any images.
    pub(super) fn flush_inline(&mut self) {
        let text = self.inline.take().filter(|inl| !inl.text.trim().is_empty()).map(polish);
        let has_text = text.is_some();
        if let Some(inl) = text {
            self.push_block(Block::Para(inl));
        }
        // Pictures with no text around them (a line of badges, of screenshots): side by side.
        let images = std::mem::take(&mut self.images);
        if !has_text && images.len() > 1 {
            self.push_block(Block::Row(images));
        } else {
            for img in images {
                self.push_block(img);
            }
        }
    }

    pub(super) fn text(&mut self, t: &str, code: bool) {
        let code = code || self.html_code > 0;
        self.push_text(t, code);
    }

    pub(super) fn push_text(&mut self, t: &str, code: bool) {
        if t.is_empty() {
            return;
        }
        let file = code && self.links.is_empty() && self.files_in.as_deref().is_some_and(|b| is_file_ref(t, b));
        let st = Style { bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, code, link: !self.links.is_empty() || file };
        let inl = self.inline.get_or_insert_with(Inline::default);
        let start = inl.text.len();
        inl.text.push_str(t);
        if file {
            inl.runs.push((t.len(), st));
            inl.links.push((start..inl.text.len(), t.trim().to_string()));
            return;
        }
        match inl.runs.last_mut() {
            Some((len, s)) if *s == st => *len += t.len(),
            _ => inl.runs.push((t.len(), st)),
        }
        if let Some(url) = self.links.last() {
            let end = inl.text.len();
            match inl.links.last_mut() {
                Some((r, u)) if r.end == start && u == url => r.end = end,
                _ => inl.links.push((start..end, url.clone())),
            }
        }
    }

    pub(super) fn event(&mut self, ev: Event) {
        // A top-level block begins (not a mark inside a paragraph, or a part of a table).
        if matches!(ev, Event::Start(_) | Event::Rule) && self.stack.is_empty() && self.inline.is_none() && self.code.is_none() && self.html.is_none() {
            self.top = self.line_at(self.at);
        }
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph | Tag::TableCell => self.inline = Some(Inline::default()),
                Tag::Heading { level, .. } => {
                    self.flush_inline();
                    self.heading = Some(level as u8);
                    self.inline = Some(Inline::default());
                }
                Tag::BlockQuote(kind) => {
                    self.flush_inline();
                    self.stack.push(Frame::Quote(kind, Vec::new()));
                }
                Tag::FootnoteDefinition(label) => {
                    self.flush_inline();
                    self.stack.push(Frame::Note(label.to_string(), Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    self.flush_inline();
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info.split_whitespace().next().map(str::to_string),
                        CodeBlockKind::Indented => None,
                    };
                    self.code = Some((lang, String::new()));
                }
                Tag::HtmlBlock => self.html = Some(String::new()),
                Tag::List(start) => {
                    self.flush_inline();
                    self.stack.push(Frame::List(start, Vec::new()));
                }
                Tag::Item => self.stack.push(Frame::Item(None, Vec::new(), self.line_at(self.at))),
                Tag::Table(align) => self.stack.push(Frame::Table(align, Vec::new(), Vec::new())),
                Tag::Emphasis => self.italic += 1,
                Tag::Strong => self.bold += 1,
                Tag::Strikethrough => self.strike += 1,
                // A `[[name]]` link: followed by finding the page (`follow_link`).
                Tag::Link { dest_url, link_type: LinkType::WikiLink { .. }, .. } => self.links.push(format!("wiki:{dest_url}")),
                Tag::Link { dest_url, .. } => self.links.push(dest_url.to_string()),
                Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new(), self.links.last().cloned())),
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => self.flush_inline(),
                TagEnd::Heading(_) => {
                    let inl = polish(self.inline.take().unwrap_or_default());
                    let level = self.heading.take().unwrap_or(1);
                    self.push_block(Block::Heading(level, inl));
                    self.flush_inline();
                }
                TagEnd::BlockQuote(_) => {
                    self.flush_inline();
                    if let Some(Frame::Quote(kind, v)) = self.stack.pop() {
                        self.push_block(Block::Quote(kind, v));
                    }
                }
                TagEnd::FootnoteDefinition => {
                    self.flush_inline();
                    if let Some(Frame::Note(label, v)) = self.stack.pop() {
                        self.out.push(Block::Footnote(label, v));
                        self.lines.push(self.top);
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = self.code.take() {
                        if !self.no_diagrams && lang.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("mermaid")) {
                            let src = text.trim_end().to_string();
                            let prev = PREVIOUS.with(|p| p.borrow().get(self.diagrams).cloned().flatten());
                            self.diagrams += 1;
                            self.push_block(match (mermaid(&src), prev) {
                                // Drawn: the one it replaces covers for it until it has loaded.
                                (Some(Ok(mut d)), Some(p)) => {
                                    d.stand_in = if p.path == d.path { p.stand_in } else { Some(Box::new(Diagram { stand_in: None, ..p })) };
                                    Block::Mermaid(Ok(d), src)
                                }
                                (Some(d), _) => Block::Mermaid(d, src),
                                // Being drawn: the one before shows meanwhile, else a placeholder.
                                (None, Some(p)) => Block::Mermaid(Ok(p), src),
                                (None, None) => Block::MermaidPending,
                            });
                            return;
                        }
                        let text = text.trim_end_matches('\n').replace('\t', "    ");
                        self.push_block(Block::Code(text, lang.filter(|l| !l.is_empty())));
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(h) = self.html.take() {
                        for b in html_blocks(&h) {
                            self.push_block(b);
                        }
                    }
                }
                TagEnd::List(_) => {
                    self.flush_inline();
                    if let Some(Frame::List(start, items)) = self.stack.pop() {
                        self.push_block(Block::List(start, items));
                    }
                }
                TagEnd::Item => {
                    self.flush_inline();
                    if let Some(Frame::Item(task, blocks, line)) = self.stack.pop()
                        && let Some(Frame::List(_, items)) = self.stack.last_mut()
                    {
                        items.push(Item { task, line, blocks });
                    }
                }
                TagEnd::TableCell => {
                    let inl = polish(self.inline.take().unwrap_or_default());
                    if let Some(Frame::Table(_, _, row)) = self.stack.last_mut() {
                        row.push(inl);
                    }
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    if let Some(Frame::Table(_, rows, row)) = self.stack.last_mut() {
                        rows.push(std::mem::take(row));
                    }
                }
                TagEnd::Table => {
                    if let Some(Frame::Table(align, rows, _)) = self.stack.pop() {
                        self.push_block(Block::Table(align, rows));
                    }
                }
                TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
                TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
                TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
                TagEnd::Link => {
                    self.links.pop();
                }
                TagEnd::Image => {
                    if let Some((url, alt, link)) = self.image.take() {
                        self.images.push(Block::Img { url, alt, w: None, h: None, link });
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if let Some((_, code)) = &mut self.code {
                    code.push_str(&t);
                } else if let Some((_, alt, _)) = &mut self.image {
                    alt.push_str(&t);
                } else if let Some(h) = &mut self.html {
                    h.push_str(&t);
                } else {
                    self.text(&t, false);
                }
            }
            Event::Code(t) => self.text(&t, true),
            Event::Html(t) => {
                if let Some(h) = &mut self.html {
                    h.push_str(&t);
                }
            }
            Event::InlineHtml(t) => {
                let tag = t.trim().to_ascii_lowercase();
                let name = tag.trim_start_matches(['<', '/']).split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("").to_string();
                let closing = tag.starts_with("</");
                match (name.as_str(), closing) {
                    ("br", _) => self.text("\n", false),
                    // A picture in a line of text: shown after it, like Markdown's own.
                    ("img", false) => {
                        let link = self.links.last().cloned();
                        self.images.extend(html_blocks(&t).into_iter().map(|b| match b {
                            Block::Img { url, alt, w, h, link: None } => Block::Img { url, alt, w, h, link: link.clone() },
                            b => b,
                        }));
                    }
                    ("a", false) => {
                        let href = t.split("href=").nth(1).map(|r| r.trim_start_matches(['"', '\'']).split(['"', '\'', ' ', '>']).next().unwrap_or("").to_string());
                        if let Some(href) = href.filter(|h| !h.is_empty()) {
                            self.links.push(href);
                            self.html_links += 1;
                        }
                    }
                    ("a", true) if self.html_links > 0 => {
                        self.html_links -= 1;
                        self.links.pop();
                    }
                    ("b" | "strong", false) => self.bold += 1,
                    ("b" | "strong", true) => self.bold = self.bold.saturating_sub(1),
                    ("i" | "em", false) => self.italic += 1,
                    ("i" | "em", true) => self.italic = self.italic.saturating_sub(1),
                    ("s" | "del" | "strike", false) => self.strike += 1,
                    ("s" | "del" | "strike", true) => self.strike = self.strike.saturating_sub(1),
                    ("code" | "kbd", false) => self.html_code += 1,
                    ("code" | "kbd", true) => self.html_code = self.html_code.saturating_sub(1),
                    _ => {}
                }
            }
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            Event::Rule => {
                self.flush_inline();
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item(task, ..)) = self.stack.last_mut() {
                    *task = Some(done);
                }
            }
            // A footnote mark: its number, a link down to its text.
            Event::FootnoteReference(t) => {
                self.links.push(format!("#fn-{t}"));
                self.push_text(&format!("[{t}]"), false);
                self.links.pop();
            }
            _ => {}
        }
    }
}

/// Whether an SVG file has its `<svg>` element (a fragment of one doesn't draw on its own).
pub(super) fn has_svg_root(text: &str) -> bool {
    text.contains("<svg") || text.contains("<SVG")
}

/// An SVG fragment (shapes and defs, meant to go inside another drawing) in an `<svg>` of its
/// own, the size of what it draws.
pub(super) fn wrap_svg_fragment(body: &str) -> String {
    const NS: &str = r#"xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let probe = format!(r#"<svg {NS} width="100000" height="100000">{body}</svg>"#);
    let bounds = usvg::Tree::from_data(probe.as_bytes(), &usvg::Options::default()).ok().map(|t| t.root().abs_stroke_bounding_box()).filter(|b| b.width() > 0. && b.height() > 0.);
    let (x, y, w, h) = match bounds {
        Some(b) => {
            let pad = b.width().max(b.height()) * 0.04;
            (b.x() - pad, b.y() - pad, b.width() + 2. * pad, b.height() + 2. * pad)
        }
        None => (0., 0., 1024., 1024.),
    };
    format!(r#"<svg {NS} viewBox="{x} {y} {w} {h}" width="{w}" height="{h}">{body}</svg>"#)
}

/// What an HTML block in Markdown shows, for the HTML READMEs use: `<p align="center">` and
/// `<div align>`, `<img src width height>`, `<br>`, `<a href>`, `<b>`/`<strong>`, `<i>`/`<em>`,
/// `<code>`, `<h1>`…`<h6>`. Other tags are left out and their text kept; comments are dropped.
pub(super) fn html_blocks(html: &str) -> Vec<Block> {
    #[derive(Default)]
    struct P {
        out: Vec<Block>,
        group: Vec<Block>,
        align: Option<Alignment>,
        heading: Option<u8>,
        inline: Inline,
        style: Style,
        link: Option<(usize, String)>,
        /// Inside a <table>: its rows so far, and the row being read.
        table: Option<(Vec<Vec<Inline>>, Vec<Inline>)>,
    }
    impl P {
        /// The cell being read ends: its text goes in the row.
        fn end_cell(&mut self) {
            let cell = std::mem::take(&mut self.inline);
            if let Some((_, row)) = &mut self.table {
                let mut cell = cell;
                let trimmed = cell.text.trim_end().len();
                let mut cut = cell.text.len() - trimmed;
                while cut > 0 && let Some(last) = cell.runs.last_mut() {
                    let take = cut.min(last.0);
                    last.0 -= take;
                    cut -= take;
                    if last.0 == 0 {
                        cell.runs.pop();
                    }
                }
                cell.text.truncate(trimmed);
                row.push(cell);
            }
        }
        fn push(&mut self, t: &str) {
            // HTML runs spaces and line breaks together; none at the start of a line.
            let mut s = String::new();
            for c in t.chars() {
                let prev = s.chars().last().or_else(|| self.inline.text.chars().last());
                if c.is_whitespace() {
                    if prev.is_some_and(|p| !p.is_whitespace()) {
                        s.push(' ');
                    }
                } else {
                    s.push(c);
                }
            }
            if !s.is_empty() {
                self.inline.text.push_str(&s);
                self.inline.runs.push((s.len(), self.style.clone()));
            }
        }
        fn flush(&mut self) {
            let mut inl = std::mem::take(&mut self.inline);
            let trimmed = inl.text.trim_end().len();
            if trimmed == 0 {
                return;
            }
            // The trailing space goes, from the last runs.
            let mut cut = inl.text.len() - trimmed;
            while cut > 0 && let Some(last) = inl.runs.last_mut() {
                let take = cut.min(last.0);
                last.0 -= take;
                cut -= take;
                if last.0 == 0 {
                    inl.runs.pop();
                }
            }
            inl.text.truncate(trimmed);
            self.group.push(match self.heading {
                Some(n) => Block::Heading(n, inl),
                None => Block::Para(inl),
            });
        }
        fn end_group(&mut self) {
            self.flush();
            let mut items: Vec<Block> = Vec::new();
            for b in std::mem::take(&mut self.group) {
                match (items.last_mut(), b) {
                    (Some(Block::Row(row)), img @ Block::Img { .. }) => row.push(img),
                    (Some(prev @ Block::Img { .. }), img @ Block::Img { .. }) => {
                        let first = std::mem::replace(prev, Block::Rule);
                        *prev = Block::Row(vec![first, img]);
                    }
                    (_, b) => items.push(b),
                }
            }
            match self.align.take() {
                Some(a) if !items.is_empty() => self.out.push(Block::Align(a, items)),
                _ => self.out.extend(items),
            }
        }
    }
    fn attrs(tag: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut rest = tag.split_once(|c: char| c.is_whitespace()).map(|(_, r)| r).unwrap_or("");
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            let n = rest.find(|c: char| c == '=' || c.is_whitespace() || c == '/').unwrap_or(rest.len());
            if n == 0 {
                return out;
            }
            let key = rest[..n].to_ascii_lowercase();
            rest = rest[n..].trim_start();
            let value = if let Some(r) = rest.strip_prefix('=') {
                let r = r.trim_start();
                let (v, after) = match r.chars().next() {
                    Some(q @ ('"' | '\'')) => r[1..].split_once(q).unwrap_or((&r[1..], "")),
                    _ => r.split_at(r.find(char::is_whitespace).unwrap_or(r.len())),
                };
                rest = after;
                v.to_string()
            } else {
                String::new()
            };
            out.push((key, entities(&value)));
        }
    }
    fn entities(s: &str) -> String {
        if !s.contains('&') {
            return s.to_string();
        }
        s.replace("&nbsp;", "\u{a0}").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&copy;", "©").replace("&middot;", "·").replace("&mdash;", "—").replace("&ndash;", "–").replace("&amp;", "&")
    }
    fn size(v: Option<&String>) -> Option<f32> {
        v.and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|n| *n > 0.)
    }
    let mut p = P::default();
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        let text = entities(&rest[..lt]);
        p.push(&text);
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map(|(_, r)| r).unwrap_or("");
            continue;
        }
        // The tag, to its '>' (not one inside quotes).
        let mut end = None;
        let mut quote = None;
        for (i, c) in rest.char_indices().skip(1) {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '>') => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            p.push(&entities(rest));
            rest = "";
            break;
        };
        let tag = rest[1..end].trim();
        rest = &rest[end + 1..];
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
        match (name.as_str(), closing) {
            ("p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "header" | "footer" | "blockquote", _) if p.table.is_some() => {}
            ("p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "header" | "footer" | "blockquote", false) => {
                p.end_group();
                let a = attrs(tag);
                let align = a.iter().find(|(k, _)| k == "align").map(|(_, v)| v.to_ascii_lowercase());
                p.align = match align.as_deref() {
                    _ if name == "center" => Some(Alignment::Center),
                    Some("center") => Some(Alignment::Center),
                    Some("right") => Some(Alignment::Right),
                    _ => None,
                };
                p.heading = name.strip_prefix('h').and_then(|n| n.parse().ok());
            }
            ("p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "header" | "footer" | "blockquote", true) => {
                p.end_group();
                p.heading = None;
            }
            ("br", _) => {
                p.inline.text.push('\n');
                p.inline.runs.push((1, p.style.clone()));
            }
            ("img", false) => {
                let a = attrs(tag);
                let get = |k: &str| a.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
                if let Some(url) = get("src") {
                    p.flush();
                    let link = p.link.as_ref().map(|(_, h)| h.clone());
                    p.group.push(Block::Img { url, alt: get("alt").unwrap_or_default(), w: size(get("width").as_ref()), h: size(get("height").as_ref()), link });
                }
            }
            ("a", false) => {
                let href = attrs(tag).into_iter().find(|(k, _)| k == "href").map(|(_, v)| v);
                p.link = href.map(|h| (p.inline.text.len(), h));
                p.style.link = p.link.is_some();
            }
            ("a", true) => {
                if let Some((start, href)) = p.link.take()
                    && start < p.inline.text.len()
                {
                    p.inline.links.push((start..p.inline.text.len(), href));
                }
                p.style.link = false;
            }
            ("b" | "strong", c) => p.style.bold = !c,
            ("i" | "em", c) => p.style.italic = !c,
            ("code" | "kbd", c) => p.style.code = !c,
            ("s" | "del" | "strike", c) => p.style.strike = !c,
            ("hr", _) => {
                p.end_group();
                p.out.push(Block::Rule);
            }
            // A table: its rows (the first is the header), cells as text with their links and styles.
            ("table", false) => {
                p.end_group();
                p.table = Some((Vec::new(), Vec::new()));
            }
            ("td" | "th", false) if p.table.is_some() => {
                p.inline = Inline::default();
                p.style.bold = name == "th";
            }
            ("td" | "th", true) if p.table.is_some() => {
                p.end_cell();
                p.style.bold = false;
            }
            ("tr", true) if p.table.is_some() => {
                if !p.inline.text.trim().is_empty() {
                    p.end_cell();
                }
                if let Some((rows, row)) = &mut p.table
                    && !row.is_empty()
                {
                    rows.push(std::mem::take(row));
                }
            }
            ("table", true) => {
                if let Some((mut rows, row)) = p.table.take() {
                    if !row.is_empty() {
                        rows.push(row);
                    }
                    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                    for r in &mut rows {
                        r.resize_with(cols, Inline::default);
                    }
                    if cols > 0 {
                        p.out.push(Block::Table(vec![Alignment::None; cols], rows));
                    }
                }
                p.inline = Inline::default();
            }
            // <details>: always open here; its <summary> a bold line.
            ("details", _) => p.end_group(),
            ("summary", false) => {
                p.end_group();
                p.style.bold = true;
            }
            ("summary", true) => {
                p.end_group();
                p.style.bold = false;
            }
            _ => {}
        }
    }
    p.push(&entities(rest));
    p.end_group();
    p.out
}

/// Real files from OSKL_OFFICE_FILES (one path a line): read without panicking.
#[test]
fn real_office_files_read() {
    let Ok(list) = std::env::var("OSKL_OFFICE_FILES") else { return };
    for p in list.lines().filter(|l| !l.trim().is_empty()) {
        let path = std::path::Path::new(p.trim());
        eprintln!("-- {}", if std::env::var_os("OSKL_NO_NAMES").is_some() { "a file" } else { p });
        if p.ends_with(".docx") || p.ends_with(".pptx") {
            let t = std::time::Instant::now();
            crate::theme::init_fonts(crate::pages::test_text().all_font_names());
            let read = if p.ends_with(".docx") { crate::docx::read } else { crate::pptx::read };
            let d = read(path, crate::pages::test_text()).unwrap();
            eprintln!("{} pages in {:?}", d.pages.len(), t.elapsed());
        } else {
            let t = std::time::Instant::now();
            let s: Vec<_> = crate::xlsx::read(path).unwrap().into_iter().map(crate::table::Sheet::spreadsheet).collect();
            eprintln!("{} sheets in {:?}", s.len(), t.elapsed());
        }
    }
}

use super::{Block, Diagram, PENDING, PREVIOUS, TILE, crop_svg, emoji_in_emoji_font, image_size, mermaid_now, outline_text, parse, tiles};

#[test]
fn html_in_markdown_is_drawn_not_shown_as_code() {
    let readme = "<p align=\"center\">\n  <img src=\"packaging/wordmark.png\" alt=\"OSKL Code\" width=\"420\">\n</p>\n\n<p align=\"center\">\n  A fast, <b>lightweight</b> editor.<br>\n  See <a href=\"https://x.dev\">the site</a> &amp; more.\n</p>\n\n<!-- hidden -->\n\n# After";
    let b = parse(readme);
    let Block::Align(_, first) = &b[0] else { panic!("{b:?}") };
    assert!(matches!(&first[0], super::Block::Img { url, alt, w: Some(w), h: None, .. } if url == "packaging/wordmark.png" && alt == "OSKL Code" && *w == 420.), "{first:?}");
    let Block::Align(_, second) = &b[1] else { panic!("{b:?}") };
    let Block::Para(inl) = &second[0] else { panic!("{second:?}") };
    assert_eq!(inl.text, "A fast, lightweight editor.\nSee the site & more.");
    assert_eq!(inl.links.len(), 1);
    assert_eq!(&inl.text[inl.links[0].0.clone()], "the site");
    assert!(inl.runs.iter().any(|(_, s)| s.bold), "bold kept");
    assert_eq!(inl.runs.iter().map(|r| r.0).sum::<usize>(), inl.text.len(), "the runs cover the text");
    assert!(matches!(&b[2], Block::Heading(1, h) if h.text == "After"), "the comment is dropped: {b:?}");
    // Badges side by side.
    let b = parse("<p><img src=\"a.png\"> <img src=\"b.png\"></p>");
    assert!(matches!(&b[0], super::Block::Row(r) if r.len() == 2), "{b:?}");
}

#[test]
fn web_pictures_are_downloaded_into_a_cache() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut s = stream.unwrap();
            let mut req = [0u8; 1024];
            let n = s.read(&mut req).unwrap_or(0);
            let found = String::from_utf8_lossy(&req[..n]).starts_with("GET /badge.svg");
            let body = b"<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'/>";
            if found {
                write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                s.write_all(body).unwrap();
            } else {
                write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        }
    });
    let url = format!("http://127.0.0.1:{port}/badge.svg");
    let file = std::env::temp_dir().join(format!("oskl-img-{port}"));
    assert!(super::download_image(&url, &file), "downloaded");
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("<svg"));
    assert!(!super::download_image(&format!("http://127.0.0.1:{port}/missing.png"), &file.with_extension("x")), "a 404 isn't a picture");
    std::fs::remove_file(&file).ok();
    assert_ne!(super::remote_image_file("https://a/x.png"), super::remote_image_file("https://a/y.png"), "one file per address");
    // https goes through the TLS the app is built with: a failed download, not a panic (the panic took the app down).
    let plain = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_url = format!("https://127.0.0.1:{}/logo.webp", plain.local_addr().unwrap().port());
    std::thread::spawn(move || drop(plain.accept()));
    assert!(!super::download_image(&tls_url, &file.with_extension("y")), "not a TLS server: no picture, no panic");
}

#[test]
fn html_tables_and_details_are_drawn() {
    let b = parse("<table>\n<tr><th>Name</th><th>Size</th></tr>\n<tr><td>a <b>b</b></td><td><a href=\"x\">1</a></td></tr>\n</table>\n\n<details><summary>More</summary>\n\nHidden text\n\n</details>");
    let Block::Table(aligns, rows) = &b[0] else { panic!("{b:?}") };
    assert_eq!(aligns.len(), 2);
    assert_eq!(rows.iter().map(|r| r.iter().map(|c| c.text.clone()).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec!["Name", "Size"], vec!["a b", "1"]]);
    assert_eq!(rows[1][1].links.len(), 1, "the link kept");
    assert!(b.iter().any(|x| matches!(x, Block::Para(i) if i.text == "More" && i.runs.iter().any(|r| r.1.bold))), "the summary, bold: {b:?}");
    assert!(b.iter().any(|x| matches!(x, Block::Para(i) if i.text == "Hidden text")), "the details shown");
}

#[test]
fn an_svg_fragment_is_drawn_in_an_svg_of_its_own() {
    let art = std::fs::read_to_string(crate::tools::project().join("packaging/logo-art.svg")).unwrap();
    assert!(!super::has_svg_root(&art), "the logo's art is a fragment");
    let whole = super::wrap_svg_fragment(&art);
    let tree = usvg::Tree::from_data(whole.as_bytes(), &usvg::Options::default()).expect("draws");
    let (w, h) = (tree.size().width(), tree.size().height());
    assert!(w > 500. && w < 900. && h > 300. && h < 700., "sized to the letters: {w}×{h}");
}

#[test]
fn chat_code_spans_naming_files_become_links() {
    let project = crate::tools::project();
    let root = project.as_path();
    assert_eq!(super::split_file_ref("src/a.rs:12:3"), ("src/a.rs", Some(12)));
    assert_eq!(super::split_file_ref("src/a.rs#L4-9"), ("src/a.rs", Some(4)));
    assert_eq!(super::split_file_ref("a.md#part"), ("a.md", None));
    // `src/../Cargo.toml` goes out of a folder and back: still inside the project (whatever it's called).
    let back_in = "src/../Cargo.toml".to_string();
    let blocks = super::parse_with(&format!("See `src/main.rs:3` and `not/here.rs` and `x` and `/etc/hosts` and `{back_in}`."), Some(root));
    let Block::Para(inl) = &blocks[0] else { panic!("{blocks:?}") };
    // `/etc/hosts` is outside the project.
    assert_eq!(inl.links.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), ["src/main.rs:3", back_in.as_str()]);
}

#[test]
fn big_diagrams_are_drawn_in_tiles_that_cover_them_exactly() {
    let dir = std::env::temp_dir().join(format!("oskl-tiles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("d.svg");
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="2600" viewBox="0 0 400 1300"><rect width="400" height="1300"/></svg>"#).unwrap();
    let d = Diagram { path: path.clone(), w: 800., h: 2600., stand_in: None };
    // At 1.5x: 1200 x 3900 pixels, so 2 x 4 tiles, none past TILE.
    let t = tiles(&d, 1.5);
    assert_eq!(t.len(), 8);
    assert!(t.iter().all(|t| t.w <= TILE && t.h <= TILE && t.w > 0. && t.h > 0.));
    let area: f32 = t.iter().map(|t| t.w * t.h).sum();
    assert_eq!(area, 1200. * 3900., "they cover it, no gaps or overlaps");
    // Each tile's SVG shows its part: the last tile starts at (1024, 3072) px, which is
    // (341.33, 1024) in this SVG's units (a third of a unit per pixel).
    let last = std::fs::read_to_string(&t[7].path).unwrap();
    assert!(last.contains(r#"viewBox="341.33334 1024 58.666668 276""#) && last.contains(r#"width="176" height="828""#), "{last}");
    // Drawn for the screen it's on: one picture pixel per screen pixel or a bit more (GPUI
    // doubles an SVG), so thin lines survive.
    for display in [1., 2.] {
        super::set_display_scale(display);
        for scale in [0.3, 0.97, 1., 2.6] {
            let per_pixel = super::step_for(scale) * 2. / (scale * display);
            assert!((0.99..1.1).contains(&per_pixel), "{scale} on {display}: {per_pixel}");
        }
    }
    // A small one is a single tile.
    assert_eq!(tiles(&d, 0.25).len(), 1);
    assert!(crop_svg("<svg width=\"10\" height=\"10\">x</svg>", 10., 10., 1., (0., 0., 10., 10.)).contains(r#"viewBox="0 0 10 10""#), "a missing viewBox is the SVG's own size");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn emoji_get_a_span_of_the_emoji_font() {
    let svg = "<svg><text x=\"1\">\u{2705} Verified \u{1F468}\u{200D}\u{1F4BB}!</text><g id=\"\u{2705}\"/></svg>";
    assert_eq!(
        emoji_in_emoji_font(svg),
        "<svg><text x=\"1\"><tspan font-family=\"Apple Color Emoji\">\u{2705}</tspan> Verified <tspan font-family=\"Apple Color Emoji\">\u{1F468}\u{200D}\u{1F4BB}</tspan>!</text><g id=\"\u{2705}\"/></svg>".replace("Apple Color Emoji", if cfg!(target_os = "macos") { "Apple Color Emoji" } else if cfg!(windows) { "Segoe UI Emoji" } else { "Noto Color Emoji" }),
        "text only, never inside tags; joined emoji stay one"
    );
    assert_eq!(emoji_in_emoji_font("<text>a → b ✓</text>"), "<text>a → b ✓</text>", "arrows and plain marks stay in the text's font");
}

#[test]
fn a_diagram_being_redrawn_keeps_showing_the_one_before() {
    let old = mermaid_now("flowchart LR\n  Old --> Pic").unwrap();
    // The text changed (or the theme): the new one is queued, the old one shows meanwhile.
    PREVIOUS.with(|p| *p.borrow_mut() = vec![Some(old.clone())]);
    let edited = "```mermaid\nflowchart LR\n  New --> Pic\n```\n";
    let b = parse(edited);
    assert!(matches!(&b[0], Block::Mermaid(Ok(d), _) if *d == old), "{:?}", b[0]);
    // Drawn: it's shown, with the old one standing in until it has loaded.
    for j in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
        j.draw().ok();
    }
    let b = parse(edited);
    let Block::Mermaid(Ok(d), _) = &b[0] else { panic!("{:?}", b[0]) };
    assert_ne!(d.path, old.path);
    assert_eq!(d.stand_in.as_deref(), Some(&old));
    PREVIOUS.with(|p| p.borrow_mut().clear());
}

#[test]
fn diagram_text_becomes_shapes_and_emoji_pictures() {
    // A label starting with an emoji: the one the text's font alone drew as a box.
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"40\"><text x=\"5\" y=\"30\" font-family=\"Inter, sans-serif, Apple Color Emoji\" font-size=\"14\">\u{2705} Verified</text></svg>";
    let out = outline_text(&emoji_in_emoji_font(svg)).expect("drawn");
    assert!(!out.contains("<text"), "no text left for GPUI to look fonts up for");
    assert!(out.contains("<path"), "the letters are shapes");
    // (Windows' emoji are shapes too, in color; the others' are pictures.)
    assert!(out.contains("data:image/png") || cfg!(windows), "the emoji is the system's picture of it");
    assert_eq!(super::svg_size(&out), Some((200., 40.)), "same size");
}

#[test]
fn mermaid_fences_become_diagrams() {
    // This process's memory (macOS `ps`, in KB).
    let rss = || {
        let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.) / 1024.
    };
    let before = rss();
    for (kind, src) in [
        ("flowchart", "flowchart LR\n  A[Start] --> B{Ok?}\n  B -->|yes| C[Done]\n  B -->|no| A"),
        ("sequence", "sequenceDiagram\n  Alice->>Bob: Hello\n  Bob-->>Alice: Hi"),
        ("class", "classDiagram\n  Animal <|-- Duck\n  Animal : +int age"),
        ("state", "stateDiagram-v2\n  [*] --> Still\n  Still --> Moving\n  Moving --> [*]"),
        ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places"),
        ("gantt", "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section A\n  Task :a1, 2026-01-01, 3d"),
        ("pie", "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85"),
    ] {
        let d = mermaid_now(src).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(d.w > 10. && d.h > 10., "{kind}: {d:?}");
        assert!(std::fs::read_to_string(&d.path).unwrap().contains("<svg"), "{kind}");
        assert_eq!(mermaid_now(src).unwrap(), d, "{kind}: drawn once, then reused");
        std::fs::remove_file(&d.path).ok();
    }
    eprintln!("[mermaid] memory {before:.1} MB -> {:.1} MB after drawing 7 diagrams", rss());
    assert!(mermaid_now("flowchart LR\n  A --> ").is_err() || mermaid_now("this is not mermaid").is_err(), "nonsense is an error, not a panic");
    let md = "Before\n\n```mermaid\ngraph TD; A-->B\n```\n\n```mermaid\nnot a diagram at all\n```\n";
    let b = parse(md);
    assert!(matches!(&b[1], Block::MermaidPending) && matches!(&b[2], Block::MermaidPending), "not drawn while the page is built: {:?}", &b[1..]);
    let jobs = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    assert_eq!(jobs.len(), 2, "both queued to draw");
    for j in jobs {
        j.draw().ok();
    }
    assert_eq!(parse(md).len(), b.len());
    assert!(PENDING.with(|p| p.borrow().is_empty()), "drawn ones aren't queued again");
    let b = parse(md);
    assert!(matches!(&b[1], Block::Mermaid(Ok(_), _)), "{:?}", b[1]);
    assert!(matches!(&b[2], Block::Mermaid(Err(_), src) if src == "not a diagram at all"), "the source stays, to show with the error");
}

#[test]
fn front_matter_is_read_apart_from_the_text() {
    let page = super::parse_page("---\ntitle: \"My page\"\ntags: [a, b]\nauthors:\n  - Ada\n  - Grace\nurl: https://x.dev\n---\n\n# Hello\n").0;
    let Block::Front(rows) = &page[0] else { panic!("{page:?}") };
    let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (&**k, &**v)).collect();
    assert_eq!(rows, [("title", "My page"), ("tags", "a, b"), ("authors", "Ada, Grace"), ("url", "https://x.dev")]);
    assert!(matches!(&page[1], Block::Heading(1, h) if h.text == "Hello"));
    // Ended by the end of the file.
    assert!(matches!(&super::parse_page("---\na: b\n---").0[..], [Block::Front(_)]));
    // Rules, a never-closed block, text between rules: not front matter.
    for md in ["---\n\nText here\n\n---\n", "---\na: b\n", "# T\n\n---\na: b\n---\n"] {
        assert!(!matches!(&super::parse_page(md).0[0], Block::Front(_)), "{md:?}");
    }
    // A long list comes in parts, numbered on.
    let long: String = (1..=100).map(|i| format!("{i}. item {i}\n")).collect();
    let starts: Vec<u64> = super::parse_page(&long).0.iter().map(|b| match b { Block::List(Some(n), _) => *n, b => panic!("{b:?}") }).collect();
    assert_eq!(starts, [1, 41, 81]);
}

#[test]
fn blocks_and_tasks_know_their_source_line() {
    let md = "---\ntitle: x\n---\n\n# Plan\n\n- [ ] one\n  - [x] nested\n- [ ] two\n\n> - [ ] quoted\n\n```\n- [ ] code\n```\n\nEnd[^1]\n\n[^1]: note\n";
    let (blocks, lines) = super::parse_page(md);
    assert_eq!(blocks.len(), lines.len());
    // Front matter, heading, list, quote, code, paragraph, then the footnotes' rule and note.
    assert_eq!(lines, [0, 4, 6, 10, 12, 16, 18, 18]);
    let Block::List(_, items) = &blocks[2] else { panic!("{:?}", blocks[2]) };
    assert_eq!((items[0].line, items[1].line), (6, 8));
    let Block::List(_, nested) = &items[0].blocks[1] else { panic!("{:?}", items[0].blocks) };
    assert_eq!((nested[0].line, nested[0].task), (7, Some(true)));
    let Block::Quote(_, q) = &blocks[3] else { panic!() };
    let Block::List(_, quoted) = &q[0] else { panic!() };
    assert_eq!(quoted[0].line, 10);
    assert_eq!(super::block_at(&lines, 7), 2, "a line in a list is in that list");
    assert_eq!(super::block_at(&lines, 11), 3);
    assert_eq!(super::block_at(&lines, 0), 0);
}

#[test]
fn a_checkbox_is_ticked_on_its_own_line() {
    let md = "# Plan\n- [ ] one\n  - [x] two\n> 1. [ ] three\n- [ ]no\n";
    let t = |line, done| super::task_toggled(md, line, done);
    assert_eq!(t(1, false).unwrap(), "# Plan\n- [x] one\n  - [x] two\n> 1. [ ] three\n- [ ]no\n");
    assert_eq!(t(2, true).unwrap(), "# Plan\n- [ ] one\n  - [ ] two\n> 1. [ ] three\n- [ ]no\n", "nested");
    assert!(t(3, false).unwrap().contains("> 1. [x] three"), "in a quote, numbered");
    assert!(t(1, true).is_none(), "the file changed: it isn't ticked any more");
    assert!(t(0, false).is_none() && t(4, false).is_none() && t(9, false).is_none(), "not a checkbox, or no such line");
    // Line ends stay as they were.
    assert_eq!(super::task_toggled("- [ ] a\r\n- [ ] b\r\n", 1, false).unwrap(), "- [ ] a\r\n- [x] b\r\n");
    assert_eq!(super::unescape("my%20section%C3%A9"), "my sectioné");
}

#[test]
fn parses_the_usual_markdown() {
    let md = "# Title\n\nSome *em* and **bold** with `code` and a [link](docs/a.md).\n\n- one\n- [x] done\n  1. nested\n\n> quote\n\n```ts\nconst a = 1;\n```\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\n---\n\n![logo](logo.png)\n";
    let b = parse(md);
    assert!(matches!(&b[0], Block::Heading(1, i) if i.text == "Title"));
    let Block::Para(p) = &b[1] else { panic!("{:?}", b[1]) };
    assert_eq!(p.text, "Some em and bold with code and a link.");
    assert_eq!(p.links, vec![(p.text.find("link").unwrap()..p.text.find("link").unwrap() + 4, "docs/a.md".to_string())]);
    assert_eq!(p.runs.iter().map(|r| r.0).sum::<usize>(), p.text.len(), "runs cover the text");
    let Block::List(None, items) = &b[2] else { panic!("{:?}", b[2]) };
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].task, Some(true));
    assert!(items[1].blocks.iter().any(|x| matches!(x, Block::List(Some(1), _))), "nested ordered list");
    assert!(matches!(&b[3], Block::Quote(None, q) if q.len() == 1));
    assert!(matches!(&b[4], Block::Code(t, Some(l)) if t == "const a = 1;" && super::code_spans(l, t).is_some()), "highlighted");
    assert!(matches!(&b[5], Block::Table(a, rows) if a.len() == 2 && rows.len() == 2));
    assert!(matches!(&b[6], Block::Rule));
    assert!(matches!(&b[7], Block::Img { url: u, alt: a, .. } if u == "logo.png" && a == "logo"));
}

#[test]
fn reads_picture_sizes_from_headers() {
    let dir = std::env::temp_dir().join(format!("oskl-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("a.png");
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend(300u32.to_be_bytes());
    bytes.extend(200u32.to_be_bytes());
    std::fs::write(&png, &bytes).unwrap();
    assert_eq!(image_size(&png), Some((300, 200)));
    let gif = dir.join("a.gif");
    std::fs::write(&gif, b"GIF89a\x40\x01\xf0\x00").unwrap();
    assert_eq!(image_size(&gif), Some((320, 240)));
    std::fs::remove_dir_all(&dir).ok();
}

use super::{Block, bare_urls, github_host, is_picture, parse, slug};
use pulldown_cmark::BlockQuoteKind;

fn para(b: &Block) -> String {
    match b {
        Block::Para(i) => i.text.clone(),
        other => panic!("not a paragraph: {other:?}"),
    }
}

#[test]
fn wikilinks_are_links_to_pages_of_the_project() {
    let (blocks, _) = super::parse_page("See [[plans/Q3#Next steps]] and [[notes|the notes]].");
    let Block::Para(p) = &blocks[0] else { panic!("{blocks:?}") };
    assert_eq!(p.links.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), ["wiki:plans/Q3#Next steps", "wiki:notes"]);
    // In a chat or a PR's text they're plain text.
    let Block::Para(p) = &parse("See [[notes]].")[0] else { panic!() };
    assert!(p.links.is_empty() && p.text == "See [[notes]].");
}

#[test]
fn callouts_footnotes_and_pictures_read_like_github() {
    let b = parse("> [!WARNING]\n> Back up first.\n\nSee the note[^1].\n\n[^1]: Written on Friday.\n\n[![CI](https://img.shields.io/badge/ci-passing-green.svg)](https://ci.example.com) [![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)\n");
    assert!(matches!(&b[0], Block::Quote(Some(BlockQuoteKind::Warning), q) if q.len() == 1), "{:?}", b[0]);
    let Block::Para(note) = &b[1] else { panic!("{:?}", b[1]) };
    assert_eq!(note.text, "See the note[1].");
    assert!(note.links.iter().any(|(_, u)| u == "#fn-1"), "the mark links down to its text");
    // Badges: one row, each opening its link.
    let Block::Row(badges) = &b[2] else { panic!("{:?}", b[2]) };
    assert!(matches!(&badges[0], Block::Img { link: Some(l), .. } if l == "https://ci.example.com"));
    assert!(matches!(&badges[1], Block::Img { link: Some(l), .. } if l == "LICENSE"));
    // The footnote's text at the end, under a line.
    assert!(matches!(&b[3], Block::Rule));
    assert!(matches!(&b[4], Block::Footnote(l, t) if l == "1" && matches!(&t[0], Block::Para(p) if p.text == "Written on Friday.")));
}

#[test]
fn plain_addresses_emoji_and_inline_html_in_text() {
    let b = parse("Docs at https://example.com/a_(b). Ship it :rocket: at 10:100: and <a href=\"https://x.dev\">the site</a>, press <kbd>⌘K</kbd>, <b>bold</b>.\n");
    let Block::Para(p) = &b[0] else { panic!() };
    assert!(p.text.contains("🚀") && p.text.contains("10:100:"), "{}", p.text);
    let links: Vec<(&str, &str)> = p.links.iter().map(|(r, u)| (&p.text[r.clone()], u.as_str())).collect();
    assert_eq!(links, [("https://example.com/a_(b)", "https://example.com/a_(b)"), ("the site", "https://x.dev")]);
    assert!(p.runs.iter().any(|(_, s)| s.code), "<kbd> reads as code");
    assert!(p.runs.iter().any(|(_, s)| s.bold), "<b> is bold");
    assert_eq!(para(&parse("`https://not.a.link`")[0]), "https://not.a.link");
    assert!(matches!(&parse("`https://not.a.link`")[0], Block::Para(p) if p.links.is_empty()), "code stays code");
}

#[test]
fn chained_arrows_draw_every_node() {
    let chained = super::mermaid_now("flowchart LR\n  Order --> Paid{Paid?} -->|yes| Ship").unwrap();
    let apart = super::mermaid_now("flowchart LR\n  Order --> Paid{Paid?}\n  Paid -->|yes| Ship").unwrap();
    assert!((chained.w - apart.w).abs() < 1., "same diagram: {} vs {}", chained.w, apart.w);
}

#[test]
fn small_pieces() {
    assert_eq!(slug("Getting Started: v2!"), "getting-started-v2");
    assert_eq!(slug("What's `new`"), "whats-new");
    assert_eq!(bare_urls("see www.rust-lang.org, or http://x.io."), vec![(4..21, "https://www.rust-lang.org".to_string()), (26..37, "http://x.io".to_string())]);
    assert!(bare_urls("an email a@www.example.com").is_empty());
    assert_eq!(para(&parse(":tada: done :not_an_emoji: :white_check_mark:")[0]), "🎉 done :not_an_emoji: ✅", "names with _ too (split by the parser)");
    assert!(github_host("https://github.com/user-attachments/assets/1") && github_host("https://raw.githubusercontent.com/o/r/main/a.png"));
    assert!(!github_host("http://github.com/a") && !github_host("https://github.com.evil.io/a") && !github_host("https://img.shields.io/x"));
    assert!(is_picture(b"\x89PNG....") && is_picture(b"<?xml version=\"1.0\"?><svg width=\"9\"></svg>"));
    assert!(!is_picture(b"<!DOCTYPE html><html><body>Sign in</body></html>"));
}

#[test]
fn diagrams_are_laid_out_as_mermaid_does() {
    // A sign-in flow whose labels used to pile up, and a sequence the last renderer refused.
    let state = "stateDiagram-v2\n  [*] --> needs_first_factor: POST /sign-ins with identifier\n  [*] --> complete: OAuth callback, no 2FA\n  needs_first_factor --> needs_second_factor: password ok, user has 2FA\n  needs_first_factor --> complete: password ok, no 2FA\n  needs_second_factor --> complete: totp / backup_code ok\n  complete --> [*]: session created\n";
    let seq = "sequenceDiagram\n  autonumber\n  U->>+S: POST /sign-ins\n  alt ok\n    S-->>U: 200\n  else wrong\n    S-->>-U: 401\n  end\n  Note over U,S: expires\n";
    for src in [state, seq, "gantt\n dateFormat YYYY-MM-DD\n Design :a1, 2026-01-01, 10d\n", "mindmap\n  root((App))\n    Review\n", "pie\n \"Dogs\" : 3\n \"Cats\" : 1\n", "erDiagram\n  USER ||--o{ SESSION : has\n", "classDiagram\n  Animal <|-- Dog\n", "gitGraph\n commit\n branch dev\n commit\n"] {
        let d = super::mermaid_now(src).unwrap_or_else(|e| panic!("{e}: {src}"));
        let svg = std::fs::read_to_string(&d.path).unwrap();
        assert!(d.w > 20. && d.h > 20. && !svg.contains("<text") && !svg.contains("foreignObject"), "{src}");
        let light = super::mermaid_svg(src).expect("drawn for an export too");
        assert!(light.contains("<path"), "{src}");
    }
    // Opaque to its corners: a see-through picture gets dark fringes when it's scaled.
    let d = super::mermaid_now("flowchart LR\n  A[Order] --> B[Paid]\n").unwrap();
    let tree = usvg::Tree::from_str(&std::fs::read_to_string(&d.path).unwrap(), &Default::default()).unwrap();
    let mut pic = resvg::tiny_skia::Pixmap::new(d.w as u32, d.h as u32).unwrap();
    resvg::render(&tree, Default::default(), &mut pic.as_mut());
    assert!(pic.pixels().iter().all(|p| p.alpha() == 255));
    let big: String = (0..550).map(|i| format!("  n{i} --> n{}\n", i / 2)).collect();
    assert_eq!(super::mermaid_now(&format!("flowchart TD\n{big}")).err(), None, "past Mermaid's own limit of 500 arrows");
    assert!(super::mermaid_now("flowchart LR\n  A[Order] -->\n").is_err(), "a mistake says so");
}

#[test]
fn a_diagrams_text_is_measured_as_it_is_drawn() {
    let w = |t: &str, bold| super::mermaid::text_width(t, 14., bold).unwrap();
    // Helvetica's width, and that of the wider font the app brings elsewhere.
    let drawn = if cfg!(target_os = "macos") { 133. } else { 147. };
    assert!((w("needs_second_factor", None) - drawn).abs() < 5., "{}", w("needs_second_factor", None));
    assert!(w("needs_second_factor", Some("bold")) > w("needs_second_factor", None));
    assert!((w("a b", None) - w("a", None) - w(" b", None)).abs() < 0.2, "spaces at the ends count");
    assert!(w("a < b & c ✅", None) > 60., "marks and emoji too");
}

/// Each label measured opens no file: opening the font for every one made a page of diagrams
/// hold up the app's start for seconds.
#[test]
fn diagram_fonts_are_kept_open() {
    use usvg::fontdb::Source;
    assert!(super::mermaid::DIAGRAM_FONTS.faces().next().is_some());
    let files: Vec<_> = super::mermaid::DIAGRAM_FONTS.faces().filter(|f| matches!(f.source, Source::File(_))).map(|f| f.post_script_name.clone()).collect();
    assert!(files.is_empty(), "opened again for each label: {files:?}");
}

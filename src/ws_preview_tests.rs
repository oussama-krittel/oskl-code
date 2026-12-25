//! The Markdown preview through the whole window (from PR #16): long pages, diagrams in their
//! own tab, links to a section, text size, and the order the page reads in.

use super::ui_tests::setup_with;
use super::{TabKind, Workspace};
use gpui::{TestAppContext, VisualTestContext};

fn click_on(cx: &mut VisualTestContext, sel: &'static str) {
    let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn setup(cx: &mut TestAppContext) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
    setup_with(cx, |_| {})
}

#[gpui::test]
fn a_diagram_opens_in_its_own_tab_to_zoom_and_move_around(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    // Tall: it fills the pane's height and leaves room beside it.
    let steps: String = (0..12).map(|i| format!("  S{i} --> S{}\n", i + 1)).collect();
    std::fs::write(root.join("doc.md"), format!("# Title\n\n```mermaid\nflowchart TD\n{steps}```\n")).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_preview(root.join("doc.md"), None, false, false, window, cx));
    cx.run_until_parked();
    let previews = |cx: &mut VisualTestContext| -> Vec<gpui::Entity<crate::preview::PreviewView>> {
        ws.read_with(cx, |ws, _| ws.tabs.iter().filter_map(|t| match &t.kind { TabKind::Preview(v) => Some(v.clone()), _ => None }).collect())
    };
    let page = previews(cx)[0].clone();
    let open = (0..20).map(|i| &*Box::leak(format!("md-mermaid-open-{i}").into_boxed_str())).find(|id| cx.debug_bounds(id).is_some()).expect("the diagram's button");
    click_on(cx, open);
    cx.run_until_parked();
    let tab = previews(cx).get(1).expect("it opened in a tab").clone();
    assert_eq!(tab.read_with(cx, |v, _| (v.kind, v.title())), (crate::preview::Kind::Diagram, "Diagram doc.md".to_string()));
    // The frame after the pane was measured (no frame clock here).
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (pane, fitted) = (cx.debug_bounds("preview-image").unwrap(), cx.debug_bounds("picture").expect("drawn"));
    assert!(fitted.size.height <= pane.size.height && fitted.size.width < pane.size.width, "fitted: {fitted:?} in {pane:?}");

    // The button zooms around the middle; dragging moves it, no further than its edges.
    for _ in 0..4 {
        click_on(cx, "image-zoom-in");
    }
    let big = cx.debug_bounds("picture").unwrap();
    assert!((big.size.height / fitted.size.height - 1.25f32.powi(4)).abs() < 0.01);
    assert!((big.center().y - fitted.center().y).abs() < gpui::px(2.), "{big:?} from {fitted:?}");
    let at = pane.center();
    let to = at + gpui::point(gpui::px(0.), gpui::px(40.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!((cx.debug_bounds("picture").unwrap().origin.y - big.origin.y - gpui::px(40.)).abs() < gpui::px(1.), "it followed the pointer");
    crate::keybindings::press(cx, "0");
    assert_eq!(cx.debug_bounds("picture").unwrap(), fitted, "0 fits it again");
    crate::keybindings::press(cx, "+ +");
    assert!(tab.read_with(cx, |v, _| v.page_zoom()) > 1.5);

    // Asked for again: the tab it has. The page closes without taking the tab's drawing with it.
    ws.update_in(cx, |ws, window, cx| ws.open_diagram(root.join("doc.md"), tab.read(cx).diagram.clone(), window, cx));
    assert_eq!(previews(cx).len(), 2);
    ws.update_in(cx, |ws, window, cx| {
        let ix = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Preview(v) if *v == page)).unwrap();
        ws.close_tab(ix, true, window, cx);
    });
    cx.run_until_parked();
    assert!(tab.read_with(cx, |v, _| v.diagrams_shown().iter().all(|f| f.is_file()) && !v.diagrams_shown().is_empty()));
}

#[gpui::test]
fn a_page_numbers_its_text_as_it_draws_it(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let md = "---\ntitle: T\n---\n\n# Title\n\nText with `code`.\n\n- one\n- [x] two\n  > quoted\n\n> [!NOTE]\n> Careful.\n\n![gone](gone.png)\n\n[![badge](gone2.png)](https://x.dev) [![b](gone3.png)](https://y.dev)\n\n| a | b |\n|---|---|\n| 1 | |\n\n```rust\nlet x = 1;\n\nlet y = 2;\n```\n\n<p align=\"center\">middle</p>\n\n## Title\n\nNote[^1].\n\n[^1]: The note.\n\nLast.\n";
    std::fs::write(root.join("all.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("all.md"), None, false, window, cx));
    cx.run_until_parked();
    crate::keybindings::press(cx, "cmd-shift-v");
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let (indexed, drawn) = preview.read_with(cx, |v, _| v.texts());
    let drawn: Vec<_> = drawn.into_iter().filter(|(_, t)| !t.starts_with("Picture not")).collect();
    assert_eq!(indexed, drawn);
    assert!(cx.debug_bounds("md-front").is_some(), "the front matter shows");
}

#[gpui::test]
fn a_very_long_page_draws_what_is_near_and_still_copies_searches_and_jumps(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::new();
    for i in 0..400 {
        md.push_str(&format!("## Part {i}\n\nSome words of part {i} to read.\n\n```rust\nlet part = {i};\n```\n\n"));
    }
    std::fs::write(root.join("long.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    crate::keybindings::press(cx, "cmd-shift-v");
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..20 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
    };
    settle(cx);
    assert!(preview.read_with(cx, |v, _| v.all_measured()), "every block measured");
    assert!(cx.debug_bounds("md-para-0").is_some() && cx.debug_bounds("md-para-300").is_none(), "only what's near is drawn");
    // Everything measured: the page's length doesn't move as it's scrolled through.
    let max = preview.read_with(cx, |v, _| v.page_scroll().1.y);
    for y in [0.3, 0.7, 1.] {
        preview.update(cx, |v, cx| v.scroll_page_to(max / gpui::px(1.) * y, cx));
        settle(cx);
        assert!((preview.read_with(cx, |v, _| v.page_scroll().1.y) - max).abs() < gpui::px(1.), "at {y}");
    }
    assert!(cx.debug_bounds("md-para-399").is_some() && cx.debug_bounds("md-para-0").is_none());

    // ⌘A copies all of it, drawn or not.
    let page = cx.debug_bounds("preview-markdown").unwrap();
    cx.simulate_click(page.center(), gpui::Modifiers::none());
    crate::keybindings::press(cx, "cmd-a cmd-c");
    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(text.starts_with("Part 0\nSome words of part 0 to read.\nlet part = 0;\nPart 1\n") && text.ends_with("let part = 399;"), "{}", text.len());

    // ⌘F: goes to a match far up the page, counts them all, steps on and around.
    crate::keybindings::press(cx, "cmd-f");
    cx.run_until_parked();
    cx.simulate_input("part = 20");
    settle(cx);
    let on_screen = |cx: &mut VisualTestContext, n: usize| {
        let b = cx.debug_bounds(Box::leak(format!("md-code-{n}").into_boxed_str()));
        b.is_some_and(|b| b.top() > page.top() && b.bottom() < page.bottom())
    };
    assert_eq!(ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count()), (11, Some(0)), "20 and 200 to 209");
    assert!(on_screen(cx, 21), "the first match is shown");
    crate::keybindings::press(cx, "enter enter");
    settle(cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count()).1, Some(2));
    assert!(on_screen(cx, 202), "the third one too");
    crate::keybindings::press(cx, "escape");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()));

    // The outline goes to a heading; closing it gives its room back.
    assert!(cx.debug_bounds("md-outline").is_some(), "there's room for it");
    preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
    settle(cx);
    click_on(cx, "md-outline-9");
    settle(cx);
    let para = cx.debug_bounds("md-para-9").expect("part 9");
    assert!(para.top() > page.top() && para.top() < page.top() + gpui::px(140.), "part 9 at the top: {para:?} in {page:?}");
    click_on(cx, "md-outline-hide");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_none());
    click_on(cx, "md-outline-show");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_some());

    // In a narrow window: a button over the page, that opens them until one is clicked.
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(800.)));
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_none());
    click_on(cx, "md-outline-show");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_some());
    click_on(cx, "md-outline-3");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_none() && cx.debug_bounds("md-outline-show").is_some());
    let (para, page) = (cx.debug_bounds("md-para-3").expect("part 3"), cx.debug_bounds("preview-markdown").unwrap());
    assert!(para.top() > page.top() && para.top() < page.top() + gpui::px(140.), "part 3 at the top: {para:?} in {page:?}");
    click_on(cx, "md-outline-show");
    crate::keybindings::press(cx, "escape");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_none());
}

#[gpui::test]
fn a_page_follows_the_code_text_size_and_uses_the_width(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("p.md"), "One line.\n\n```\nlet x = 1;\n```\n\n".repeat(40)).unwrap();
    cx.simulate_resize(gpui::size(gpui::px(2400.), gpui::px(1000.)));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("p.md"), None, false, window, cx));
    cx.run_until_parked();
    crate::keybindings::press(cx, "cmd-shift-v");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
    };
    settle(cx);
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let sizes = |cx: &mut VisualTestContext| {
        let (line, page) = (cx.debug_bounds("md-para-0").unwrap().size, cx.debug_bounds("preview-page").unwrap().size);
        (line.height / gpui::px(1.), page.width / gpui::px(1.) - 80., preview.read_with(cx, |v, _| v.page_scroll().1.y / gpui::px(1.)))
    };
    let (line, width, long) = sizes(cx);
    assert!((width - 864. * 12. / 13.).abs() < 2., "{width}");
    ws.update(cx, |ws, cx| ws.zoom(12., cx));
    settle(cx);
    let (big, wide, longer) = sizes(cx);
    assert!((big / line - 2.).abs() < 0.1 && longer > long * 1.8, "twice the text: {line} → {big}, {long} → {longer}");
    assert!(wide > width * 1.5, "the column grows with it: {width} → {wide}");
    assert!(preview.read_with(cx, |v, _| v.all_measured()));
    // Back to normal, as it was.
    ws.update(cx, |ws, cx| ws.zoom(0., cx));
    settle(cx);
    assert!((sizes(cx).0 - line).abs() < 0.5);
}

#[gpui::test]
fn a_section_link_in_the_preview_scrolls_to_its_heading(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::from("[Jump to the end](#the-end)\n\n");
    for i in 0..80 {
        md.push_str(&format!("Paragraph {i} with some words to read.\n\n"));
    }
    md.push_str("## The end\n\nDone.\n");
    std::fs::write(root.join("toc.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("toc.md"), None, false, window, cx));
    cx.run_until_parked();
    crate::keybindings::press(cx, "cmd-shift-v");
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    assert_eq!(preview.read_with(cx, |v, _| v.page_scroll().0.y), gpui::px(0.));
    let link = cx.debug_bounds("md-para-0").expect("the link's line");
    cx.simulate_click(gpui::point(link.left() + gpui::px(20.), link.center().y), gpui::Modifiers::none());
    cx.run_until_parked();
    let (offset, max) = preview.read_with(cx, |v, _| v.page_scroll());
    assert!(offset.y < gpui::px(-200.), "scrolled down to the heading: {offset:?} of {max:?}");
}

/// Drawn again until nothing moves any more.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
    }
    cx.run_until_parked();
}

/// ⌘ and the wheel, or ⌘= and ⌘−: the file in view zooms, whatever it is, around the pointer, and
/// the size of the code's text is left alone.
#[gpui::test]
fn every_file_zooms_with_the_wheel_and_the_keys(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    cx.simulate_resize(gpui::size(gpui::px(1100.), gpui::px(800.)));
    let kids: Vec<String> = (3..11).map(|n| format!("{n} 0 R")).collect();
    let pages: String = (3..11).map(|n| format!("{n} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\n")).collect();
    std::fs::write(root.join("map.pdf"), format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[{}]/Count 8>>endobj\n{pages}trailer<</Root 1 0 R>>\n%%EOF\n", kids.join(" "))).unwrap();
    let para: String = (0..8).map(|i| format!("<w:p><w:r><w:t>Shelf {i}</w:t><w:br w:type=\"page\"/></w:r></w:p>")).collect();
    crate::office::tests::zip(&root.join("guide.docx"), &[("word/document.xml", &format!("<w:document><w:body>{para}</w:body></w:document>"))]);
    std::fs::write(root.join("books.csv"), format!("title,shelf\n{}", (0..400).map(|i| format!("Book {i},{i}\n")).collect::<String>())).unwrap();
    let rows: String = (1..400).map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"B{r}\"><v>{r}</v></c></row>")).collect();
    crate::office::tests::zip(&root.join("stock.xlsx"), &[
        ("xl/workbook.xml", r#"<workbook><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", &format!("<worksheet><sheetData>{rows}</sheetData></worksheet>")),
    ]);
    std::fs::write(root.join("notes.md"), (0..80).map(|i| format!("Part {i} of the notes.\n\n")).collect::<String>()).unwrap();
    std::fs::write(root.join("code.rs"), "fn main() {}\n").unwrap();
    ws.update(cx, |ws, _| ws.settings.md_open = crate::settings::MdMode::Preview);

    let held = if cfg!(target_os = "macos") { gpui::Modifiers { platform: true, ..Default::default() } } else { gpui::Modifiers { control: true, ..Default::default() } };
    let turn = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, lines: f32, modifiers: gpui::Modifiers| {
        cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)), modifiers, ..Default::default() });
        settle(cx);
    };
    let size = ws.read_with(cx, |ws, _| ws.font_size);
    for (file, on, piece) in [("map.pdf", "pdf", "pdf-page-"), ("guide.docx", "pages", "page-"), ("books.csv", "table", ""), ("stock.xlsx", "table", ""), ("notes.md", "preview-markdown", "md-para-")] {
        ws.update_in(cx, |ws, w, cx| match file.ends_with(".csv") {
            true => ws.open_preview(root.join(file), None, false, false, w, cx),
            false => ws.open_file(root.join(file), None, false, w, cx),
        });
        for _ in 0..200 {
            settle(cx);
            if cx.debug_bounds(on).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        settle(cx);
        let view = ws.read_with(cx, |ws, _| match ws.active.map(|a| &ws.tabs[a].kind) {
            Some(TabKind::Preview(v)) => v.clone(),
            _ => panic!("{file} is a preview"),
        });
        let zoom = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.shown_zoom(cx));
        let area = cx.debug_bounds(on).unwrap();
        // (Two columns of a table are at its left.)
        let at = area.origin + gpui::point(if on == "table" { gpui::px(90.) } else { area.size.width * 0.3 }, area.size.height * 0.4);
        for _ in 0..16 {
            turn(cx, at, -4., gpui::Modifiers::none());
        }
        assert_eq!(zoom(cx), 1., "{file}: the wheel alone scrolls");

        // What's under the pointer: a cell, or how far down which page.
        let under = |cx: &mut VisualTestContext| -> (usize, f32, f32, f32) {
            if let Some(t) = view.read_with(cx, |v, _| v.table()) {
                cx.simulate_click(at, gpui::Modifiers::none());
                settle(cx);
                let (r, c) = t.read_with(cx, |t, _| t.sel).unwrap();
                return (r, c as f32, 0., 1.);
            }
            (0..80)
                .find_map(|n| {
                    let b = cx.debug_bounds(Box::leak(format!("{piece}{n}").into_boxed_str())).filter(|b| b.top() <= at.y && at.y < b.bottom() + gpui::px(30.))?;
                    Some((n, (at.x - b.left()) / b.size.width, (at.y - b.top()) / b.size.height, f32::from(b.size.height)))
                })
                .unwrap_or_else(|| panic!("{file}: something under the pointer"))
        };
        let was = under(cx);
        assert!(was.0 > 0, "{file}: scrolled down");
        for lines in [2., 2., 2., 2.] {
            turn(cx, at, lines, held);
        }
        assert!((1.5..1.8).contains(&zoom(cx)), "{file}: {}", zoom(cx));
        let now = under(cx);
        // (Within a few pixels: each step is rounded to whole ones.)
        assert!(now.0 == was.0 && (now.1 - was.1).abs() < 0.03 && (now.2 - was.2).abs() * now.3 < 6., "{file}: {was:?} is still under the pointer: {now:?}");

        // The label goes back to 100%; the keys go up and down again.
        click_on(cx, if file.ends_with(".md") { "preview-zoom" } else { "zoom-label" });
        settle(cx);
        assert!((zoom(cx) - 1.).abs() < 0.001 && cx.debug_bounds("zoom-label").is_none(), "{file}");
        crate::keybindings::press(cx, "cmd-= cmd-=");
        settle(cx);
        assert!((zoom(cx) - 1.21).abs() < 0.001, "{file}: {}", zoom(cx));
        crate::keybindings::press(cx, "cmd-- cmd-- cmd--");
        settle(cx);
        let least = if file.ends_with(".md") { 1. } else { 1. / 1.1 };
        assert!((zoom(cx) - least).abs() < 0.001, "{file}: {}", zoom(cx));
        assert_eq!(ws.read_with(cx, |ws, _| (ws.font_size, ws.settings.font_size)), (size, size), "{file}: the code's text is left alone");
    }
    // In code they're the text's size, as ever.
    ws.update_in(cx, |ws, w, cx| ws.open_file(root.join("code.rs"), None, false, w, cx));
    settle(cx);
    crate::keybindings::press(cx, "cmd-=");
    assert_eq!(ws.read_with(cx, |ws, _| ws.font_size), size + 1.);
}

//! Export of a Markdown page: one HTML file that stands alone (styles inline, pictures inside it,
//! Mermaid diagrams as drawings), or a PDF made from that HTML by macOS's own WebKit.

use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use std::path::Path;

const STYLE: &str = "body{font:15px/1.6 -apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;color:#1f2328;max-width:780px;margin:0 auto;padding:40px}\
h1,h2,h3,h4,h5,h6{line-height:1.25;margin:1.6em 0 .6em;font-weight:600}h1{font-size:2em;border-bottom:1px solid #d8dee4;padding-bottom:.3em}h2{font-size:1.5em;border-bottom:1px solid #d8dee4;padding-bottom:.3em}h3{font-size:1.2em}\
p,ul,ol,pre,blockquote,table,.diagram,.alert{margin:0 0 1em}a{color:#0969da;text-decoration:none}.wikilink{color:#0969da}\
code{font:13px/1.45 ui-monospace,SFMono-Regular,Menlo,monospace;background:#eff1f3;border-radius:5px;padding:.15em .35em}\
pre{background:#f6f8fa;border-radius:8px;padding:14px 16px;overflow:auto;white-space:pre-wrap;word-break:break-word}pre code{background:none;padding:0}\
blockquote{border-left:4px solid #d0d7de;color:#59636e;padding:0 1em;margin-left:0}.alert{border-left-width:4px;border-left-style:solid}.alert-note{border-color:#0969da}.alert-tip{border-color:#1a7f37}.alert-important{border-color:#8250df}.alert-warning{border-color:#9a6700}.alert-caution{border-color:#cf222e}.alert-title{font-weight:600}\
table{border-collapse:collapse;width:100%}th,td{border:1px solid #d0d7de;padding:6px 12px;vertical-align:top}th{background:#f6f8fa}\
img{max-width:100%}hr{border:0;border-top:1px solid #d0d7de;margin:1.6em 0}li>p{margin:0 0 .4em}input[type=checkbox]{margin-right:.5em}\
.diagram{text-align:center}.diagram svg{max-width:100%;height:auto}.footnote{font-size:.9em;color:#59636e}";

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}


/// A picture's address in the page: a local file becomes a data URI (so the file stands alone),
/// web addresses stay as they are, a file that isn't there keeps its path.
fn picture_src(src: &str, dir: &Path) -> String {
    if src.contains("://") || src.starts_with("data:") {
        return src.to_string();
    }
    let file = dir.join(src.split(['#', '?']).next().unwrap_or("").replace("%20", " "));
    let mime = match file.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        _ => return src.to_string(),
    };
    match std::fs::read(&file) {
        Ok(bytes) => format!("data:{mime};base64,{}", crate::util::base64(&bytes)),
        Err(_) => src.to_string(),
    }
}

fn level(l: HeadingLevel) -> u8 {
    l as u8
}

/// The page as an HTML document. `page` is the file (its folder is where pictures are read from).
pub fn html(text: &str, page: &Path) -> String {
    let dir = page.parent().unwrap_or(Path::new("."));
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_GFM | Options::ENABLE_WIKILINKS | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut out = String::new();
    let (mut title, mut heading): (Option<String>, Option<(usize, u8, String)>) = (None, None);
    let (mut aligns, mut cell, mut in_head, mut in_meta) = (Vec::<Alignment>::new(), 0usize, false, false);
    let mut code: Option<(String, String)> = None;
    for ev in Parser::new_ext(text, opts) {
        if in_meta {
            in_meta = !matches!(ev, Event::End(TagEnd::MetadataBlock(_)));
            continue;
        }
        if let (Some((_, src)), Event::Text(t)) = (&mut code, &ev) {
            src.push_str(t);
            continue;
        }
        match ev {
            Event::Start(tag) => match tag {
                Tag::MetadataBlock(_) => in_meta = true,
                Tag::Paragraph => out.push_str("<p>"),
                Tag::Heading { level: l, .. } => {
                    heading = Some((out.len(), level(l), String::new()));
                    out.push_str(&format!("<h{}>", level(l)));
                }
                Tag::BlockQuote(kind) => match kind {
                    Some(k) => {
                        let (class, name) = match k {
                            BlockQuoteKind::Note => ("note", "Note"),
                            BlockQuoteKind::Tip => ("tip", "Tip"),
                            BlockQuoteKind::Important => ("important", "Important"),
                            BlockQuoteKind::Warning => ("warning", "Warning"),
                            BlockQuoteKind::Caution => ("caution", "Caution"),
                        };
                        out.push_str(&format!("<blockquote class=\"alert alert-{class}\"><p class=\"alert-title\">{name}</p>"));
                    }
                    None => out.push_str("<blockquote>"),
                },
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((lang, String::new()));
                }
                Tag::List(Some(1)) => out.push_str("<ol>"),
                Tag::List(Some(n)) => out.push_str(&format!("<ol start=\"{n}\">")),
                Tag::List(None) => out.push_str("<ul>"),
                Tag::Item => out.push_str("<li>"),
                Tag::FootnoteDefinition(label) => {
                    out.push_str("<div class=\"footnote\" id=\"fn-");
                    escape(&label, &mut out);
                    out.push_str("\"><p>");
                    escape(&label, &mut out);
                    out.push_str(". ");
                }
                Tag::Table(a) => {
                    aligns = a;
                    out.push_str("<table>");
                }
                Tag::TableHead => {
                    in_head = true;
                    cell = 0;
                    out.push_str("<thead><tr>");
                }
                Tag::TableRow => {
                    cell = 0;
                    out.push_str("<tr>");
                }
                Tag::TableCell => {
                    let align = match aligns.get(cell) {
                        Some(Alignment::Left) => " style=\"text-align:left\"",
                        Some(Alignment::Center) => " style=\"text-align:center\"",
                        Some(Alignment::Right) => " style=\"text-align:right\"",
                        _ => "",
                    };
                    out.push_str(&format!("<{}{align}>", if in_head { "th" } else { "td" }));
                }
                Tag::Emphasis => out.push_str("<em>"),
                Tag::Strong => out.push_str("<strong>"),
                Tag::Strikethrough => out.push_str("<del>"),
                Tag::Link { link_type: LinkType::WikiLink { .. }, .. } => out.push_str("<a class=\"wikilink\">"),
                Tag::Link { dest_url, .. } => {
                    out.push_str("<a href=\"");
                    escape(&dest_url, &mut out);
                    out.push_str("\">");
                }
                Tag::Image { dest_url, .. } => {
                    out.push_str("<img src=\"");
                    escape(&picture_src(&dest_url, dir), &mut out);
                    out.push_str("\" alt=\"");
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => out.push_str("</p>\n"),
                TagEnd::Heading(_) => {
                    if let Some((at, n, plain)) = heading.take() {
                        let open = format!("<h{n}>");
                        out.replace_range(at..at + open.len(), &format!("<h{n} id=\"{}\">", crate::preview::slug(&plain)));
                        if title.is_none() {
                            title = Some(plain);
                        }
                        out.push_str(&format!("</h{n}>\n"));
                    }
                }
                TagEnd::BlockQuote(_) => out.push_str("</blockquote>\n"),
                TagEnd::CodeBlock => {
                    if let Some((lang, src)) = code.take() {
                        let drawn = (lang == "mermaid").then(|| crate::preview::mermaid_svg(&src)).flatten();
                        match drawn {
                            Some(svg) => out.push_str(&format!("<div class=\"diagram\">{svg}</div>\n")),
                            None => {
                                out.push_str(if lang.is_empty() { "<pre><code>".to_string() } else { format!("<pre><code class=\"language-{}\">", lang.replace(|c: char| !c.is_alphanumeric() && c != '-', "")) }.as_str());
                                escape(&src, &mut out);
                                out.push_str("</code></pre>\n");
                            }
                        }
                    }
                }
                TagEnd::List(ordered) => out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" }),
                TagEnd::Item => out.push_str("</li>\n"),
                TagEnd::FootnoteDefinition => out.push_str("</p></div>\n"),
                TagEnd::Table => out.push_str("</tbody></table>\n"),
                TagEnd::TableHead => {
                    in_head = false;
                    out.push_str("</tr></thead><tbody>\n");
                }
                TagEnd::TableRow => out.push_str("</tr>\n"),
                TagEnd::TableCell => {
                    cell += 1;
                    out.push_str(if in_head { "</th>" } else { "</td>" });
                }
                TagEnd::Emphasis => out.push_str("</em>"),
                TagEnd::Strong => out.push_str("</strong>"),
                TagEnd::Strikethrough => out.push_str("</del>"),
                TagEnd::Link => out.push_str("</a>"),
                TagEnd::Image => out.push_str("\">"),
                _ => {}
            },
            Event::Text(t) => {
                if let Some((_, _, plain)) = &mut heading {
                    plain.push_str(&t);
                }
                escape(&t, &mut out);
            }
            Event::Code(t) => {
                if let Some((_, _, plain)) = &mut heading {
                    plain.push_str(&t);
                }
                out.push_str("<code>");
                escape(&t, &mut out);
                out.push_str("</code>");
            }
            Event::Html(h) | Event::InlineHtml(h) => out.push_str(&h),
            Event::SoftBreak => out.push('\n'),
            Event::HardBreak => out.push_str("<br>\n"),
            Event::Rule => out.push_str("<hr>\n"),
            Event::TaskListMarker(done) => out.push_str(if done { "<input type=\"checkbox\" checked disabled> " } else { "<input type=\"checkbox\" disabled> " }),
            Event::FootnoteReference(label) => {
                out.push_str("<sup><a href=\"#fn-");
                escape(&label, &mut out);
                out.push_str("\">");
                escape(&label, &mut out);
                out.push_str("</a></sup>");
            }
            _ => {}
        }
    }
    let name = title.or_else(|| page.file_stem().map(|s| s.to_string_lossy().to_string())).unwrap_or_default();
    let mut head = String::new();
    escape(&name, &mut head);
    format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{head}</title><style>{STYLE}</style></head><body>\n{out}</body></html>\n")
}

/// Written to a file and run by `osascript` (every Mac has it): loads the HTML in a WebKit view,
/// finds page breaks between blocks and has WebKit draw each page to a PDF, then joins the pages
/// with PDFKit. Prints `ok <pages>` or what went wrong.
const PDF_SCRIPT: &str = r#"
ObjC.import('AppKit'); ObjC.import('WebKit'); ObjC.import('PDFKit');
function run(argv) {
  const html = argv[0], out = argv[1];
  const W = 595, H = 842, M = 40;
  $.NSApplication.sharedApplication;
  let loaded = false, failed = '';
  const pump = (done, ms) => { const end = Date.now() + ms; while (!done() && Date.now() < end) $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.02)); return done(); };
  ObjC.registerSubclass({
    name: 'OsklPdfDelegate', superclass: 'NSObject', protocols: ['WKNavigationDelegate'],
    methods: {
      'webView:didFinishNavigation:': { types: ['void', ['id', 'id']], implementation: function () { loaded = true; } },
      'webView:didFailNavigation:withError:': { types: ['void', ['id', 'id', 'id']], implementation: function () { failed = 'the page did not load'; loaded = true; } },
      'webView:didFailProvisionalNavigation:withError:': { types: ['void', ['id', 'id', 'id']], implementation: function () { failed = 'the page did not load'; loaded = true; } },
    },
  });
  const win = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer($.NSMakeRect(0, 0, W, H), 0, 2, false);
  const wv = $.WKWebView.alloc.initWithFrameConfiguration($.NSMakeRect(0, 0, W, H), $.WKWebViewConfiguration.alloc.init);
  win.contentView = wv;
  wv.navigationDelegate = $.OsklPdfDelegate.alloc.init;
  wv.loadFileURLAllowingReadAccessToURL($.NSURL.fileURLWithPath(html), $.NSURL.fileURLWithPath('/'));
  if (!pump(() => loaded, 30000)) return 'the page took too long to load';
  if (failed) return failed;
  // Where each page starts: before the block that wouldn't fit; a block taller than a page is cut.
  let res = null;
  const js = '(function(){var page=' + (H - 2 * M) + ',ys=[' + M + '];var kids=document.body.children;for(var i=0;i<kids.length;i++){var r=kids[i].getBoundingClientRect(),t=r.top+window.scrollY,b=r.bottom+window.scrollY;while(b-ys[ys.length-1]>page){ys.push(t>ys[ys.length-1]?t:ys[ys.length-1]+page);}}return JSON.stringify(ys);})()';
  wv.evaluateJavaScriptCompletionHandler(js, function (v) { res = v ? ObjC.unwrap(v) : ''; });
  if (!pump(() => res !== null, 15000) || !res) return 'could not measure the page';
  const ys = JSON.parse(res);
  const pdf = $.PDFDocument.alloc.init;
  for (let k = 0; k < ys.length; k++) {
    // Only this page's blocks show: the margins above and below stay white.
    const lo = k === 0 ? -1e9 : ys[k], hi = k + 1 < ys.length ? ys[k + 1] : 1e9;
    let shown = null;
    wv.evaluateJavaScriptCompletionHandler('(function(){var kids=document.body.children;for(var i=0;i<kids.length;i++){var r=kids[i].getBoundingClientRect(),t=r.top+window.scrollY,b=r.bottom+window.scrollY;kids[i].style.visibility=(b>' + lo + '+1&&t<' + hi + '-1)?"visible":"hidden";}return "x";})()', function (v) { shown = v ? ObjC.unwrap(v) : ''; });
    if (!pump(() => shown !== null, 15000)) return 'could not lay out page ' + (k + 1);
    let data = null, fin = false;
    const cfg = $.WKPDFConfiguration.alloc.init;
    cfg.rect = $.NSMakeRect(0, k === 0 ? 0 : ys[k] - M, W, H);
    wv.createPDFWithConfigurationCompletionHandler(cfg, function (d) { data = d; fin = true; });
    if (!pump(() => fin, 20000) || !data) return 'page ' + (k + 1) + ' failed';
    pdf.insertPageAtIndex($.PDFDocument.alloc.initWithData(data).pageAtIndex(0), pdf.pageCount);
  }
  if (!pdf.writeToFile(out)) return 'could not write the file';
  return 'ok ' + pdf.pageCount;
}
"#;

/// A browser where Windows installs it: off PATH. Edge is on every Windows.
fn in_programs(name: &str) -> Option<std::path::PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let at = match name {
        "msedge" => "Microsoft/Edge/Application/msedge.exe",
        "chrome" => "Google/Chrome/Application/chrome.exe",
        "brave" => "BraveSoftware/Brave-Browser/Application/brave.exe",
        _ => return None,
    };
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(|d| std::path::PathBuf::from(d).join(at)).find(|p| p.is_file())
}

/// Prints the HTML to a PDF with what's installed (outside macOS): a browser, else a converter.
fn print(html: &Path, target: &Path, dir: &Path) -> Result<(), String> {
    let on_path = |name: &&str| crate::tools::search_path().into_iter().find_map(|d| crate::tools::runs_from(&d, name)).or_else(|| in_programs(name));
    let browsers = ["msedge", "chrome", "brave", "chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "brave-browser", "microsoft-edge", "microsoft-edge-stable", "vivaldi"];
    std::fs::remove_file(target).ok();
    let mut run = if let Some(b) = browsers.iter().find_map(on_path) {
        let mut c = crate::system::command(b);
        // A profile of its own: the person's browser may be open.
        c.args(["--headless", "--disable-gpu", "--no-first-run", "--no-pdf-header-footer"]).arg(format!("--user-data-dir={}", dir.join("browser").display())).arg(format!("--print-to-pdf={}", target.display())).arg(crate::system::file_url(html));
        c
    } else if let Some(c) = ["weasyprint", "wkhtmltopdf"].iter().find_map(on_path) {
        let mut c = crate::system::command(c);
        c.arg(html).arg(target);
        c
    } else {
        return Err("Making a PDF needs a browser such as Chromium or Chrome (or WeasyPrint) installed. HTML needs nothing.".into());
    };
    let out = run.stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let err = String::from_utf8_lossy(&out.stderr);
    if target.is_file() { Ok(()) } else { Err(err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("The PDF couldn't be made").to_string()) }
}

/// Writes the page to `target` as HTML, or as a PDF (made from the HTML by WebKit through
/// `osascript`: nothing to install, and it prints what a browser would).
pub fn export(page: &Path, text: &str, target: &Path, pdf: bool) -> Result<(), String> {
    let html = html(text, page);
    if !pdf {
        return std::fs::write(target, html).map_err(|e| e.to_string());
    }
    let dir = std::env::temp_dir().join(format!("oskl-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (page_html, script) = (dir.join("page.html"), dir.join("pdf.js"));
    std::fs::write(&page_html, html).and_then(|_| std::fs::write(&script, PDF_SCRIPT)).map_err(|e| e.to_string())?;
    if !cfg!(target_os = "macos") {
        let made = print(&page_html, target, &dir);
        std::fs::remove_dir_all(&dir).ok();
        return made;
    }
    let run = std::process::Command::new("/usr/bin/osascript").arg("-l").arg("JavaScript").arg(&script).arg(&page_html).arg(target).output();
    std::fs::remove_dir_all(&dir).ok();
    let out = run.map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if said.starts_with("ok") && target.is_file() { Ok(()) } else { Err(if said.is_empty() { err } else { said }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_becomes_standalone_html() {
        let dir = std::env::temp_dir().join(format!("oskl-md-export-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/a.png"), [1u8, 2, 3, 4]).unwrap();
        let md = "---\ntitle: x\n---\n\n# My *page*\n\nText with `code`, a [link](https://x.dev) and [[other#Part|a note]].\n\n- [x] done\n- [ ] todo\n\n| a | b |\n|:-:|--:|\n| 1 | 2 |\n\n![pic](assets/a.png)\n\n```rust\nlet a = 1 < 2;\n```\n";
        let html = html(md, &dir.join("page.md"));
        assert!(html.contains("<title>My page</title>") && html.contains("<h1 id=\"my-page\">My <em>page</em></h1>"), "{html}");
        assert!(!html.contains("title: x"), "front matter isn't shown");
        assert!(html.contains("<a href=\"https://x.dev\">link</a>") && html.contains("class=\"wikilink\">a note</a>"));
        assert!(html.contains("<input type=\"checkbox\" checked disabled> done") && html.contains("<th style=\"text-align:center\">a</th>") && html.contains("<td style=\"text-align:right\">2</td>"));
        assert!(html.contains("src=\"data:image/png;base64,AQIDBA==\" alt=\"pic\""), "pictures go inside the file");
        assert!(html.contains("<pre><code class=\"language-rust\">let a = 1 &lt; 2;"), "code is escaped");
        assert!(html.contains("<style>") && !html.contains("<link"), "styles are inline");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_pdf_is_made_from_the_html() {
        let dir = std::env::temp_dir().join(format!("oskl-md-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let md: String = (1..=120).map(|i| format!("Paragraph {i}, with enough words in it to take a line or two of the page.\n\n")).collect();
        let target = dir.join("out.pdf");
        let made = export(&dir.join("long.md"), &format!("# Long\n\n{md}"), &target, true);
        // (Outside macOS it takes a browser, which may not be there.)
        if !cfg!(target_os = "macos") && made.as_ref().is_err_and(|e| e.to_string().contains("needs a browser")) {
            return;
        }
        made.unwrap();
        let bytes = std::fs::read(&target).unwrap();
        let pages = bytes.windows(11).filter(|w| w == b"/Type /Page").count() + bytes.windows(10).filter(|w| w == b"/Type/Page").count();
        assert!(bytes.starts_with(b"%PDF") && pages >= 3, "{pages} pages");
        std::fs::remove_dir_all(&dir).ok();
    }
}

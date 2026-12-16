//! The cell viewer under an open row: the selected cell's value as it reads best. JSON indented and
//! foldable (the read-only editor the API tab shows responses in), binary as hex or base64 (a
//! picture drawn), long text wrapped, and a timestamp also in UTC and local time.

use super::*;

/// Hex digits of `s` as bytes (None if there is any other character or an odd number).
fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0 && !s.is_empty()).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// A binary value as the engines show it (`\x89504E…`, `0x…`, `x'…'`), with whether it was cut short
/// (those end with "…"). A column that is known not to hold bytes isn't taken for one.
pub(super) fn bytes_of(value: &str, ty: &str) -> Option<(Vec<u8>, bool)> {
    let t = ty.to_lowercase();
    if !t.is_empty() && !["bytea", "blob", "binary", "image", "bit", "raw"].iter().any(|w| t.contains(w)) {
        return None;
    }
    let (v, cut) = value.strip_suffix('…').map_or((value, false), |v| (v, true));
    let hex = v.strip_prefix("\\x").or_else(|| v.strip_prefix("0x")).or_else(|| v.strip_prefix("0X")).or_else(|| v.strip_prefix("x'").or_else(|| v.strip_prefix("X'")).map(|r| r.trim_end_matches('\'')))?;
    let bytes = unhex(hex)?;
    (bytes.len() >= 2).then_some((bytes, cut))
}

/// The extension of the picture these bytes are (PNG, JPEG, GIF, WebP).
pub(super) fn image_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// `00000000  89 50 4e 47 …  |.PNG…|`, sixteen bytes a line.
pub(super) fn hex_dump(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len() * 4);
    for (i, line) in b.chunks(16).enumerate() {
        let hex: Vec<String> = line.iter().map(|x| format!("{x:02x}")).collect();
        let text: String = line.iter().map(|x| if (0x20..0x7f).contains(x) { *x as char } else { '.' }).collect();
        out.push_str(&format!("{:08x}  {:<47}  |{text}|\n", i * 16, hex.join(" ")));
    }
    out
}

/// An object or array written as JSON, indented (None: it isn't JSON). A string alone isn't taken for it.
pub(super) fn json_of(s: &str) -> Option<String> {
    let t = s.trim();
    (t.starts_with(['{', '[']) && t.ends_with(['}', ']'])).then_some(())?;
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    serde_json::to_string_pretty(&v).ok()
}

/// `2026-01-02 03:04:05.5+02:00` / `…T…Z`: seconds since the epoch (UTC), the fraction text, and
/// whether the value said its zone (else it is read as UTC).
pub(super) fn parse_timestamp(s: &str) -> Option<(i64, String, bool)> {
    let s = s.trim();
    let (date, rest) = s.split_once([' ', 'T'])?;
    let mut d = date.splitn(3, '-');
    let (y, m, day): (i64, i64, i64) = (d.next()?.parse().ok()?, d.next()?.parse().ok()?, d.next()?.parse().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&day) && date.len() == 10).then_some(())?;
    let split = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(split);
    let mut t = clock.splitn(3, ':');
    let (h, mi): (i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    let (sec, frac): (i64, String) = match t.next()?.split_once('.') {
        Some((a, f)) => (a.parse().ok()?, f.to_string()),
        None => (clock.rsplit(':').next()?.parse().ok()?, String::new()),
    };
    ((0..24).contains(&h) && (0..60).contains(&mi) && (0..61).contains(&sec) && frac.chars().all(|c| c.is_ascii_digit())).then_some(())?;
    let offset = match zone {
        "" => None,
        "Z" | "z" => Some(0),
        z => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let digits: String = z[1..].chars().filter(char::is_ascii_digit).collect();
            let (oh, om): (i64, i64) = match digits.len() {
                2 => (digits.parse().ok()?, 0),
                4 => (digits[..2].parse().ok()?, digits[2..].parse().ok()?),
                _ => return None,
            };
            Some(sign * (oh * 3600 + om * 60))
        }
    };
    // shortcut: seconds added on so a leap second (:60) still reads.
    let local = chrono::NaiveDate::from_ymd_opt(y as i32, m as u32, day as u32)?.and_hms_opt(h as u32, mi as u32, 0)?.and_utc().timestamp() + sec;
    Some((local - offset.unwrap_or(0), frac, offset.is_some()))
}

/// `2026-01-02 03:04:05` for these seconds since the epoch, with an offset in seconds added.
fn written(secs: i64, offset: i64) -> String {
    chrono::DateTime::from_timestamp(secs + offset, 0).map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// This computer's offset from UTC at that moment, in seconds (east is positive).
fn local_offset(secs: i64) -> i64 {
    use chrono::Offset;
    chrono::DateTime::from_timestamp(secs, 0).map_or(0, |t| t.with_timezone(&chrono::Local).offset().fix().local_minus_utc().into())
}

/// A timestamp value in UTC and in local time: two labeled lines.
pub(super) fn time_lines(value: &str) -> Option<[(String, String); 2]> {
    let (secs, frac, zoned) = parse_timestamp(value)?;
    let frac = if frac.is_empty() { String::new() } else { format!(".{frac}") };
    let off = local_offset(secs);
    let sign = if off < 0 { '-' } else { '+' };
    Some([
        (if zoned { "UTC".into() } else { "UTC (the value has no zone)".into() }, format!("{}{frac}", written(secs, 0))),
        ("Local".into(), format!("{}{frac} {sign}{:02}:{:02}", written(secs, off), off.abs() / 3600, off.abs() / 60 % 60)),
    ])
}

/// What the viewer shows for a value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shown {
    Json(String),
    Binary { bytes: Vec<u8>, cut: bool, ext: Option<&'static str> },
    /// Long or many-lined text.
    Text,
}

/// How a value is shown in the viewer (None: it is short plain text, which the field list shows).
pub(super) fn classify(value: &str, ty: &str) -> Option<Shown> {
    if let Some((bytes, cut)) = bytes_of(value, ty) {
        let ext = image_ext(&bytes);
        return Some(Shown::Binary { bytes, cut, ext });
    }
    if let Some(j) = json_of(value) {
        return Some(Shown::Json(j));
    }
    (value.chars().count() > 120 || value.contains('\n')).then_some(Shown::Text)
}

/// The viewer's state: the editor that shows text, the picture's file.
pub(super) struct CellView {
    /// What the editor shows now: the cell, and the form (base64 or not).
    shown: (Option<usize>, usize, usize, bool, usize),
    editor: Entity<Editor>,
    picture: Option<PathBuf>,
    pub(super) base64: bool,
}

impl CellView {
    pub(super) fn new(cx: &mut App) -> CellView {
        let editor = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::Full, cx);
            e.read_only = true;
            e.wrap = true;
            e
        });
        CellView { shown: (None, usize::MAX, usize::MAX, false, 0), editor, picture: None, base64: false }
    }
}

impl Drop for CellView {
    fn drop(&mut self) {
        if let Some(p) = self.picture.take() {
            std::fs::remove_file(p).ok();
        }
    }
}

impl DbView {
    /// The selected cell of the open row `r`, if it has something to show.
    pub(super) fn render_cell_view(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let gv = self.grid_of(which)?;
        let (sr, c) = gv.sel?;
        let (column, value, ty) = (gv.grid.columns.get(c)?.clone(), gv.grid.rows.get(r)?.get(c)?.clone()?, gv.types.get(c).cloned().unwrap_or_default());
        if sr != r || gv.grid.trees.is_some() {
            return None;
        }
        let timestamps = time_lines(&value);
        let body = classify(&value, &ty);
        if body.is_none() && timestamps.is_none() {
            return None;
        }
        let view = self.cell_view.get_or_insert_with(|| CellView::new(cx));
        let base64 = view.base64;
        // What the editor holds: the text of this value in this form.
        let (text, lang) = match &body {
            Some(Shown::Json(j)) => (j.clone(), "json"),
            Some(Shown::Binary { bytes, .. }) if base64 => (crate::api::send::base64(bytes), ""),
            Some(Shown::Binary { bytes, .. }) => (hex_dump(bytes), ""),
            Some(Shown::Text) => (value.clone(), ""),
            None => (String::new(), ""),
        };
        let key = (which, r, c, base64, text.len());
        let editor = view.editor.clone();
        if view.shown != key {
            view.shown = key;
            editor.update(cx, |e, cx| {
                e.set_language(lang, cx);
                e.set_text(&text, cx);
                e.go_to(0, 0, cx);
            });
            if let Some(old) = view.picture.take() {
                std::fs::remove_file(old).ok();
            }
            if let Some(Shown::Binary { bytes, ext: Some(ext), .. }) = &body {
                static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let p = std::env::temp_dir().join(format!("oskl-cell-{}-{}.{ext}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
                if std::fs::write(&p, bytes).is_ok() {
                    view.picture = Some(p);
                }
            }
        }
        let picture = view.picture.clone();
        let title = match &body {
            Some(Shown::Json(_)) => format!("{column} · JSON"),
            Some(Shown::Binary { bytes, cut, ext }) => format!("{column} · {}{} bytes{}", ext.map(|e| format!("{} image, ", e.to_uppercase())).unwrap_or_default(), bytes.len(), if *cut { " (the first ones)" } else { "" }),
            Some(Shown::Text) => format!("{column} · text"),
            None => column.clone(),
        };
        let copy = if matches!(body, Some(Shown::Binary { .. })) { text.clone() } else { value.clone() };
        let binary = matches!(body, Some(Shown::Binary { .. }));
        let toggle = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            ui::segment(id, label, on).debug_selector(move || id.to_string()).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(cv) = &mut v.cell_view {
                    cv.base64 = id == "db-cell-base64";
                }
                cx.notify();
            }))
        };
        Some(
            div()
                .debug_selector(|| "db-cell-view".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .mt(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::MEDIUM).text_color(theme::fg_dim()).child(title))
                        .when(binary, |el| el.child(ui::segmented().child(toggle("db-cell-hex", "Hex", !base64, cx)).child(toggle("db-cell-base64", "Base64", base64, cx))))
                        .child(ui::icon_button("db-cell-copy", "copy").tooltip(ui::tooltip("Copy what is shown")).on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))),
                )
                .when_some(picture, |el, p| el.child(div().flex().justify_center().p(px(8.)).rounded(theme::r_sm()).border_1().border_color(theme::border()).child(gpui::img(p).max_w_full().max_h(px(240.)).object_fit(gpui::ObjectFit::Contain))))
                .when(body.is_some(), |el| el.child(div().h(px(220.)).rounded(theme::r_md()).border_1().border_color(theme::border_input()).overflow_hidden().child(editor)))
                .children(timestamps.map(|lines| {
                    div().flex().flex_col().gap(px(2.)).font_family(theme::mono_font()).children(lines.into_iter().map(|(what, when)| {
                        div().flex().gap(px(12.)).child(div().w(px(200.)).flex_none().text_color(theme::fg_muted()).child(what)).child(div().text_color(theme::fg()).child(when))
                    }))
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_values_are_read_back_as_bytes() {
        assert_eq!(bytes_of("\\x89504e47", "bytea"), Some((vec![0x89, 0x50, 0x4e, 0x47], false)));
        assert_eq!(bytes_of("0xCAFEBABE…", ""), Some((vec![0xca, 0xfe, 0xba, 0xbe], true)));
        assert_eq!(bytes_of("x'0102'", ""), Some((vec![1, 2], false)));
        assert_eq!(bytes_of("0xCAFE", "varchar(10)"), None, "text that looks like hex stays text");
        assert_eq!(bytes_of("0xZZ", ""), None);
        assert_eq!(bytes_of("0x1", ""), None);
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0u8; 8]].concat();
        assert_eq!(image_ext(&png), Some("png"));
        assert_eq!(image_ext(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(image_ext(b"GIF89a.."), Some("gif"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(b"nothing"), None);
        let dump = hex_dump(b"Hi\x00");
        assert!(dump.starts_with("00000000  48 69 00 ") && dump.ends_with("  |Hi.|\n") && dump.len() == 8 + 2 + 47 + 2 + 5 + 1, "{dump:?}");
        assert_eq!(hex_dump(&[7u8; 17]).lines().count(), 2);
        assert_eq!(crate::api::send::base64(b"Hi\x00"), "SGkA");
    }

    #[test]
    fn values_are_sorted_by_how_they_read_best() {
        assert_eq!(classify("{\"a\":[1,2]}", "jsonb"), Some(Shown::Json("{\n  \"a\": [\n    1,\n    2\n  ]\n}".into())));
        assert_eq!(classify("[1, 2", ""), None, "broken JSON is only text");
        assert_eq!(classify("short", "text"), None);
        assert_eq!(classify("two\nlines", "text"), Some(Shown::Text));
        assert_eq!(classify(&"x ".repeat(100), "text"), Some(Shown::Text));
        assert!(matches!(classify("\\xcafe", "bytea"), Some(Shown::Binary { ext: None, cut: false, .. })));
    }

    #[test]
    fn timestamps_are_shown_in_utc_and_local_time() {
        assert_eq!(parse_timestamp("1970-01-01 00:00:00"), Some((0, String::new(), false)));
        assert_eq!(parse_timestamp("2026-01-02T03:04:05.250+02:00"), Some((1_767_323_045 - 7200, "250".into(), true)));
        assert_eq!(parse_timestamp("2024-02-29 12:00:00Z").map(|t| written(t.0, 0)), Some("2024-02-29 12:00:00".into()));
        assert_eq!(parse_timestamp("2026-01-02 03:04:05-05").map(|t| written(t.0, 0)), Some("2026-01-02 08:04:05".into()));
        assert_eq!(parse_timestamp("2026-13-02 03:04:05"), None);
        assert_eq!(parse_timestamp("not a date"), None);
        assert_eq!(parse_timestamp("12.5"), None);
        assert_eq!(parse_timestamp("2026-02-30 00:00:00"), None);
        let [utc, local] = time_lines("2026-06-01 10:00:00+00").unwrap();
        assert_eq!((utc.0.as_str(), utc.1.as_str(), local.0.as_str()), ("UTC", "2026-06-01 10:00:00", "Local"));
        assert!(time_lines("2026-06-01 10:00:00").unwrap()[0].0.contains("no zone"));
    }
}

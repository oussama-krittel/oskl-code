use super::*;

impl Editor {
    // ------------------------------------------------------------ completion

    pub(super) fn flavor(&self) -> Option<Flavor> {
        if self.mode != EditorMode::Full {
            return None;
        }
        complete::flavor(self.lang.or_else(|| self.path.as_deref().and_then(highlight::detect)))
    }

    /// After a character typed at a single cursor: close tags, then update the suggestions.
    pub(super) fn after_type(&mut self, text: &str) {
        if self.md_after_type() {
            return;
        }
        if self.suggest.is_some() {
            return self.refresh_completion(true);
        }
        let Some(fl) = self.flavor() else { return };
        if !self.buf.extra.is_empty() || !self.buf.sel.is_empty() {
            return;
        }
        let pos = self.buf.sel.head;
        let edit = crate::buffer::EditKind::Other;
        match text {
            ">" => {
                if let Some(close) = complete::close_tag_after_gt(&self.buf, pos, fl) {
                    self.buf.replace(pos..pos, &close, Some(Sel::at(pos)), edit);
                }
            }
            "/" => {
                if let Some(rest) = complete::close_tag_after_slash(&self.buf, pos, fl) {
                    let existing = format!("</{}>", rest.trim_end_matches('>'));
                    let end = (pos + existing.chars().count()).min(self.buf.len());
                    if self.buf.slice(pos..end) == existing {
                        // The closing tag `>` already added is right here: step over it instead.
                        self.buf.replace(pos - 2..pos, "", Some(Sel::at(end - 2)), edit);
                    } else {
                        let n = rest.chars().count() + usize::from(!rest.ends_with('>'));
                        self.buf.replace(pos..pos, &rest, Some(Sel::at(pos + n)), edit);
                    }
                }
            }
            _ => {}
        }
        self.refresh_completion(true);
    }

    /// Recomputes the suggestion list for the cursor. A new list only opens while typing;
    /// otherwise (backspace) the open one is refiltered or closed.
    pub(super) fn refresh_completion(&mut self, typed: bool) {
        let old = self.completion.take();
        if let Some(suggest) = self.suggest.clone() {
            let (row, col) = self.cursor_rc();
            let before: String = self.buf.line(row).chars().take(col).collect();
            if let Some((prefix, items)) = suggest(&before).filter(|(_, items)| !items.is_empty()) {
                let shown = (0..items.len()).collect();
                self.completion = Some(Completion { ctx: complete::Ctx::Custom { prefix }, items, shown, sel: 0 });
            }
            return;
        }
        let Some(fl) = self.flavor() else { return };
        if !self.buf.extra.is_empty() || !self.buf.sel.is_empty() {
            return;
        }
        let Some(ctx) = complete::context(&self.buf, self.buf.sel.head, fl) else { return };
        let items = match old {
            Some(c) if c.ctx.same_source(&ctx) => c.items,
            _ if typed => complete::candidates(&self.buf, &ctx, fl, self.path.as_deref(), self.root.as_deref()),
            _ => return,
        };
        let shown = complete::filter(&items, ctx.prefix(), 60);
        if !shown.is_empty() {
            self.completion = Some(Completion { ctx, items, shown, sel: 0 });
        }
    }

    /// The suggestions on show (tests).
    #[cfg(test)]
    pub fn completion_labels(&self) -> Vec<String> {
        self.completion.as_ref().map(|c| c.shown.iter().map(|i| c.items[*i].label.clone()).collect()).unwrap_or_default()
    }

    pub fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.completion.take() else { return };
        let item = c.items[c.shown[c.sel]].clone();
        let head = self.buf.sel.head;
        let start = head.saturating_sub(c.ctx.prefix().chars().count());
        let text = format!("{}{}", item.label, item.suffix);
        let cursor = start + text.chars().count() - item.back;
        let link = self.tag_link();
        self.buf.replace(start..head, &text, Some(Sel::at(cursor)), crate::buffer::EditKind::Other);
        self.sync_tag(link);
        self.md_after_accept();
        self.after_edit(cx);
        // Into a folder: keep listing what's inside.
        if item.kind == Kind::Folder {
            self.refresh_completion(true);
        }
    }

    pub(super) fn completion_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ROWS: usize = 10;
        let c = self.completion.as_ref()?;
        let l = self.layout.as_ref()?;
        let (row, col) = self.buf.pos_to_rc(self.buf.sel.head);
        let col = col.saturating_sub(c.ctx.prefix().chars().count());
        let st = self.seg_starts(row);
        let k = seg_index(st, col);
        let x = l.text_left - self.scroll_x + (self.buf.display_col(row, col) - self.buf.display_col(row, st[k])) as f32 * l.char_w;
        let y = l.bounds.top() / px(1.) + l.pad_top + (self.disp_of(row) + k + 1) as f32 * l.line_h - self.scroll_y;
        let first = (c.sel + 1).saturating_sub(ROWS);
        let rows = c.shown.iter().enumerate().skip(first).take(ROWS).map(|(i, &ix)| {
            let it = &c.items[ix];
            div()
                .id(i)
                .flex()
                .items_center()
                .gap(ui::px(6.))
                .px(ui::px(6.))
                .mx(ui::px(4.))
                .h(theme::row_h())
                .rounded(theme::r_sm())
                .when(i == c.sel, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .child(div().w(ui::px(16.)).flex_none().text_color(theme::fg_muted()).child(it.kind.glyph()))
                // A long path keeps its end (the file's name) in view.
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().when(matches!(it.kind, Kind::File | Kind::Folder), |d| d.text_ellipsis_start()).child(it.label.clone()))
                .child(ui::count(it.kind.label()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ed, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(c) = &mut ed.completion {
                            c.sel = i;
                        }
                        ed.accept_completion(cx);
                    }),
                )
        });
        Some(
            deferred(
                // A chat box sits at the bottom of its tab: the list opens above the line typed on.
                anchored().anchor(if self.chat { Anchor::BottomLeft } else { Anchor::TopLeft }).position(point(px(x), px(if self.chat { y - l.line_h } else { y }))).snap_to_window().child(
                    ui::menu().id("completion").w(ui::px(320.)).font_family(theme::mono_font()).children(rows),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

}

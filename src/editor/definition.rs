use super::*;

impl Editor {
    // ------------------------------------------------------------ go to definition

    /// The syntax capture at a column (None for plain text).
    pub(crate) fn capture_at(&self, row: usize, col: usize) -> Option<u8> {
        let spans = self.spans.as_ref()?.get(row)?;
        spans.iter().rev().find(|(r, _)| r.start <= col && col < r.end).map(|(_, h)| *h)
    }

    /// With ⌘ held over `p`: the range to underline and its text colour, only when a click there
    /// would go somewhere (its own declaration counts).
    pub(super) fn link_at(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> Option<(Range<usize>, Hsla)> {
        let l = self.layout.as_ref()?;
        if p.x / px(1.) < l.text_left {
            return None;
        }
        let pos = self.pos_for_point(p);
        self.link_for_pos(pos, cx)
    }

    pub(crate) fn link_for_pos(&mut self, pos: usize, cx: &mut Context<Self>) -> Option<(Range<usize>, Hsla)> {
        use crate::definition::{Found, Hit};
        if let Some((range, target)) = self.md_wiki_range(pos) {
            return target.map(|_| (range, theme::accent_text()));
        }
        let hit = crate::definition::hit_at(&self.buf, pos)?;
        let (range, module) = match &hit {
            Hit::Module(_, r) => (r.clone(), true),
            Hit::Name(_, r) => (r.clone(), false),
        };
        let (row, col) = self.buf.pos_to_rc(range.start);
        let cap = self.capture_at(row, col);
        if !module && self.inert(&range) {
            return None;
        }
        let version = self.buf.version();
        let ok = match &self.link_memo {
            Some((r, v, ok)) if *r == range && *v == version => *ok,
            _ => {
                let ok = match crate::definition::find(&self.buf, range.start, self.path.as_deref(), self.root.as_deref()) {
                    Found::At(_) => true,
                    Found::Nothing => false,
                    Found::Search(name) => match self.cached_definition(&name) {
                        Some(t) => t.is_some(),
                        None => {
                            // Unknown yet: look it up in the background and underline when found.
                            self.search_definition(name, Then::Underline, cx);
                            return None;
                        }
                    },
                };
                self.link_memo = Some((range.clone(), version, ok));
                ok
            }
        };
        ok.then(|| (range, cap.map(highlight::color).unwrap_or_else(theme::fg)))
    }

    /// Whether the name at `range` is code that can't lead anywhere (a keyword, string, comment…).
    pub(super) fn inert(&self, range: &Range<usize>) -> bool {
        const INERT: &[&str] = &["comment", "string", "number", "keyword", "boolean", "punctuation", "operator", "escape", "character", "constant.builtin", "type.builtin", "variable.builtin", "text."];
        let (row, col) = self.buf.pos_to_rc(range.start);
        let kind = self.capture_at(row, col).map(highlight::name).unwrap_or("");
        INERT.iter().any(|k| kind.starts_with(k))
    }

    pub(super) fn update_link(&mut self, cx: &mut Context<Self>) {
        let link = (self.cmd_held && self.mode == EditorMode::Full).then(|| self.link_at(self.last_mouse, cx)).flatten();
        if link != self.link {
            self.link = link;
            cx.notify();
        }
    }

    pub(super) fn modifiers_changed(&mut self, ev: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.cmd_held = ev.modifiers.platform;
        self.update_link(cx);
    }

    pub(super) fn cached_definition(&self, name: &str) -> Option<Option<crate::definition::Target>> {
        self.def_cache.get(name).filter(|(at, _)| at.elapsed() < Duration::from_secs(30)).map(|(_, t)| t.clone())
    }

    /// Looks `name` up across the project off the UI thread, then does `then` with it.
    pub(super) fn search_definition(&mut self, name: String, then: Then, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        if matches!(then, Then::Underline) && !self.def_pending.insert(name.clone()) {
            return;
        }
        let skip = self.path.clone();
        // In JS/TS a name that isn't imported or declared here can only come from an export
        // elsewhere (anything else is a parameter or a local we couldn't place).
        let exported_only = complete::flavor(self.lang.or_else(|| self.path.as_deref().and_then(highlight::detect))).is_some();
        if matches!(then, Then::Go) {
            cx.emit(EditorEvent::Notice(format!("Looking for {name}…")));
        }
        cx.spawn(async move |this, cx| {
            let n = name.clone();
            let found = cx.background_spawn(async move { crate::definition::search_project(&root, &n, skip.as_deref(), exported_only) }).await;
            this.update(cx, |ed, cx| {
                ed.def_pending.remove(&name);
                ed.def_cache.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(30));
                ed.def_cache.insert(name.clone(), (std::time::Instant::now(), found.clone()));
                match then {
                    Then::Go => match found {
                        Some(t) => ed.land(t, cx),
                        None => cx.emit(EditorEvent::Notice(format!("No definition found for {name}"))),
                    },
                    Then::Underline => {
                        ed.link_memo = None;
                        ed.update_link(cx);
                    }
                    // Only if that name is still what the card is wanted for.
                    Then::Hover(range, keyboard) => {
                        let wanted = if keyboard { range.contains(&ed.buf.sel.head) || range.end == ed.buf.sel.head } else { ed.hover_wait.as_ref() == Some(&range) };
                        if let Some(t) = found.filter(|_| wanted) {
                            ed.open_hover(range, t, keyboard, cx);
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Through the workspace even within this file, so ⌃- can come back.
    pub(super) fn land(&mut self, t: crate::definition::Target, cx: &mut Context<Self>) {
        if self.path.is_some() {
            cx.emit(EditorEvent::OpenAt(t));
        } else {
            self.go_to(t.row, t.col, cx);
        }
    }

    pub(super) fn go_to_definition_action(&mut self, _: &GoToDefinition, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_definition(self.buf.sel.head, cx);
    }

    /// Jumps to what's at `pos`: in this file directly, in another through the workspace, or
    /// after a project-wide search in the background.
    pub fn go_to_definition(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.completion = None;
        if self.md_wiki_go(pos, cx) {
            return;
        }
        // The language server knows best; without one (or when it finds nothing) we look ourselves.
        if self.mode == EditorMode::Full
            && let Some(task) = crate::lsp::definition(self, pos, cx)
        {
            cx.spawn(async move |this, cx| {
                let found = task.await;
                this.update(cx, |ed, cx| match found {
                    Some(t) => ed.land(t, cx),
                    None => ed.own_definition(pos, cx),
                })
                .ok();
            })
            .detach();
            return;
        }
        self.own_definition(pos, cx);
    }

    pub(super) fn own_definition(&mut self, pos: usize, cx: &mut Context<Self>) {
        use crate::definition::Found;
        match crate::definition::find(&self.buf, pos, self.path.as_deref(), self.root.as_deref()) {
            Found::At(t) => self.land(t, cx),
            Found::Nothing => {}
            Found::Search(name) => match self.cached_definition(&name) {
                Some(Some(t)) => self.land(t, cx),
                Some(None) => cx.emit(EditorEvent::Notice(format!("No definition found for {name}"))),
                None => self.search_definition(name, Then::Go, cx),
            },
        }
    }

}

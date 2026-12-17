//! Documents: opening rows, editing cells and JSON in place, cards and nested values.

use super::*;

impl DbView {
    /// Opens a row in place (or closes it, if it's the open one).
    pub(super) fn toggle_row(&mut self, which: Option<usize>, row: usize, col: Option<usize>, cx: &mut Context<Self>) {
        let Some(gv) = self.grid_of_mut(which) else { return };
        if row >= gv.grid.rows.len() {
            return;
        }
        let before = gv.open;
        gv.rows.clear();
        gv.anchor = Some(row);
        gv.open = if before == Some(row) && col == gv.sel.map(|s| s.1) { None } else { Some(row) };
        gv.sel = Some((row, col.or(gv.sel.map(|s| s.1)).unwrap_or(0)));
        for r in [before, gv.open].into_iter().flatten() {
            gv.list.splice(r..r + 1, 1);
        }
        cx.notify();
    }

    /// Opens another row (↑ ↓), keeping it in view.
    pub(super) fn open_row(&mut self, which: Option<usize>, row: usize, cx: &mut Context<Self>) {
        let Some(gv) = self.grid_of_mut(which) else { return };
        if row >= gv.grid.rows.len() {
            return;
        }
        let before = gv.open;
        let top = gv.list.logical_scroll_top();
        gv.open = Some(row);
        gv.sel = Some((row, gv.sel.map(|s| s.1).unwrap_or(0)));
        for r in [before, gv.open].into_iter().flatten() {
            gv.list.splice(r..r + 1, 1);
        }
        match before {
            // The open section stays where it is on screen; the rows move through it.
            Some(b) if b != row => {
                let item_ix = (top.item_ix as isize + row as isize - b as isize).clamp(0, gv.grid.rows.len().saturating_sub(1) as isize) as usize;
                gv.list.scroll_to(gpui::ListOffset { item_ix, offset_in_item: top.offset_in_item });
            }
            _ => gv.list.scroll_to_reveal_item(row),
        }
        cx.notify();
    }

    // ------------------------------------------------------------ editing documents in place

    /// The row's changes (begun with its document as shown).
    pub(super) fn doc_edit(&mut self, which: Option<usize>, row: usize) -> Option<&mut DocEdit> {
        let gv = self.grid_of_mut(which)?;
        let t = gv.grid.trees.as_ref()?.get(row)?.clone();
        Some(gv.edits.entry(row).or_insert_with(|| DocEdit { original: t.clone(), working: t, ops: Vec::new(), changed: HashSet::new(), removed: Vec::new(), saving: false, error: None }))
    }

    /// Redraws a card (its height may change).
    pub(super) fn remeasure(&mut self, which: Option<usize>, row: usize, cx: &mut Context<Self>) {
        if let Some(gv) = self.grid_of_mut(which) {
            gv.list.splice(row..row + 1, 1);
        }
        cx.notify();
    }

    /// Applies a change to a card's document; `mark` is the field to highlight.
    pub(super) fn edit_op(&mut self, which: Option<usize>, row: usize, op: compass::Op, mark: Option<Vec<Seg>>, cx: &mut Context<Self>) -> bool {
        if let Some(t) = self.doc_tree(which, row)
            && let Err(e) = compass::editable(&t)
        {
            cx.emit(Request::Error(e));
            return false;
        }
        let Some(e) = self.doc_edit(which, row) else { return false };
        let ok = match compass::apply_tree(&mut e.working, &op) {
            Ok(()) => {
                // Inserting or removing in an array moves the highlights after it; keep it simple: forget those.
                if matches!(op, compass::Op::Remove(_) | compass::Op::Insert(..)) {
                    let parent: Vec<Seg> = match &op {
                        compass::Op::Remove(p) => p[..p.len().saturating_sub(1)].to_vec(),
                        compass::Op::Insert(p, ..) => p.clone(),
                        _ => Vec::new(),
                    };
                    e.changed.retain(|c| !(c.len() > parent.len() && c.starts_with(&parent) && matches!(c[parent.len()], Seg::Idx(_))));
                }
                if let Some(m) = mark {
                    e.changed.insert(m);
                }
                e.follow(&op);
                e.ops.push(op);
                e.error = None;
                // Back to the document as loaded: nothing to save, nothing highlighted.
                if e.working == e.original && e.removed.is_empty() {
                    e.ops.clear();
                    e.changed.clear();
                }
                true
            }
            Err(err) => {
                e.error = Some(err);
                false
            }
        };
        self.remeasure(which, row, cx);
        ok
    }

    /// The trash on a field: it's marked removed (red, with an undo) and goes with Update.
    pub(super) fn mark_removed(&mut self, which: Option<usize>, row: usize, path: Vec<Seg>, cx: &mut Context<Self>) {
        if let Some(t) = self.doc_tree(which, row)
            && let Err(e) = compass::editable(&t)
        {
            return cx.emit(Request::Error(e));
        }
        let Some(e) = self.doc_edit(which, row) else { return };
        if !e.removed.contains(&path) {
            e.removed.push(path);
        }
        self.remeasure(which, row, cx);
    }

    /// The undo on a removed field: it stays.
    pub(super) fn unremove(&mut self, which: Option<usize>, row: usize, path: Vec<Seg>, cx: &mut Context<Self>) {
        let Some(e) = self.doc_edit(which, row) else { return };
        e.removed.retain(|p| *p != path);
        if e.working == e.original && e.removed.is_empty() {
            e.ops.clear();
            e.changed.clear();
        }
        self.remeasure(which, row, cx);
    }

    /// Double-click: types into a key (or value) in place.
    pub(super) fn start_edit(&mut self, which: Option<usize>, row: usize, path: Vec<Seg>, key: bool, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        if let Some(t) = self.doc_tree(which, row)
            && let Err(e) = compass::editable(&t)
        {
            return cx.emit(Request::Error(e));
        }
        // A string too long to show whole (it ends in …): edited as JSON, where it's whole.
        let long = self.grid_of(which).and_then(|g| g.edits.get(&row).map(|e| e.working.clone()).or_else(|| g.grid.trees.as_ref()?.get(row).cloned())).and_then(|t| {
            let mut t = Some(t);
            for s in &path {
                t = match (t, s) {
                    (Some(Tree::Object(f)), Seg::Key(k)) => f.into_iter().find(|(n, _)| n == k).map(|(_, v)| v),
                    (Some(Tree::Array(a)), Seg::Idx(i)) => a.into_iter().nth(*i),
                    _ => None,
                };
            }
            t
        });
        if !key && matches!(&long, Some(Tree::Str(s)) if s.len() > 100_000) {
            return cx.emit(Request::Error("This value is too long to edit here: edit the document as JSON (the pencil, in the JSON view)".into()));
        }
        let Some(e) = self.doc_edit(which, row) else { return };
        let mut ty = "String";
        let text = match (key, path.last()) {
            (true, Some(Seg::Key(k))) => k.clone(),
            (true, _) => return,
            (false, _) => {
                let mut t = Some(&e.working);
                for s in &path {
                    t = match (t, s) {
                        (Some(Tree::Object(f)), Seg::Key(k)) => f.iter().find(|(n, _)| n == k).map(|(_, v)| v),
                        (Some(Tree::Array(a)), Seg::Idx(i)) => a.get(*i),
                        _ => None,
                    };
                }
                if let Some(t) = t {
                    ty = compass::type_of(t);
                }
                t.map(compass::edit_text).unwrap_or_default()
            }
        };
        let editor = input("", &text, cx);
        editor.update(cx, |ed, cx| {
            ed.pairs = true;
            ed.buf.select_all();
            cx.notify();
        });
        window.focus(&editor.read(cx).focus_target(cx), cx);
        let sub = cx.subscribe_in(&editor, window, |v: &mut DbView, _, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Submit => v.commit_edit(window, cx),
            EditorEvent::Cancel => v.cancel_edit(cx),
            _ => {}
        });
        self.editing = Some(Editing { which, row, path, key, fresh, editor, _sub: sub, ty, ty_chosen: false, anchor_col: self.edit_anchor });
        self.remeasure(which, row, cx);
    }

    /// Enter: the typed key or value goes into the document.
    pub(super) fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editing.take() else { return };
        let text = ed.editor.read(cx).text();
        let (which, row) = (ed.which, ed.row);
        if ed.key {
            let new = text.trim().to_string();
            let Some(Seg::Key(old)) = ed.path.last().cloned() else { return };
            if new.is_empty() {
                if let Some(e) = self.doc_edit(which, row) {
                    e.error = Some("A field needs a name".into());
                }
                // Asked again.
                self.editing = Some(ed);
                return self.remeasure(which, row, cx);
            }
            let mut renamed = ed.path.clone();
            *renamed.last_mut().unwrap() = Seg::Key(new.clone());
            if new != old && !self.edit_op(which, row, compass::Op::Rename(ed.path.clone(), new), Some(renamed.clone()), cx) {
                self.editing = Some(ed);
                return;
            }
            // A new field: its value next.
            if ed.fresh {
                self.start_edit(which, row, renamed, false, true, window, cx);
            }
            return self.remeasure(which, row, cx);
        }
        let was = self.doc_edit(which, row).and_then(|e| {
            let mut t = Some(&e.working);
            for s in &ed.path {
                t = match (t, s) {
                    (Some(Tree::Object(f)), Seg::Key(k)) => f.iter().find(|(n, _)| n == k).map(|(_, v)| v),
                    (Some(Tree::Array(a)), Seg::Idx(i)) => a.get(*i),
                    _ => None,
                };
            }
            t.cloned()
        });
        // A field just added (empty) takes whatever is typed, read as a value if it is one.
        let prev = was.filter(|_| !ed.fresh);
        // The type picked (or the field's own); a new field's text is read as whatever value it is.
        let value = if ed.fresh && !ed.ty_chosen { compass::edit_value(&text, prev.as_ref()) } else { compass::typed_value(&text, ed.ty) };
        match value {
            Ok(v) => {
                let unchanged = prev.as_ref().is_some_and(|p| *p == crate::db::compass_tree(&v));
                if !unchanged {
                    self.edit_op(which, row, compass::Op::Set(ed.path.clone(), v), Some(ed.path.clone()), cx);
                }
            }
            Err(e) => {
                if let Some(d) = self.doc_edit(which, row) {
                    d.error = Some(e);
                }
                self.editing = Some(ed);
            }
        }
        self.remeasure(which, row, cx);
    }

    /// The value's type, a menu of them (Compass's) when clicked.
    pub(super) fn type_picker(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(ed) = &self.editing else { return div().into_any_element() };
        if ed.key {
            return div().into_any_element();
        }
        let ty = ed.ty;
        div()
            .relative()
            .flex_none()
            .child(
                ui::button("db-type-button", ty, None, ui::Btn::Secondary)
                    .debug_selector(|| "db-type-button".into())
                    .gap(px(4.))
                    .h(theme::h_mini())
                    .px(px(6.))
                    .font_family(theme::ui_font())
                    .text_size(theme::text_sm())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |v, ev: &gpui::ClickEvent, _, cx| {
                        let items = compass::TYPES
                            .iter()
                            .map(|&t| {
                                ui::pop_item(t, "", move |v: &mut Self, window, cx| {
                                    if let Some(ed) = v.editing.as_mut() {
                                        ed.ty = t;
                                        ed.ty_chosen = true;
                                        window.focus(&ed.editor.read(cx).focus_target(cx), cx);
                                    }
                                })
                                .map(|i| i.checked(t == ty).sel(format!("db-type-{t}")))
                            })
                            .collect();
                        v.menu = Some(ui::PopMenu::new(ev.position(), items));
                        cx.notify();
                    }))
                    .child(ui::small_icon("chevron-down", theme::fg_dim()).size(px(12.))),
            )
            .into_any_element()
    }

    /// Table: the edit box over a cell, with its type, add a field after it, remove it.
    pub(super) fn cell_editor(&self, which: Option<usize>, r: usize, (width, left): (gpui::Pixels, gpui::Pixels), cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(ed) = &self.editing else { return div().into_any_element() };
        let path = ed.path.clone();
        let (p_add, p_del) = (path.clone(), path.clone());
        // A field being added has no column: say what's being typed.
        let label = match (ed.key, ed.fresh, path.last()) {
            (true, _, _) => Some("New field name".to_string()),
            (false, true, Some(Seg::Key(k))) => Some(format!("{k} =")),
            _ => None,
        };
        deferred(
            ui::menu()
                .debug_selector(|| "db-cell-editor".into())
                .absolute()
                .top(px(-4.))
                .left(left)
                .w(width)
                .min_w_0()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .p(px(4.))
                .id("db-cell-editor")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Clicks in it aren't clicks on the cell under it.
                .on_click(|_, _, cx| cx.stop_propagation())
                .when_some(label, |d, l| d.child(div().debug_selector(|| "db-cell-label".into()).flex_none().font_family(theme::ui_font()).text_size(theme::text_sm()).text_color(theme::fg_dim()).child(l)))
                .child(ui::field(ed.editor.clone(), true).flex_1().h(theme::row_h()).px(px(6.)).font_family(theme::mono_font()))
                .child(self.type_picker(cx))
                .child(
                    ui::icon_button("db-cell-add", "plus")
                        .debug_selector(|| "db-cell-add".into())
                        .tooltip(ui::tooltip("Add a field after this one"))
                        .on_click(cx.listener(move |v, _, window, cx| v.add_after(which, r, p_add.clone(), window, cx))),
                )
                .child(ui::icon_button("db-cell-remove", "trash").debug_selector(|| "db-cell-remove".into()).tooltip(ui::tooltip("Remove this field")).on_click(cx.listener(move |v, _, _, cx| {
                    v.editing = None;
                    v.edit_op(which, r, compass::Op::Remove(p_del.clone()), None, cx);
                }))),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// Cancel and Update under a document (a card or a table row), when it has changes.
    pub(super) fn doc_bar(&self, which: Option<usize>, r: usize, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let gv = self.grid_of(which)?;
        let e = gv.edits.get(&r)?;
        let typing = self.editing.as_ref().is_some_and(|ed| ed.which == which && ed.row == r);
        // Modified only when it differs from the document as loaded (a value put back isn't a change).
        let modified = e.modified();
        let (saving, error) = (e.saving, e.error.clone());
        // Fields added (a table has no column for them yet).
        let added: Vec<String> = match (&e.working, &e.original) {
            (Tree::Object(w), Tree::Object(o)) => w.iter().filter(|(k, _)| !k.is_empty() && !o.iter().any(|(n, _)| n == k)).map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        };
        (modified || typing || error.is_some()).then(|| {
            div()
                .debug_selector(move || format!("db-doc-bar-{r}"))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .bg(theme::soft(if error.is_some() { theme::danger() } else { theme::warning() }))
                .font_family(theme::ui_font())
                .when(!modified && error.is_none(), |d| d.bg(theme::ghost_hover()))
                .child(div().flex_1().min_w_0().text_color(theme::fg()).child(match &error {
                    Some(e) => e.clone(),
                    None if modified && !added.is_empty() => format!("Document modified. New field{}: {}", if added.len() == 1 { "" } else { "s" }, added.join(", ")),
                    None if modified => "Document modified.".to_string(),
                    None => String::new(),
                }))
                .child(button(SharedString::from(format!("db-doc-cancel-{r}")), "Cancel", None, false).on_click(cx.listener(move |v, _, _, cx| v.cancel_doc(which, r, cx))))
                // Nothing changed yet: Update waits (dimmed).
                .child(
                    button(SharedString::from(format!("db-doc-update-{r}")), if saving { "Updating…" } else { "Update" }, None, true)
                        .when(!modified, |b| b.opacity(0.5).cursor_default())
                        .on_click(cx.listener(move |v, _, _, cx| v.update_doc(which, r, cx))),
                )
        })
    }

    // ------------------------------------------------------------ a document as JSON text, cloned, deleted

    pub(super) fn doc_tree(&self, which: Option<usize>, r: usize) -> Option<Tree> {
        self.grid_of(which)?.grid.trees.as_ref()?.get(r).cloned()
    }

    /// The pencil in JSON: the card becomes its document as text, checked as it's typed.
    /// The text is the document as it is on the server (with the changes made so far), in exact
    /// Extended JSON: every type and character kept, so saving it changes only what was typed.
    pub(super) fn start_json_edit(&mut self, which: Option<usize>, r: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let [db, coll] = d.path.as_slice() else { return };
        let (conn, db, coll) = (d.conn.clone(), db.clone(), coll.clone());
        let edit = self.grid_of(which).and_then(|g| g.edits.get(&r)).map(|e| (e.original.clone(), e.all_ops()));
        let Some((original, ops)) = edit.or_else(|| self.doc_tree(which, r).map(|t| (t, Vec::new()))) else { return };
        if let Err(e) = compass::editable(&original) {
            return cx.emit(Request::Error(e));
        }
        let work = engine::run(engine::mongo(conn, move |cl| async move { compass::doc_json(&cl, &db, &coll, &original, &ops).await }));
        cx.spawn_in(window, async move |this, cx| {
            let text = work.await;
            this.update_in(cx, |v, window, cx| match text {
                Ok(text) => v.open_json_editor(which, r, text, window, cx),
                Err(e) => cx.emit(Request::Error(e)),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_json_editor(&mut self, which: Option<usize>, r: usize, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::Full, cx);
            ed.set_text(&text, cx);
            ed.set_language("json", cx);
            ed
        });
        window.focus(&editor.read(cx).focus_target(cx), cx);
        let sub = cx.subscribe(&editor, move |v: &mut DbView, ed, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::Changed) {
                let invalid = compass::parse_document(&ed.read(cx).text()).err();
                if let Some(e) = v.grid_of_mut(which).and_then(|g| g.json_edits.get_mut(&r)) {
                    e.invalid = invalid;
                }
                cx.notify();
            }
        });
        if let Some(gv) = self.grid_of_mut(which) {
            gv.json_edits.insert(r, JsonEdit { editor, initial: text, invalid: None, error: None, saving: false, _sub: sub });
        }
        self.remeasure(which, r, cx);
    }

    pub(super) fn cancel_json_edit(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) {
        if let Some(gv) = self.grid_of_mut(which) {
            gv.json_edits.remove(&r);
        }
        self.remeasure(which, r, cx);
    }

    /// Runs a call on the tab's collection, then reloads the documents (or shows why it failed).
    pub(super) fn doc_call<F, Fut>(&mut self, which: Option<usize>, r: usize, done: &'static str, f: F, cx: &mut Context<Self>)
    where
        F: FnOnce(mongodb::Client, String, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let Body::Data(d) = &self.body else { return };
        let [db, coll] = d.path.as_slice() else { return };
        let (conn, db, coll) = (d.conn.clone(), db.clone(), coll.clone());
        let work = engine::run(engine::mongo_write(conn, move |cl| f(cl, db, coll)));
        cx.spawn(async move |this, cx| {
            let r2 = work.await;
            this.update(cx, |v, cx| {
                match r2 {
                    Ok(()) => {
                        if let Some(gv) = v.grid_of_mut(which) {
                            gv.json_edits.remove(&r);
                        }
                        cx.emit(Request::Message(done.into()));
                        v.load(cx);
                    }
                    Err(e) => {
                        match v.grid_of_mut(which).and_then(|g| g.json_edits.get_mut(&r)) {
                            Some(j) => {
                                j.saving = false;
                                j.error = Some(e);
                            }
                            None => cx.emit(Request::Error(e)),
                        }
                        v.remeasure(which, r, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn save_json_edit(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) {
        // Checked against the document as it was loaded (changes made in other views included in the text).
        let loaded = self.grid_of(which).and_then(|g| g.edits.get(&r)).map(|e| e.original.clone());
        let Some(original) = loaded.or_else(|| self.doc_tree(which, r)) else { return };
        let Some(j) = self.grid_of_mut(which).and_then(|g| g.json_edits.get_mut(&r)) else { return };
        if j.saving || j.invalid.is_some() {
            return;
        }
        j.saving = true;
        let text = j.editor.read(cx).text();
        self.doc_call(which, r, "Document updated", move |cl, db, coll| async move { compass::replace_doc(&cl, &db, &coll, &original, &text).await }, cx);
        cx.notify();
    }

    pub(super) fn clone_doc(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) {
        let Some(original) = self.doc_tree(which, r) else { return };
        self.doc_call(which, r, "Document cloned", move |cl, db, coll| async move { compass::clone_doc(&cl, &db, &coll, &original).await }, cx);
    }

    pub(super) fn ask_delete_doc(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) {
        // The document clicked, kept now: the rows may be read again while the question is open.
        let Some(target) = self.doc_tree(which, r) else { return };
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: "Delete this document?".into(),
            detail: "It's removed from the collection. This can't be undone.".into(),
            buttons: vec!["Delete".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                if let Some(v) = weak.upgrade() {
                    let original = target.clone();
                    v.update(cx, |v, cx| {
                        v.doc_call(which, r, "Document deleted", move |cl, db, coll| async move { compass::delete_doc(&cl, &db, &coll, &original).await }, cx);
                    });
                }
            }),
        }));
    }

    #[cfg(test)]
    pub fn json_editor(&self, row: usize) -> Option<(Entity<Editor>, Option<String>)> {
        self.grid_of(None)?.json_edits.get(&row).map(|j| (j.editor.clone(), j.invalid.clone().or(j.error.clone())))
    }

    /// What's typed in an edit box goes into the document (switching views).
    /// False when it can't be (the edit box stays open, the reason shown in the bar).
    pub(super) fn commit_edit_quietly(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ed) = self.editing.take() else { return true };
        let text = ed.editor.read(cx).text();
        let (which, row) = (ed.which, ed.row);
        let op = if ed.key {
            let new = text.trim().to_string();
            match ed.path.last() {
                Some(Seg::Key(old)) if !new.is_empty() && new != *old => {
                    let mut renamed = ed.path.clone();
                    *renamed.last_mut().unwrap() = Seg::Key(new.clone());
                    Some((compass::Op::Rename(ed.path.clone(), new), renamed))
                }
                _ => None,
            }
        } else {
            let value = if ed.fresh && !ed.ty_chosen { compass::edit_value(&text, None) } else { compass::typed_value(&text, ed.ty) };
            match value {
                Ok(v) => Some((compass::Op::Set(ed.path.clone(), v), ed.path.clone())),
                Err(e) => {
                    if let Some(d) = self.doc_edit(which, row) {
                        d.error = Some(e);
                    }
                    self.editing = Some(ed);
                    self.remeasure(which, row, cx);
                    return false;
                }
            }
        };
        match op {
            Some((op, mark)) => self.edit_op(which, row, op, Some(mark), cx),
            None => true,
        }
    }

    /// Esc: the key or value as it was.
    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(ed) = self.editing.take() {
            self.remeasure(ed.which, ed.row, cx);
        }
    }

    /// The plus on a line: a new field (or array item) right after it, its name asked for.
    pub(super) fn add_after(&mut self, which: Option<usize>, row: usize, path: Vec<Seg>, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        let Some((last, parent)) = path.split_last() else { return };
        let parent = parent.to_vec();
        match last {
            Seg::Idx(i) => {
                let mut at = parent.clone();
                at.push(Seg::Idx(i + 1));
                if self.edit_op(which, row, compass::Op::Insert(parent, i + 1, None, mongodb::bson::Bson::String(String::new())), Some(at.clone()), cx) {
                    self.start_edit(which, row, at, false, true, window, cx);
                }
            }
            Seg::Key(k) => {
                let Some(e) = self.doc_edit(which, row) else { return };
                let mut t = Some(&e.working);
                for s in &parent {
                    t = match (t, s) {
                        (Some(Tree::Object(f)), Seg::Key(k)) => f.iter().find(|(n, _)| n == k).map(|(_, v)| v),
                        (Some(Tree::Array(a)), Seg::Idx(i)) => a.get(*i),
                        _ => None,
                    };
                }
                let Some(Tree::Object(fields)) = t else { return };
                if fields.iter().any(|(n, _)| n.is_empty()) {
                    return; // one unnamed field at a time
                }
                let ix = fields.iter().position(|(n, _)| n == k).map_or(fields.len(), |i| i + 1);
                let mut at = parent.clone();
                at.push(Seg::Key(String::new()));
                if self.edit_op(which, row, compass::Op::Insert(parent, ix, Some(String::new()), mongodb::bson::Bson::String(String::new())), Some(at.clone()), cx) {
                    self.start_edit(which, row, at, true, true, window, cx);
                }
            }
        }
    }

    pub(super) fn cancel_doc(&mut self, which: Option<usize>, row: usize, cx: &mut Context<Self>) {
        if self.editing.as_ref().is_some_and(|e| e.which == which && e.row == row) {
            self.editing = None;
        }
        if let Some(gv) = self.grid_of_mut(which) {
            gv.edits.remove(&row);
        }
        self.remeasure(which, row, cx);
    }

    /// Update: saves the card's changes (the document is checked unchanged meanwhile), then shows it as saved.
    pub(super) fn update_doc(&mut self, which: Option<usize>, row: usize, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let [db, coll] = d.path.as_slice() else { return };
        let (conn, db, coll) = (d.conn.clone(), db.clone(), coll.clone());
        // What's still in an edit box is part of it.
        if self.editing.as_ref().is_some_and(|e| e.which == which && e.row == row) && !self.commit_edit_quietly(cx) {
            return; // what's typed isn't a value of its type: said in the bar
        }
        let Some(e) = self.doc_edit(which, row) else { return };
        if e.saving || !e.modified() {
            return;
        }
        e.saving = true;
        let (original, ops) = (e.original.clone(), e.all_ops());
        let work = engine::run(engine::mongo_write(conn, move |cl| async move { compass::update_doc(&cl, &db, &coll, &original, &ops).await }));
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                match r {
                    Ok(()) => {
                        if let Some(gv) = v.grid_of_mut(which) {
                            gv.edits.remove(&row);
                        }
                        cx.emit(Request::Message("Document updated".into()));
                        v.load(cx);
                    }
                    Err(err) => {
                        if let Some(e) = v.doc_edit(which, row) {
                            e.saving = false;
                            e.error = Some(err);
                        }
                    }
                }
                v.remeasure(which, row, cx);
            })
            .ok();
        })
        .detach();
        self.remeasure(which, row, cx);
    }

    /// How far the table is scrolled sideways (tests).
    #[cfg(test)]
    pub fn table_scroll_x(&self) -> f32 {
        self.grid_of(None).map(|g| -g.hscroll.offset().x / gpui::px(1.)).unwrap_or(0.)
    }

    #[cfg(test)]
    pub fn set_table_scroll_x(&self, x: f32) {
        if let Some(g) = self.grid_of(None) {
            g.hscroll.set_offset(gpui::point(gpui::px(-x), gpui::px(0.)));
        }
    }

    #[cfg(test)]
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    #[cfg(test)]
    pub fn choose_type(&mut self, ty: &'static str) {
        if let Some(ed) = self.editing.as_mut() {
            ed.ty = ty;
            ed.ty_chosen = true;
        }
    }

    #[cfg(test)]
    pub fn col_width(&self, i: usize) -> f32 {
        self.grid_of(None).map(|g| g.widths[i]).unwrap_or(0.)
    }

    #[cfg(test)]
    pub fn scroll_docs_to(&self, item: usize) {
        if let Some(g) = self.grid_of(None) {
            g.list.scroll_to(gpui::ListOffset { item_ix: item, offset_in_item: px(0.) });
        }
    }

    #[cfg(test)]
    pub fn added_fields(&self, row: usize) -> Vec<String> {
        let Some(e) = self.grid_of(None).and_then(|g| g.edits.get(&row)) else { return Vec::new() };
        match (&e.working, &e.original) {
            (Tree::Object(w), Tree::Object(o)) => w.iter().filter(|(k, _)| !o.iter().any(|(n, _)| n == k)).map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn query_status(&self) -> (bool, Option<String>) {
        match &self.body {
            Body::Data(d) => (d.running.is_some(), d.query_error.clone()),
            _ => (false, None),
        }
    }

    #[cfg(test)]
    pub fn bar_sort(&self, cx: &App) -> String {
        match &self.body {
            Body::Data(d) => d.compass.as_ref().map(|c| c.sort_text(cx)).unwrap_or_default(),
            _ => String::new(),
        }
    }

    #[cfg(test)]
    pub fn sort_for_test(&mut self, col: &str, desc: bool, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            d.spec.sort = Some((col.to_string(), desc));
        }
        self.load(cx);
    }

    #[cfg(test)]
    pub fn run_shell_for_test(&mut self, cx: &mut Context<Self>) {
        self.run_query_checked(false, false, cx);
    }

    #[cfg(test)]
    pub fn card_modified(&self, row: usize) -> bool {
        self.grid_of(None).and_then(|g| g.edits.get(&row)).is_some_and(|e| e.modified())
    }

    #[cfg(test)]
    pub fn card_error(&self, row: usize) -> Option<String> {
        self.grid_of(None)?.edits.get(&row)?.error.clone()
    }

    #[cfg(test)]
    pub fn editor_in_card(&self) -> Option<Entity<Editor>> {
        self.editing.as_ref().map(|e| e.editor.clone())
    }

    /// Folds or unfolds a nested value of a document.
    pub(super) fn toggle_fold(&mut self, which: Option<usize>, row: usize, path: String, cx: &mut Context<Self>) {
        let Some(gv) = self.grid_of_mut(which) else { return };
        if !gv.unfolded.remove(&path) {
            gv.unfolded.insert(path);
        }
        gv.list.splice(row..row + 1, 1);
        cx.notify();
    }

    /// A MongoDB document as a card: its fields one per line (List), or as JSON.
    pub(super) fn render_card(&mut self, which: Option<usize>, r: usize, json: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(gv) = self.grid_of(which) else { return div().into_any_element() };
        let edit = gv.edits.get(&r).map(|e| (e.working.clone(), !e.ops.is_empty() || !e.removed.is_empty(), e.saving, e.error.clone()));
        let Some(t) = edit.as_ref().map(|e| e.0.clone()).or_else(|| gv.grid.trees.as_ref().and_then(|t| t.get(r)).cloned()) else { return div().into_any_element() };
        let copy = t.text(if json { TextStyle::Json } else { TextStyle::Shell });
        let lines = self.tree_lines(which, r, &t, json, cx);
        let bar = self.doc_bar(which, r, cx).map(|b| b.mt(px(8.)).mx(px(-12.)).mb(px(-8.)));
        let mark = edit.as_ref().filter(|e| e.1 || e.3.is_some()).map(|e| if e.3.is_some() { theme::danger() } else { theme::warning() });
        let editable = which.is_none() && matches!(&self.body, Body::Data(d) if d.compass.is_some());
        // JSON typed whole: the text, why it isn't a document yet, Cancel and Update.
        let json_edit = gv.json_edits.get(&r).map(|j| (j.editor.clone(), j.invalid.clone(), j.error.clone(), j.saving));
        if let Some((editor, invalid, error, saving)) = json_edit {
            let lines = editor.read(cx).text().lines().count().max(3);
            let problem = invalid.clone().or(error);
            return div()
                .pb(px(8.))
                .pr(px(4.))
                .child(
                    div()
                        .debug_selector(move || format!("db-json-edit-{r}"))
                        .flex()
                        .flex_col()
                        .rounded(theme::r_md())
                        .border_1()
                        .border_color(if invalid.is_some() { theme::danger() } else { theme::focus_border() })
                        .bg(theme::bg_input())
                        .overflow_hidden()
                        .child(div().h(px((lines as f32 * 19. + 16.).min(560.))).child(editor))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(12.))
                                .py(px(6.))
                                .bg(theme::soft(if problem.is_some() { theme::danger() } else { theme::warning() }))
                                .child(div().debug_selector(move || format!("db-json-status-{r}")).flex_1().min_w_0().text_color(theme::fg()).child(problem.unwrap_or_else(|| "Document modified.".into())))
                                .child(button(SharedString::from(format!("db-json-cancel-{r}")), "Cancel", None, false).on_click(cx.listener(move |v, _, _, cx| v.cancel_json_edit(which, r, cx))))
                                .child(
                                    button(SharedString::from(format!("db-json-update-{r}")), if saving { "Updating…" } else { "Update" }, None, true)
                                        .when(invalid.is_some(), |b| b.opacity(0.5))
                                        .on_click(cx.listener(move |v, _, _, cx| v.save_json_edit(which, r, cx))),
                                ),
                        ),
                )
                .into_any_element();
        }
        let tool = |id: &'static str, icon: &'static str, tip: &'static str| {
            ui::icon_button((id, r), icon).debug_selector(move || format!("{id}-{r}")).tooltip(ui::tooltip(tip))
        };
        let tools = div()
            .absolute()
            .top(px(6.))
            .right(px(8.))
            .flex()
            .gap(px(2.))
            .rounded(theme::r_sm())
            .bg(theme::bg_card())
            .invisible()
            .group_hover("db-card", |s| s.visible())
            .when(editable && json, |d| d.child(tool("db-doc-edit", "pencil", "Edit as JSON").on_click(cx.listener(move |v, _, window, cx| v.start_json_edit(which, r, window, cx)))))
            .child(tool("db-card-copy", "copy", "Copy").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
            .when(editable, |d| {
                d.child(tool("db-doc-clone", "files", "Clone: insert a copy").on_click(cx.listener(move |v, _, _, cx| v.clone_doc(which, r, cx))))
                    .child(tool("db-doc-delete", "trash", "Delete").on_click(cx.listener(move |v, _, _, cx| v.ask_delete_doc(which, r, cx))))
            });
        div()
            .pb(px(8.))
            .pr(px(4.))
            .child(
                ui::card()
                    .id(("db-card", r))
                    .debug_selector(move || format!("db-card-{r}"))
                    .group("db-card")
                    .relative()
                    .px(px(12.))
                    .py(px(8.))
                    .font_family(theme::mono_font())
                    .text_size(theme::text_md())
                    .when_some(mark, |d, c| d.child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(c)))
                    .children(lines)
                    .children(bar)
                    .child(tools),
            )
            .into_any_element()
    }

    /// A document's fields as lines: `key: value`, nested objects and arrays folded until
    /// clicked (List), or as JSON with its brackets. A collection's List can be edited in place:
    /// double-click a key or value, the trash and plus on a line remove it or add one after it.
    pub(super) fn tree_lines(&self, which: Option<usize>, row: usize, t: &Tree, json: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(gv) = self.grid_of(which) else { return Vec::new() };
        // Edited in the List view only: JSON and a table's opened row are to look at (and select).
        let editable = !json && which.is_none() && self.doc_mode(gv) == DocMode::List && matches!(&self.body, Body::Data(d) if d.compass.is_some());
        let changed = gv.edits.get(&row).map(|e| e.changed.clone()).unwrap_or_default();
        let removed = gv.edits.get(&row).map(|e| e.removed.clone()).unwrap_or_default();
        let editing = self.editing.as_ref().filter(|e| e.which == which && e.row == row).map(|e| (e.path.clone(), e.key, e.editor.clone()));
        let mut out = Vec::new();
        let mut n = 0usize;
        struct W<'a> {
            which: Option<usize>,
            row: usize,
            json: bool,
            style: TextStyle,
            unfolded: &'a HashSet<String>,
            editable: bool,
            changed: &'a HashSet<Vec<Seg>>,
            removed: &'a [Vec<Seg>],
            editing: Option<(Vec<Seg>, bool, Entity<Editor>)>,
        }
        fn walk(v: &DbView, w: &W, entries: Vec<(String, &Tree)>, path: &str, segs: &[Seg], depth: usize, out: &mut Vec<gpui::AnyElement>, n: &mut usize, cx: &mut Context<DbView>) {
            let (which, row, json, style) = (w.which, w.row, w.json, w.style);
            let count = entries.len();
            for (i, (key, val)) in entries.into_iter().enumerate() {
                let p = format!("{path}/{key}");
                let seg = match key.strip_prefix(['\u{0}', '\u{1}']) {
                    Some(ix) => Seg::Idx(ix.parse().unwrap_or(0)),
                    None => Seg::Key(key.clone()),
                };
                let here: Vec<Seg> = segs.iter().cloned().chain(std::iter::once(seg.clone())).collect();
                let container = matches!(val, Tree::Array(a) if !a.is_empty()) || matches!(val, Tree::Object(f) if !f.is_empty());
                let open = container && w.unfolded.contains(&format!("{row}{p}"));
                let comma = if json && i + 1 < count { "," } else { "" };
                let key_text = match key.strip_prefix('\u{1}') {
                    // An array item's index (List): as is.
                    Some(i) => i.to_string(),
                    None if key.starts_with('\u{0}') => String::new(),
                    None => Tree::key(&key, if json { TextStyle::Json } else { TextStyle::Shell }),
                };
                let (summary, color) = match val {
                    Tree::Array(a) if container && !open => (if json { format!("[…{}]{comma}", a.len()) } else { format!("Array ({})", a.len()) }, theme::fg_dim()),
                    Tree::Object(f) if container && !open => (if json { format!("{{…}}{comma}") } else { format!("Object ({} field{})", f.len(), if f.len() == 1 { "" } else { "s" }) }, theme::fg_dim()),
                    Tree::Array(_) if open => (if json { "[".into() } else { String::new() }, theme::fg_dim()),
                    Tree::Object(_) if open => (if json { "{".into() } else { String::new() }, theme::fg_dim()),
                    other => (format!("{}{comma}", other.short(style)), tree_color(other)),
                };
                let fold = format!("{row}{p}");
                *n += 1;
                let id = *n;
                let top_id = depth == 0 && key == "_id";
                // Removed (or inside a removed field): shown struck out until Update or Cancel.
                let gone_here = w.removed.contains(&here);
                let gone = w.removed.iter().any(|r| here.starts_with(r));
                let edit_key = w.editing.as_ref().filter(|(ep, k, _)| *ep == here && *k).map(|(_, _, e)| e.clone());
                let edit_value = w.editing.as_ref().filter(|(ep, k, _)| *ep == here && !*k).map(|(_, _, e)| e.clone());
                // The box as wide as the name in it (the whole name shows), as tall as the text needs.
                let field_box = |e: Entity<Editor>, wide: bool, cx: &mut Context<DbView>| {
                    let chars = e.read(cx).text().chars().count().max(8) as f32;
                    ui::field(e, true).when(wide, |d| d.flex_1()).when(!wide, |d| d.w(px(chars * 7.8 + 24.)).flex_none()).h(theme::row_h()).px(px(4.))
                };
                let editing_here = w.editing.as_ref().is_some_and(|(ep, _, _)| *ep == here);
                let key_el = match (edit_key, key_text.is_empty()) {
                    (Some(e), _) => Some(div().flex().items_center().gap(px(4.)).mr(px(6.)).child(field_box(e, false, cx)).child(":").into_any_element()),
                    (None, false) => {
                        let piece = v.sel.text_piece(((row * 100_000 + id) as u64, 0), format!("{key_text}: "), theme::fg_dim(), true);
                        let renamable = w.editable && matches!(seg, Seg::Key(_)) && !top_id && !gone;
                        let path_k = here.clone();
                        let refold = container.then(|| fold.clone());
                        Some(
                            div()
                                .id(("db-key", id))
                                .debug_selector(move || format!("db-key-{row}-{id}"))
                                .flex_none()
                                .when(renamable, |d| {
                                    d.on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                                        if ev.click_count() == 2 {
                                            cx.stop_propagation();
                                            // The first click of the two folded or unfolded it: put it back.
                                            if let Some(f) = &refold {
                                                v.toggle_fold(which, row, f.clone(), cx);
                                            }
                                            v.edit_anchor = None;
                                            v.start_edit(which, row, path_k.clone(), true, false, window, cx);
                                        }
                                    }))
                                })
                                .child(piece)
                                .into_any_element(),
                        )
                    }
                    (None, true) => None,
                };
                let value_el = match edit_value {
                    Some(e) => div().flex_1().flex().items_center().gap(px(6.)).child(field_box(e, true, cx)).child(v.type_picker(cx)).into_any_element(),
                    None => {
                        let path_v = here.clone();
                        let editable_value = w.editable && !container && !top_id && !gone;
                        one_line(("db-tree-value", id), div().child(v.sel.text_piece(((row * 100_000 + id) as u64, 1), summary, color, false)))
                            .debug_selector(move || format!("db-value-{row}-{id}"))
                            .when(editable_value, |d| {
                                d.on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                                    if ev.click_count() == 2 {
                                        cx.stop_propagation();
                                        v.edit_anchor = None;
                                        v.start_edit(which, row, path_v.clone(), false, false, window, cx);
                                    }
                                }))
                            })
                            .into_any_element()
                    }
                };
                let gutter = w.editable.then(|| {
                    let (path_del, path_add, path_back) = (here.clone(), here.clone(), here.clone());
                    // A removed field: its undo, always shown (nothing else to do on it).
                    if gone {
                        return div().w(px(40.)).flex_none().flex().items_center().when(gone_here, |d| {
                            d.child(
                                div()
                                    .id(("db-line-undo", id))
                                    .debug_selector(move || format!("db-undo-{row}-{id}"))
                                    .p(px(2.))
                                    .rounded(theme::r_sm())
                                    .hover(|s| s.bg(theme::ghost_hover()))
                                    .tooltip(ui::tooltip("Keep this field"))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        cx.stop_propagation();
                                        v.unremove(which, row, path_back.clone(), cx);
                                    }))
                                    .child(ui::small_icon("discard", theme::danger())),
                            )
                        });
                    }
                    div()
                        .w(px(40.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .invisible()
                        .group_hover("db-line", |s| s.visible())
                        .when(!top_id, |d| {
                            d.child(
                                div()
                                    .id(("db-line-remove", id))
                                    .debug_selector(move || format!("db-remove-{row}-{id}"))
                                    .p(px(2.))
                                    .rounded(theme::r_sm())
                                    .hover(|s| s.bg(theme::ghost_hover()))
                                    .tooltip(ui::tooltip("Remove"))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        cx.stop_propagation();
                                        v.mark_removed(which, row, path_del.clone(), cx);
                                    }))
                                    .child(ui::small_icon("trash", theme::fg_dim())),
                            )
                        })
                        .child(
                            div()
                                .id(("db-line-add", id))
                                .debug_selector(move || format!("db-add-{row}-{id}"))
                                .p(px(2.))
                                .rounded(theme::r_sm())
                                .hover(|s| s.bg(theme::ghost_hover()))
                                .tooltip(ui::tooltip("Add a field after this one"))
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    cx.stop_propagation();
                                    v.edit_anchor = None;
                                    v.add_after(which, row, path_add.clone(), window, cx);
                                }))
                                .child(ui::small_icon("plus", theme::fg_dim())),
                        )
                });
                out.push(
                    div()
                        .id(("db-tree-line", id))
                        .group("db-line")
                        .flex()
                        .items_center()
                        .h(px(if editing_here { 28. } else { 21. }))
                        .whitespace_nowrap()
                        // Changed, or being changed: highlighted; removed: red and struck out.
                        .when(w.changed.contains(&here) || editing_here, |d| d.bg(theme::soft(theme::warning())))
                        .when(gone, |d| d.bg(theme::soft(theme::danger())).line_through().debug_selector(move || format!("db-removed-{row}-{id}")))
                        .children(gutter)
                        .child(div().w(px(depth as f32 * 18.)).flex_none())
                        // One click opens or closes; a second and third select a word, the line.
                        .when(container, |d| {
                            d.on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                                if ev.click_count() == 1 {
                                    v.toggle_fold(which, row, fold.clone(), cx)
                                }
                            }))
                        })
                        .child(div().w(px(14.)).flex_none().text_color(theme::fg_muted()).child(if container { if open { "▾" } else { "▸" } } else { "" }))
                        .children(key_el)
                        .child(value_el)
                        .into_any_element(),
                );
                if open {
                    let children: Vec<(String, &Tree)> = match val {
                        // Array items by index (no key shown in JSON).
                        Tree::Array(a) => a.iter().enumerate().map(|(i, x)| (if json { format!("\u{0}{i}") } else { format!("\u{1}{i}") }, x)).collect(),
                        Tree::Object(f) => f.iter().map(|(k, x)| (k.clone(), x)).collect(),
                        _ => Vec::new(),
                    };
                    walk(v, w, children, &p, &here, depth + 1, out, n, cx);
                    if json {
                        *n += 1;
                        let close = format!("{}{comma}", if matches!(val, Tree::Array(_)) { "]" } else { "}" });
                        out.push(div().h(px(21.)).flex().items_center().pl(px(depth as f32 * 18. + 14.)).child(v.sel.text_piece(((row * 100_000 + *n) as u64, 0), close, theme::fg_dim(), false)).into_any_element());
                    }
                }
            }
        }
        let Tree::Object(fields) = t else { return out };
        let unfolded = gv.unfolded.clone();
        let w = W { which, row, json, style: if json { TextStyle::Json } else { TextStyle::Shell }, unfolded: &unfolded, editable, changed: &changed, removed: &removed, editing };
        if json {
            out.push(div().h(px(21.)).flex().items_center().child(self.sel.text_piece(((row * 100_000) as u64, 0), "{", theme::fg_dim(), false)).into_any_element());
        }
        walk(self, &w, fields.iter().map(|(k, v)| (k.clone(), v)).collect(), "", &[], if json { 1 } else { 0 }, &mut out, &mut n, cx);
        if json {
            out.push(div().h(px(21.)).flex().items_center().child(self.sel.text_piece(((row * 100_000 + 99_999) as u64, 0), "}", theme::fg_dim(), false)).into_any_element());
        }
        out
    }
}

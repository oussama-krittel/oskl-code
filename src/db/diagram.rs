//! A schema's tables as boxes joined by their foreign keys: what the diagram shows, and where each
//! box goes (a simple layered layout: a table sits to the right of the tables it points to).

use super::sql::Structure;
use super::{Conn, NodeKind, engine};
use anyhow::Result;

/// The most tables drawn (a box each; more would be a hairball nobody reads).
pub const MAX_TABLES: usize = 150;
/// The most columns a box lists; the rest are counted.
pub const MAX_ROWS: usize = 14;

pub const BOX_W: f32 = 220.;
pub const HEAD_H: f32 = 28.;
pub const ROW_H: f32 = 18.;
const PAD: f32 = 6.;
const GAP_X: f32 = 110.;
const GAP_Y: f32 = 30.;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub ty: String,
    pub key: bool,
    pub fk: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub path: Vec<String>,
    /// The columns shown (key and foreign key columns first when there are too many).
    pub rows: Vec<Row>,
    /// Columns left out.
    pub hidden: usize,
}

/// A foreign key: from a column of one table to a column of another.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub from: usize,
    pub from_row: Option<usize>,
    pub to: usize,
    pub to_row: Option<usize>,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagram {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    /// Tables the schema has beyond `MAX_TABLES`.
    pub left_out: usize,
}

/// Where a box is (in the diagram's own units, from its top left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub boxes: Vec<Placed>,
    pub width: f32,
    pub height: f32,
}

/// The diagram of tables (path and structure each); foreign keys to tables not among them are left out.
pub fn build(tables: Vec<(Vec<String>, Structure)>, left_out: usize) -> Diagram {
    let mut d = Diagram { left_out, ..Default::default() };
    for (path, st) in &tables {
        let fk_cols: Vec<&String> = st.fks.iter().flat_map(|f| &f.columns).collect();
        let mut rows: Vec<Row> = st.columns.iter().map(|c| Row { name: c.name.clone(), ty: c.ty.clone(), key: st.keys.contains(&c.name), fk: fk_cols.contains(&&c.name) }).collect();
        let hidden = rows.len().saturating_sub(MAX_ROWS);
        if hidden > 0 {
            // Keys and foreign keys stay in view.
            rows.sort_by_key(|r| !(r.key || r.fk));
            rows.truncate(MAX_ROWS);
        }
        d.nodes.push(Node { name: path.last().cloned().unwrap_or_default(), path: path.clone(), rows, hidden });
    }
    for (i, (_, st)) in tables.iter().enumerate() {
        for f in &st.fks {
            let Some(to) = d.nodes.iter().position(|n| Some(&n.name) == f.table.last()) else { continue };
            let row_of = |node: usize, col: Option<&String>| col.and_then(|c| d.nodes[node].rows.iter().position(|r| r.name == *c));
            let link = Link { from: i, from_row: row_of(i, f.columns.first()), to, to_row: row_of(to, f.ref_columns.first()), name: f.name.clone() };
            d.links.push(link);
        }
    }
    d
}

/// A box's height.
pub fn box_h(n: &Node) -> f32 {
    HEAD_H + n.rows.len() as f32 * ROW_H + PAD + if n.hidden > 0 { ROW_H } else { 0. }
}

/// Where a link's end meets a box: the middle of the column's row (the header when it isn't listed).
pub fn row_y(row: Option<usize>) -> f32 {
    match row {
        Some(r) => HEAD_H + r as f32 * ROW_H + ROW_H / 2.,
        None => HEAD_H / 2.,
    }
}

/// Lays the boxes out: tables that point to none go left, each other table one column right of the
/// farthest table it points to; tables with no links at all are gathered in a grid below.
pub fn layout(d: &Diagram) -> Layout {
    let n = d.nodes.len();
    let linked: Vec<bool> = (0..n).map(|i| d.links.iter().any(|l| l.from != l.to && (l.from == i || l.to == i))).collect();
    // Layers: a table is one past the deepest table it points to (cycles stop after n rounds).
    let mut layer = vec![0usize; n];
    for _ in 0..n {
        let mut changed = false;
        for l in d.links.iter().filter(|l| l.from != l.to) {
            if layer[l.from] <= layer[l.to] && layer[l.to] < n {
                layer[l.from] = layer[l.to] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let depth = (0..n).filter(|i| linked[*i]).map(|i| layer[i]).max().map_or(0, |m| m + 1);
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); depth];
    for i in (0..n).filter(|i| linked[*i]) {
        columns[layer[i]].push(i);
    }
    // A cycle can leave a column empty: the others close up.
    columns.retain(|c| !c.is_empty());
    let depth = columns.len();
    for (c, col) in columns.iter().enumerate() {
        for &i in col {
            layer[i] = c;
        }
    }
    // Order inside a column by the average place of its neighbours in the one before (then after), to cut crossings.
    let mut slot = vec![0f32; n];
    for col in &columns {
        for (k, i) in col.iter().enumerate() {
            slot[*i] = k as f32;
        }
    }
    for pass in 0..4 {
        let order: Vec<usize> = if pass % 2 == 0 { (1..depth).collect() } else { (0..depth.saturating_sub(1)).rev().collect() };
        for c in order {
            let mut keyed: Vec<(f32, usize)> = columns[c]
                .iter()
                .map(|&i| {
                    let near: Vec<f32> = d.links.iter().filter_map(|l| if l.from == i && l.to != i && layer[l.to] != c { Some(slot[l.to]) } else if l.to == i && l.from != i && layer[l.from] != c { Some(slot[l.from]) } else { None }).collect();
                    (if near.is_empty() { slot[i] } else { near.iter().sum::<f32>() / near.len() as f32 }, i)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            columns[c] = keyed.into_iter().map(|(_, i)| i).collect();
            for (k, i) in columns[c].iter().enumerate() {
                slot[*i] = k as f32;
            }
        }
    }
    let mut boxes = vec![Placed { x: 0., y: 0., w: BOX_W, h: 0. }; n];
    let (mut width, mut height) = (0f32, 0f32);
    for (c, col) in columns.iter().enumerate() {
        let mut y = 0.;
        for &i in col {
            let h = box_h(&d.nodes[i]);
            boxes[i] = Placed { x: c as f32 * (BOX_W + GAP_X), y, w: BOX_W, h };
            y += h + GAP_Y;
        }
        width = width.max(c as f32 * (BOX_W + GAP_X) + BOX_W);
        height = height.max(y - GAP_Y);
    }
    // The tables with no links: a grid under the rest.
    let alone: Vec<usize> = (0..n).filter(|i| !linked[*i]).collect();
    if !alone.is_empty() {
        let per_row = if width > 0. { (((width + GAP_X) / (BOX_W + GAP_X)) as usize).max(1) } else { ((alone.len() as f32).sqrt().ceil() as usize).clamp(1, 6) };
        let top = if height > 0. { height + GAP_Y * 2. } else { 0. };
        let mut y = top;
        for chunk in alone.chunks(per_row) {
            let tallest = chunk.iter().map(|i| box_h(&d.nodes[*i])).fold(0., f32::max);
            for (k, &i) in chunk.iter().enumerate() {
                boxes[i] = Placed { x: k as f32 * (BOX_W + GAP_X), y, w: BOX_W, h: box_h(&d.nodes[i]) };
                width = width.max(k as f32 * (BOX_W + GAP_X) + BOX_W);
            }
            y += tallest + GAP_Y;
        }
        height = height.max(y - GAP_Y);
    }
    Layout { boxes, width, height }
}

/// The tables of the schema at `schema` (up to `MAX_TABLES`) with their structures.
pub async fn load(conn: Conn, schema: Vec<String>) -> Result<Diagram> {
    let nodes = engine::children(conn.clone(), schema).await?;
    let all: Vec<_> = nodes.into_iter().filter(|n| n.kind == NodeKind::Table).collect();
    let left_out = all.len().saturating_sub(MAX_TABLES);
    let mut tables = Vec::new();
    for n in all.into_iter().take(MAX_TABLES) {
        // A table that can't be read (dropped meanwhile) is left out, not the whole diagram.
        if let Ok(st) = engine::structure(conn.clone(), n.path.clone()).await {
            tables.push((n.path, st));
        }
    }
    Ok(build(tables, left_out))
}

#[cfg(test)]
mod tests {
    use super::super::sql::{Column, ForeignKey};
    use super::*;

    fn table(name: &str, cols: usize, fks: &[(&str, &str)]) -> (Vec<String>, Structure) {
        let columns = (0..cols).map(|i| Column { name: if i == 0 { "id".into() } else { format!("c{i}") }, ty: "int".into(), ..Default::default() }).collect();
        let fks = fks.iter().map(|(col, to)| ForeignKey { name: format!("fk_{name}_{col}"), columns: vec![col.to_string()], table: vec!["db".into(), "public".into(), to.to_string()], ref_columns: vec!["id".into()] }).collect();
        (vec!["db".into(), "public".into(), name.into()], Structure { columns, keys: vec!["id".into()], fks, ..Default::default() })
    }

    #[test]
    fn a_table_sits_right_of_the_tables_it_points_to() {
        let d = build(vec![table("orders", 4, &[("c1", "users"), ("c2", "shops")]), table("users", 3, &[("c1", "shops")]), table("shops", 2, &[]), table("lines", 3, &[("c1", "orders")]), table("audit", 2, &[])], 0);
        assert_eq!(d.links.len(), 4);
        assert_eq!(d.links[0].from_row, Some(1), "the foreign key's column is its link's end");
        assert_eq!(d.links[0].to_row, Some(0));
        let l = layout(&d);
        let x = |name: &str| l.boxes[d.nodes.iter().position(|n| n.name == name).unwrap()].x;
        assert!(x("shops") < x("users") && x("users") < x("orders") && x("orders") < x("lines"), "{:?}", l.boxes);
        // The table with no links is under the rest, and nothing overlaps.
        assert!(l.boxes[4].y > l.boxes.iter().take(4).map(|b| b.y + b.h).fold(0., f32::max) - 1.);
        for (i, a) in l.boxes.iter().enumerate() {
            for b in l.boxes.iter().skip(i + 1) {
                assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y, "{a:?} overlaps {b:?}");
            }
        }
        assert!(l.width >= BOX_W && l.height > 0.);
    }

    #[test]
    fn cycles_and_self_references_do_not_hang_and_big_tables_are_cut() {
        let d = build(vec![table("a", 2, &[("c1", "b")]), table("b", 2, &[("c1", "a")]), table("tree", 20, &[("c1", "tree"), ("c2", "gone")])], 3);
        assert_eq!(d.links.len(), 3, "the link to a table that isn't drawn is left out");
        let l = layout(&d);
        assert_eq!(l.boxes.len(), 3);
        assert_eq!((d.nodes[2].rows.len(), d.nodes[2].hidden), (MAX_ROWS, 6));
        assert!(d.nodes[2].rows.iter().any(|r| r.name == "c1" && r.fk), "foreign key columns stay listed");
        assert_eq!(box_h(&d.nodes[2]), HEAD_H + MAX_ROWS as f32 * ROW_H + PAD + ROW_H);
        assert_eq!(layout(&Diagram::default()), Layout::default());
    }
}

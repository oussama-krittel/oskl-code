//! EXPLAIN as a tree: the statement that asks for the plan, and the plan it answers with read
//! into nodes. PostgreSQL (`FORMAT JSON`, with ANALYZE too), MySQL (`FORMAT=JSON`; `EXPLAIN
//! ANALYZE`'s text tree from 8.0.18), SQLite (`EXPLAIN QUERY PLAN`) and SQL Server (the estimated
//! plan, XML, asked for with `SET SHOWPLAN_XML`).

use super::{Grid, Kind};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// The kind of step ("Seq Scan", "Hash Join", "SEARCH").
    pub label: String,
    /// What it works on: the table, the index.
    pub detail: String,
    /// Conditions and buffers, shown small under the step.
    pub cond: String,
    pub rows: Option<f64>,
    pub cost: Option<f64>,
    pub actual_rows: Option<f64>,
    pub loops: Option<f64>,
    /// Time in the step and below it, over all its loops (ANALYZE).
    pub ms: Option<f64>,
    /// Time in the step itself (set by `Plan::finish`).
    pub self_ms: Option<f64>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub roots: Vec<Node>,
    pub analyze: bool,
    /// Planning and execution time, as the server says them.
    pub notes: Vec<String>,
    pub total_ms: f64,
}

impl Plan {
    /// Every node with its depth, top down.
    pub fn flat(&self) -> Vec<(usize, &Node)> {
        fn walk<'a>(n: &'a Node, depth: usize, out: &mut Vec<(usize, &'a Node)>) {
            out.push((depth, n));
            n.children.iter().for_each(|c| walk(c, depth + 1, out));
        }
        let mut out = Vec::new();
        self.roots.iter().for_each(|n| walk(n, 0, &mut out));
        out
    }

    /// The position (in `flat`) of the node that spent the most time itself.
    pub fn slowest(&self) -> Option<usize> {
        let flat = self.flat();
        let best = flat.iter().enumerate().filter_map(|(i, (_, n))| Some((i, n.self_ms?))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (best.1 > 0.).then_some(best.0)
    }

    /// Works out each node's own time (its time less its children's) and the total.
    fn finish(mut self) -> Plan {
        fn own(n: &mut Node) {
            n.children.iter_mut().for_each(own);
            n.self_ms = n.ms.map(|ms| (ms - n.children.iter().filter_map(|c| c.ms).sum::<f64>()).max(0.));
        }
        self.roots.iter_mut().for_each(own);
        self.total_ms = self.roots.iter().filter_map(|n| n.ms).sum();
        self
    }
}

/// Whether Explain works on this engine, and whether it can also run the query (Analyze).
pub fn supported(kind: Kind) -> bool {
    matches!(kind, Kind::Postgres | Kind::MySql | Kind::Sqlite | Kind::SqlServer)
}

pub fn can_analyze(kind: Kind) -> bool {
    matches!(kind, Kind::Postgres | Kind::MySql)
}

const SHOWPLAN_ON: &str = "SET SHOWPLAN_XML ON;\n";
const SHOWPLAN_OFF: &str = "\n;SET SHOWPLAN_XML OFF;";

/// The statement inside a SQL Server plan request: the driver sends the three parts as batches of
/// their own (SHOWPLAN has to be alone in its batch), and turns SHOWPLAN off again whatever happens.
pub fn showplan_inner(text: &str) -> Option<&str> {
    text.strip_prefix(SHOWPLAN_ON)?.strip_suffix(SHOWPLAN_OFF)
}

/// What the statement is, past its leading comments.
fn first_code(text: &str) -> &str {
    let mut t = text.trim_start();
    loop {
        if let Some(rest) = t.strip_prefix("--") {
            t = rest.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(rest) = t.strip_prefix("/*") {
            t = rest.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            return t;
        }
    }
}

/// Analyze runs the statement for real: only a plain read is let through.
fn plain_select(text: &str) -> bool {
    let words: Vec<String> = first_code(text).split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    matches!(words.first().map(String::as_str), Some("select" | "with" | "values" | "table")) && !words.iter().any(|w| matches!(w.as_str(), "insert" | "update" | "delete" | "merge" | "into" | "truncate" | "drop" | "alter" | "create" | "call" | "copy"))
}

/// The statement that asks for `text`'s plan.
pub fn wrap(kind: Kind, text: &str, analyze: bool) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("Write a query to explain first.".into());
    }
    if analyze {
        if !can_analyze(kind) {
            return Err("Explain Analyze isn't available for this database.".into());
        }
        if !plain_select(text) {
            return Err("Explain Analyze runs the query for real, so it only takes a plain SELECT. Explain alone doesn't run it.".into());
        }
    }
    Ok(match kind {
        Kind::Postgres if analyze => format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {text}"),
        Kind::Postgres => format!("EXPLAIN (FORMAT JSON) {text}"),
        Kind::MySql if analyze => format!("EXPLAIN ANALYZE {text}"),
        Kind::MySql => format!("EXPLAIN FORMAT=JSON {text}"),
        Kind::Sqlite => format!("EXPLAIN QUERY PLAN {text}"),
        Kind::SqlServer => format!("{SHOWPLAN_ON}{text}{SHOWPLAN_OFF}"),
        _ => return Err("Explain isn't available for this database yet.".into()),
    })
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// The plan in the result of the Explain statement.
pub fn parse(kind: Kind, grids: &[Grid], analyze: bool) -> Result<Plan, String> {
    let g = grids.iter().find(|g| !g.columns.is_empty()).ok_or("The server returned no plan.")?;
    let plan = match kind {
        Kind::Sqlite => sqlite_plan(g)?,
        Kind::SqlServer => mssql_plan(&g.rows.iter().filter_map(|r| r.first().cloned().flatten()).collect::<Vec<_>>().join(""))?,
        Kind::MySql if analyze => mysql_tree(&g.rows.iter().filter_map(|r| r.first().cloned().flatten()).collect::<Vec<_>>().join("\n"))?,
        _ => {
            let json: String = g.rows.iter().filter_map(|r| r.first().cloned().flatten()).collect::<Vec<_>>().join("");
            let v: Value = serde_json::from_str(&json).map_err(|e| format!("The plan isn't JSON ({e})."))?;
            if kind == Kind::Postgres { pg_plan(&v)? } else { mysql_plan(&v)? }
        }
    };
    Ok(Plan { analyze, ..plan }.finish())
}

fn pg_plan(v: &Value) -> Result<Plan, String> {
    let top = v.get(0).ok_or("Empty plan.")?;
    let root = top.get("Plan").ok_or("No plan in the answer.")?;
    let notes = ["Planning Time", "Execution Time"].iter().filter_map(|k| Some(format!("{} {:.3} ms", k.replace(" Time", ""), num(top.get(*k))?))).collect();
    Ok(Plan { roots: vec![pg_node(root)], notes, ..Default::default() })
}

fn pg_node(v: &Value) -> Node {
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    let mut detail = Vec::new();
    for (key, word) in [("Relation Name", "on"), ("CTE Name", "on"), ("Function Name", "on")] {
        if let Some(name) = s(key) {
            let alias = s("Alias").filter(|a| *a != name).map(|a| format!(" {a}")).unwrap_or_default();
            detail.push(format!("{word} {}{name}{alias}", s("Schema").filter(|s| *s != "public").map(|s| format!("{s}.")).unwrap_or_default()));
            break;
        }
    }
    if let Some(i) = s("Index Name") {
        detail.push(format!("using {i}"));
    }
    if let Some(k) = text(v.get("Sort Key")).or_else(|| text(v.get("Group Key"))) {
        detail.push(format!("by {k}"));
    }
    if let Some(j) = s("Join Type").filter(|j| *j != "Inner") {
        detail.push(format!("({j})"));
    }
    if let Some(st) = s("Strategy") {
        detail.push(format!("({st})"));
    }
    let mut cond: Vec<String> = ["Index Cond", "Recheck Cond", "Hash Cond", "Merge Cond", "Join Filter", "Filter"].iter().filter_map(|k| Some(format!("{k}: {}", s(k)?))).collect();
    let (hit, read) = (num(v.get("Shared Hit Blocks")), num(v.get("Shared Read Blocks")));
    if hit.is_some() || read.is_some() {
        cond.push(format!("Buffers: {} hit, {} read", hit.unwrap_or(0.), read.unwrap_or(0.)));
    }
    let loops = num(v.get("Actual Loops"));
    Node {
        label: s("Node Type").unwrap_or("?").to_string(),
        detail: detail.join(" "),
        cond: cond.join("   "),
        rows: num(v.get("Plan Rows")),
        cost: num(v.get("Total Cost")),
        actual_rows: num(v.get("Actual Rows")),
        loops,
        ms: num(v.get("Actual Total Time")).map(|t| t * loops.unwrap_or(1.)),
        self_ms: None,
        children: v.get("Plans").and_then(Value::as_array).map(|p| p.iter().map(pg_node).collect()).unwrap_or_default(),
    }
}

fn mysql_plan(v: &Value) -> Result<Plan, String> {
    let block = v.as_object().ok_or("No plan in the answer.")?;
    Ok(Plan { roots: mysql_children(block), ..Default::default() })
}

/// "ordering_operation" as "Ordering operation".
fn pretty(key: &str) -> String {
    let s = key.replace('_', " ");
    let mut cs = s.chars();
    cs.next().map(|c| c.to_uppercase().chain(cs).collect()).unwrap_or_default()
}

/// The nodes for what's nested in a MySQL plan object.
fn mysql_children(o: &Map<String, Value>) -> Vec<Node> {
    let mut out = Vec::new();
    for (k, v) in o {
        match v {
            _ if k == "cost_info" => {}
            Value::Object(inner) if k == "table" => out.push(mysql_table(inner)),
            Value::Object(inner) => {
                let flags: Vec<String> = inner.iter().filter(|(_, v)| v.as_bool() == Some(true)).map(|(k, _)| k.replace('_', " ")).collect();
                let cost = num(inner.get("cost_info").and_then(|c| c.get("query_cost")));
                out.push(Node { label: pretty(k), detail: flags.join(", "), cost, children: mysql_children(inner), ..Default::default() });
            }
            Value::Array(items) if items.iter().any(Value::is_object) => {
                let children = items.iter().filter_map(Value::as_object).flat_map(mysql_children).collect();
                out.push(Node { label: pretty(k), children, ..Default::default() });
            }
            _ => {}
        }
    }
    out
}

fn mysql_table(t: &Map<String, Value>) -> Node {
    let s = |k: &str| t.get(k).and_then(Value::as_str);
    let access = s("access_type").unwrap_or("");
    let label = match access {
        "ALL" => "Full table scan",
        "index" => "Full index scan",
        "range" => "Index range scan",
        "ref" | "ref_or_null" => "Index lookup",
        "eq_ref" => "Unique index lookup",
        "const" | "system" => "Constant row",
        "fulltext" => "Full-text search",
        other => other,
    };
    let key = s("key").map(|k| format!(" using {k}")).unwrap_or_default();
    Node {
        label: label.to_string(),
        detail: format!("on {}{key}", s("table_name").unwrap_or("?")),
        cond: s("attached_condition").map(|c| format!("Filter: {c}")).unwrap_or_default(),
        rows: num(t.get("rows_produced_per_join")).or_else(|| num(t.get("rows_examined_per_scan"))),
        cost: num(t.get("cost_info").and_then(|c| c.get("prefix_cost"))),
        children: mysql_children(t),
        ..Default::default()
    }
}

/// MySQL's `EXPLAIN ANALYZE` text, four spaces a level:
/// `-> Table scan on t  (cost=1.10 rows=10) (actual time=0.03..0.04 rows=10 loops=1)`.
fn mysql_tree(text: &str) -> Result<Plan, String> {
    /// The number after `key=` inside the parentheses that start with `group`.
    fn after(line: &str, group: &str, key: &str) -> Option<f64> {
        let inside = &line[line.find(&format!("({group}"))?..];
        let rest = &inside[inside.find(&format!("{key}="))? + key.len() + 1..];
        rest.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e')).next()?.parse().ok()
    }
    /// What comes after the last `..` of `actual time=a..b`: the time of one loop.
    fn per_loop(line: &str) -> Option<f64> {
        let at = line.find("actual time=")? + "actual time=".len();
        line[at..].split_once("..")?.1.split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?.parse().ok()
    }
    let mut flat: Vec<(usize, Node)> = Vec::new();
    for line in text.lines().filter(|l| l.trim_start().starts_with("->")) {
        let body = line.trim_start().trim_start_matches("->").trim();
        let depth = (line.len() - line.trim_start().len()) / 4;
        let head = body.find("  (").map_or(body, |i| &body[..i]);
        let cut = [head.find(": ").map(|i| (i, 2)), head.find(" on ").map(|i| (i, 1))].into_iter().flatten().min();
        let (label, detail) = match cut {
            Some((i, skip)) => (head[..i].to_string(), head[i + skip..].trim().to_string()),
            None => (head.to_string(), String::new()),
        };
        let loops = after(body, "actual", "loops");
        flat.push((
            depth,
            Node {
                label,
                detail,
                rows: after(body, "cost", "rows"),
                cost: after(body, "cost", "cost"),
                actual_rows: after(body, "actual", "rows").or(body.contains("(never executed)").then_some(0.)),
                loops: loops.or(body.contains("(never executed)").then_some(0.)),
                ms: per_loop(body).map(|t| t * loops.unwrap_or(1.)).or(body.contains("(never executed)").then_some(0.)),
                ..Default::default()
            },
        ));
    }
    if flat.is_empty() {
        return Err("The plan has no steps (EXPLAIN ANALYZE needs MySQL 8.0.18 or later).".into());
    }
    // A step's children are the deeper ones that follow it, until one as deep as itself.
    fn build(flat: &mut std::iter::Peekable<std::vec::IntoIter<(usize, Node)>>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        while flat.peek().is_some_and(|(d, _)| *d >= depth) {
            let (_, mut n) = flat.next().expect("peeked");
            n.children = build(flat, depth + 1);
            out.push(n);
        }
        out
    }
    let base = flat[0].0;
    Ok(Plan { roots: build(&mut flat.into_iter().peekable(), base), ..Default::default() })
}

/// SQL Server's estimated plan: `<RelOp PhysicalOp=… EstimateRows=… EstimatedTotalSubtreeCost=…>`
/// elements, each holding its operator, which holds the RelOps below it.
fn mssql_plan(xml: &str) -> Result<Plan, String> {
    use crate::office::{attr, local};
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_str(xml);
    let (mut roots, mut open): (Vec<Node>, Vec<Node>) = (Vec::new(), Vec::new());
    // The elements inside the RelOp being read (not those of RelOps below it): where a condition sits.
    let mut path: Vec<Vec<u8>> = Vec::new();
    loop {
        let ev = reader.read_event().map_err(|e| format!("The plan isn't XML ({e})."))?;
        match &ev {
            Event::Start(e) | Event::Empty(e) => {
                let name = local(e.name().as_ref()).to_vec();
                if name == b"RelOp" {
                    let physical = attr(e, b"PhysicalOp").unwrap_or_default();
                    let logical = attr(e, b"LogicalOp").filter(|l| *l != physical).map(|l| format!("({l})")).unwrap_or_default();
                    let f = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<f64>().ok());
                    open.push(Node { label: physical, detail: logical, rows: f(b"EstimateRows"), cost: f(b"EstimatedTotalSubtreeCost"), ..Default::default() });
                    path.clear();
                    if matches!(ev, Event::Empty(_)) {
                        roots.extend(open.pop());
                    }
                } else if let Some(node) = open.last_mut() {
                    match name.as_slice() {
                        // The table and index it works on.
                        b"Object" if !node.detail.contains(" on ") => {
                            let (table, index) = (attr(e, b"Table"), attr(e, b"Index"));
                            let on = format!("on {}{}", table.unwrap_or_default(), index.map(|i| format!(" using {i}")).unwrap_or_default());
                            node.detail = if node.detail.is_empty() { on } else { format!("{on} {}", node.detail) };
                        }
                        b"ScalarOperator" => {
                            if let Some(text) = attr(e, b"ScalarString") {
                                let key = if path.iter().any(|p| p == b"Predicate") { Some("Filter") } else if path.iter().any(|p| p.starts_with(b"SeekPredicate")) { Some("Seek") } else { None };
                                if let Some(key) = key.filter(|k| !node.cond.contains(&format!("{k}: "))) {
                                    node.cond = if node.cond.is_empty() { format!("{key}: {text}") } else { format!("{}   {key}: {text}", node.cond) };
                                }
                            }
                        }
                        _ => {}
                    }
                    if matches!(ev, Event::Start(_)) {
                        path.push(name);
                    }
                }
            }
            Event::End(e) => {
                if local(e.name().as_ref()) == b"RelOp" {
                    if let Some(done) = open.pop() {
                        match open.last_mut() {
                            Some(parent) => parent.children.push(done),
                            None => roots.push(done),
                        }
                    }
                    path.clear();
                } else {
                    path.pop();
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if roots.is_empty() {
        return Err("The server returned no plan steps.".into());
    }
    Ok(Plan { roots, notes: vec!["Estimated plan".into()], ..Default::default() })
}

fn sqlite_plan(g: &Grid) -> Result<Plan, String> {
    let at = |name: &str| g.columns.iter().position(|c| c == name).ok_or_else(|| format!("No {name} column in the plan."));
    let (id, parent, detail) = (at("id")?, at("parent")?, at("detail")?);
    let rows: Vec<(i64, i64, String)> = g
        .rows
        .iter()
        .filter_map(|r| Some((r.get(id)?.as_deref()?.parse().ok()?, r.get(parent)?.as_deref()?.parse().ok()?, r.get(detail)?.clone()?)))
        .collect();
    fn build(rows: &[(i64, i64, String)], of: i64) -> Vec<Node> {
        rows.iter()
            .filter(|(id, parent, _)| *parent == of && *id != of)
            .map(|(id, _, text)| {
                let (label, detail) = match text.split_once(' ') {
                    Some((w @ ("SCAN" | "SEARCH"), rest)) => (w.to_string(), rest.to_string()),
                    _ => (text.clone(), String::new()),
                };
                Node { label, detail, children: build(rows, *id), ..Default::default() }
            })
            .collect()
    }
    Ok(Plan { roots: build(&rows, 0), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_cell(text: &str) -> Vec<Grid> {
        vec![Grid { columns: vec!["QUERY PLAN".into()], rows: vec![vec![Some(text.into())]], ..Default::default() }]
    }

    #[test]
    fn a_postgres_plan_becomes_a_tree_with_each_steps_own_time() {
        let json = r#"[{"Plan":{"Node Type":"Sort","Total Cost":11.0,"Plan Rows":5,"Actual Rows":5,"Actual Loops":1,"Actual Total Time":1.0,"Sort Key":["u.name"],
          "Plans":[{"Node Type":"Nested Loop","Join Type":"Left","Total Cost":9.0,"Plan Rows":5,"Actual Rows":5,"Actual Loops":1,"Actual Total Time":0.4,
            "Plans":[{"Node Type":"Seq Scan","Relation Name":"users","Alias":"u","Total Cost":3,"Plan Rows":100,"Actual Rows":100,"Actual Loops":1,"Actual Total Time":0.1,"Filter":"(age > 3)"},
                     {"Node Type":"Index Scan","Index Name":"orders_user","Relation Name":"orders","Alias":"o","Total Cost":0.3,"Plan Rows":1,"Actual Rows":1,"Actual Loops":100,"Actual Total Time":0.002,"Index Cond":"(user_id = u.id)","Shared Hit Blocks":7}]}]},
          "Planning Time":0.1,"Execution Time":1.2}]"#;
        let plan = parse(Kind::Postgres, &one_cell(json), true).unwrap();
        let flat: Vec<(usize, &str)> = plan.flat().iter().map(|(d, n)| (*d, n.label.as_str())).collect();
        assert_eq!(flat, [(0, "Sort"), (1, "Nested Loop"), (2, "Seq Scan"), (2, "Index Scan")]);
        let nodes: Vec<&Node> = plan.flat().into_iter().map(|(_, n)| n).collect();
        assert_eq!(nodes[0].detail, "by u.name");
        assert_eq!(nodes[2].detail, "on users u");
        assert_eq!(nodes[2].cond, "Filter: (age > 3)");
        assert_eq!(nodes[3].detail, "on orders o using orders_user");
        assert_eq!((nodes[3].loops, nodes[3].actual_rows, nodes[3].rows, nodes[3].cost), (Some(100.), Some(1.), Some(1.), Some(0.3)));
        assert!(nodes[3].cond.ends_with("Buffers: 7 hit, 0 read"), "{}", nodes[3].cond);
        // The sort spent 1.0 - 0.4 ms itself; the nested loop 0.4 - 0.1 - 0.2.
        assert!((plan.total_ms - 1.0).abs() < 1e-9);
        assert!((nodes[0].self_ms.unwrap() - 0.6).abs() < 1e-9 && (nodes[1].self_ms.unwrap() - 0.1).abs() < 1e-9);
        assert_eq!(plan.slowest(), Some(0));
        assert_eq!(plan.notes, ["Planning 0.100 ms", "Execution 1.200 ms"]);
        // Without ANALYZE there are no times, and so no slowest step.
        let bare = parse(Kind::Postgres, &one_cell(r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"t","Total Cost":1.5,"Plan Rows":3}}]"#), false).unwrap();
        assert_eq!((bare.slowest(), bare.roots[0].ms), (None, None));
    }

    #[test]
    fn a_mysql_plan_nests_its_operations() {
        let json = r#"{"query_block":{"select_id":1,"cost_info":{"query_cost":"2.40"},"ordering_operation":{"using_filesort":true,"nested_loop":[
          {"table":{"table_name":"a","access_type":"ALL","rows_produced_per_join":10,"cost_info":{"prefix_cost":"1.00"},"attached_condition":"(a.x > 1)"}},
          {"table":{"table_name":"b","access_type":"ref","key":"b_a","rows_produced_per_join":20,"cost_info":{"prefix_cost":"2.40"}}}]}}}"#;
        let plan = parse(Kind::MySql, &one_cell(json), false).unwrap();
        let flat: Vec<(usize, String, String)> = plan.flat().iter().map(|(d, n)| (*d, n.label.clone(), n.detail.clone())).collect();
        assert_eq!(
            flat,
            [
                (0, "Query block".into(), String::new()),
                (1, "Ordering operation".into(), "using filesort".into()),
                (2, "Nested loop".into(), String::new()),
                (3, "Full table scan".into(), "on a".into()),
                (3, "Index lookup".into(), "on b using b_a".into()),
            ]
        );
        assert_eq!((plan.roots[0].cost, plan.flat()[4].1.rows, plan.flat()[4].1.cost), (Some(2.4), Some(20.), Some(2.4)));
    }

    #[test]
    fn analyze_only_takes_a_plain_select() {
        assert_eq!(wrap(Kind::Postgres, "select 1", false).unwrap(), "EXPLAIN (FORMAT JSON) select 1");
        assert_eq!(wrap(Kind::Postgres, "-- hi\nSELECT * FROM t", true).unwrap(), "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) -- hi\nSELECT * FROM t");
        assert!(wrap(Kind::Postgres, "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x", true).is_err());
        assert!(wrap(Kind::Postgres, "update t set a = 1", true).is_err());
        assert!(wrap(Kind::Postgres, "update t set a = 1", false).is_ok());
        assert_eq!(wrap(Kind::MySql, "select 1", true).unwrap(), "EXPLAIN ANALYZE select 1");
        assert!(wrap(Kind::MySql, "delete from t", true).is_err());
        assert!(wrap(Kind::SqlServer, "select 1", true).is_err(), "SQL Server's plan is the estimate");
        let sent = wrap(Kind::SqlServer, "select 1 -- x", false).unwrap();
        assert_eq!((showplan_inner(&sent), showplan_inner("select 1")), (Some("select 1 -- x"), None));
    }

    #[test]
    fn a_mysql_analyze_tree_is_read_with_times() {
        let text = "-> Sort: a.x  (cost=2.50 rows=10) (actual time=0.300..0.310 rows=10 loops=1)\n    -> Nested loop inner join  (cost=2.10 rows=10) (actual time=0.050..0.200 rows=10 loops=1)\n        -> Table scan on a  (cost=1.10 rows=10) (actual time=0.030..0.040 rows=10 loops=1)\n        -> Index lookup on b using b_a (a_id=a.id)  (cost=0.25 rows=1) (actual time=0.010..0.012 rows=1 loops=10)\n    -> Filter: (never)  (cost=1 rows=1) (never executed)\n";
        let plan = parse(Kind::MySql, &one_cell(text), true).unwrap();
        let flat: Vec<(usize, &str, &str)> = plan.flat().iter().map(|(d, n)| (*d, n.label.as_str(), n.detail.as_str())).collect();
        assert_eq!(flat, [(0, "Sort", "a.x"), (1, "Nested loop inner join", ""), (2, "Table scan", "on a"), (2, "Index lookup", "on b using b_a (a_id=a.id)"), (1, "Filter", "(never)")]);
        let n: Vec<&Node> = plan.flat().into_iter().map(|(_, n)| n).collect();
        assert_eq!((n[3].rows, n[3].cost, n[3].actual_rows, n[3].loops), (Some(1.), Some(0.25), Some(1.), Some(10.)));
        assert!((n[3].ms.unwrap() - 0.12).abs() < 1e-9, "the last loop's time times its loops");
        assert_eq!((n[4].actual_rows, n[4].ms), (Some(0.), Some(0.)));
        assert!(parse(Kind::MySql, &one_cell("not a plan"), true).is_err());
    }

    #[test]
    fn a_sql_server_plan_is_read_from_its_xml() {
        let xml = r#"<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan"><BatchSequence><Batch><Statements><StmtSimple StatementText="select"><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join" EstimateRows="5" EstimatedTotalSubtreeCost="0.0123"><NestedLoops Optimized="false">
            <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="100" EstimatedTotalSubtreeCost="0.0032"><IndexScan Ordered="false">
              <Object Database="[shop]" Schema="[dbo]" Table="[users]" Index="[PK_users]" /><Predicate><ScalarOperator ScalarString="[shop].[dbo].[users].[age]&gt;(3)"><Compare/></ScalarOperator></Predicate></IndexScan></RelOp>
            <RelOp NodeId="2" PhysicalOp="Index Seek" LogicalOp="Index Seek" EstimateRows="1" EstimatedTotalSubtreeCost="0.003"><IndexScan><Object Table="[orders]" Index="[ix_user]"/>
              <SeekPredicates><SeekPredicateNew><SeekKeys><Prefix><RangeColumns/><RangeExpressions><ScalarOperator ScalarString="[users].[id]"/></RangeExpressions></Prefix></SeekKeys></SeekPredicateNew></SeekPredicates></IndexScan></RelOp>
          </NestedLoops></RelOp></QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let plan = parse(Kind::SqlServer, &one_cell(xml), false).unwrap();
        let flat: Vec<(usize, &str, &str, &str)> = plan.flat().iter().map(|(d, n)| (*d, n.label.as_str(), n.detail.as_str(), n.cond.as_str())).collect();
        assert_eq!(
            flat,
            [
                (0, "Nested Loops", "(Inner Join)", ""),
                (1, "Clustered Index Scan", "on [users] using [PK_users]", "Filter: [shop].[dbo].[users].[age]>(3)"),
                (1, "Index Seek", "on [orders] using [ix_user]", "Seek: [users].[id]"),
            ]
        );
        let n: Vec<&Node> = plan.flat().into_iter().map(|(_, n)| n).collect();
        assert_eq!((n[0].rows, n[0].cost, n[1].rows), (Some(5.), Some(0.0123), Some(100.)));
        assert!(parse(Kind::SqlServer, &one_cell("<a/>"), false).is_err());
    }

    #[test]
    fn a_sqlite_plan_is_read_from_a_real_database() {
        let dir = std::env::temp_dir().join(format!("oskl-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn = super::super::Conn::new(Kind::Sqlite);
        conn.database = dir.join("plan.db").to_string_lossy().into_owned();
        let db = super::super::sqlite::open(&conn).unwrap();
        super::super::sqlite::query(&db, "CREATE TABLE a (id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INT); CREATE INDEX b_a ON b(a_id)").unwrap();
        let sql = wrap(Kind::Sqlite, "SELECT a.name FROM a JOIN b ON b.a_id = a.id WHERE a.id > 3 ORDER BY a.name", false).unwrap();
        let grids = super::super::sqlite::query(&db, &sql).unwrap();
        let plan = parse(Kind::Sqlite, &grids, false).unwrap();
        let flat = plan.flat();
        assert!(flat.len() >= 3, "{flat:?}");
        assert!(flat.iter().any(|(_, n)| n.label == "SEARCH" && n.detail.starts_with("a USING")), "{flat:?}");
        assert!(flat.iter().any(|(_, n)| n.label.starts_with("USE TEMP B-TREE")), "{flat:?}");
        assert!(plan.roots.iter().all(|n| n.ms.is_none()));
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }
}

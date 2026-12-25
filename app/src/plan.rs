//! Query plans: EXPLAIN (FORMAT JSON) parsed into a flat list of steps, and the view
//! that draws them as a tree with the costly steps highlighted.

use serde_json::{Map, Value};

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// Steps in depth-first order, parents before their children.
    pub nodes: Vec<Node>,
    /// Run with ANALYZE, so the steps have real rows and times.
    pub analyzed: bool,
    pub planning_ms: Option<f64>,
    pub execution_ms: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub depth: usize,
    /// For each tree level up to this node's, whether a guide line carries on below the
    /// row. The last entry says whether this node has a later sibling.
    pub guides: Vec<bool>,
    pub has_children: bool,
    /// "Hash Left Join", "Index Scan", ...
    pub title: String,
    /// "on orders o", "using orders_pkey on orders", ...
    pub target: String,
    /// The node's conditions ("Filter: (total > 10)").
    pub detail: String,
    /// Every other field, for the tooltip.
    pub props: Vec<(String, String)>,
    /// Rows the planner expected, per loop.
    pub est_rows: f64,
    pub total_cost: f64,
    /// Cost of this step without its children.
    pub self_cost: f64,
    /// Real rows over all loops (ANALYZE only).
    pub rows: Option<f64>,
    pub loops: Option<f64>,
    /// Time in this step and its children, and in this step alone (ANALYZE only).
    pub total_ms: Option<f64>,
    pub self_ms: Option<f64>,
    pub never_executed: bool,
    /// (short label, explanation)
    pub warnings: Vec<(String, String)>,
}

impl Plan {
    /// Parses the single value EXPLAIN (FORMAT JSON) returns.
    pub fn parse(json: &str, analyzed: bool) -> Result<Plan, String> {
        let v: Value = serde_json::from_str(json).map_err(|e| format!("Couldn't read the plan: {e}"))?;
        let top = v.as_array().and_then(|a| a.first()).unwrap_or(&v);
        let root = top.get("Plan").ok_or("The server returned no plan.")?;
        let mut plan = Plan {
            analyzed,
            planning_ms: top.get("Planning Time").and_then(Value::as_f64),
            execution_ms: top.get("Execution Time").and_then(Value::as_f64),
            ..Default::default()
        };
        walk(root, 0, Vec::new(), (false, false), analyzed, &mut plan.nodes);
        Ok(plan)
    }

    /// The time (or cost, without ANALYZE) every share is measured against.
    pub fn total(&self) -> f64 {
        let root = self.nodes.first();
        if self.analyzed {
            self.execution_ms.or(root.and_then(|n| n.total_ms)).unwrap_or(0.0)
        } else {
            root.map(|n| n.total_cost).unwrap_or(0.0)
        }
    }

    /// This step's share of the total, 0..1.
    pub fn share(&self, n: &Node) -> f32 {
        let total = self.total();
        let own = if self.analyzed { n.self_ms.unwrap_or(0.0) } else { n.self_cost };
        if total > 0.0 {
            (own / total).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub fn warning_count(&self) -> usize {
        self.nodes.iter().map(|n| n.warnings.len()).sum()
    }
}

/// Adds `v` and its children to `out`; returns this step's (total time, total cost).
/// `flags`: (under Gather, so loops run side by side; under a Limit that may stop this
/// step before it returns every row).
fn walk(v: &Value, depth: usize, guides: Vec<bool>, flags: (bool, bool), analyzed: bool, out: &mut Vec<Node>) -> (f64, f64) {
    let (parallel, stopped_early) = flags;
    let empty = Map::new();
    let o = v.as_object().unwrap_or(&empty);
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let f = |k: &str| o.get(k).and_then(Value::as_f64);
    let kind = s("Node Type");
    let mut n = Node {
        depth,
        guides,
        title: title(o, &kind),
        target: target(o),
        detail: detail(o),
        props: props(o),
        est_rows: f("Plan Rows").unwrap_or(0.0),
        total_cost: f("Total Cost").unwrap_or(0.0),
        ..Default::default()
    };
    if analyzed {
        let loops = f("Actual Loops").unwrap_or(0.0);
        let per_loop = f("Actual Total Time").unwrap_or(0.0);
        n.loops = Some(loops);
        n.rows = Some(f("Actual Rows").unwrap_or(0.0) * loops);
        n.never_executed = loops == 0.0;
        // under Gather the loops run side by side, so the time per loop is the wall time
        n.total_ms = Some(if parallel { per_loop } else { per_loop * loops });
    }
    let children: Vec<&Value> = o.get("Plans").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    n.has_children = !children.is_empty();
    let child_parallel = parallel || kind.starts_with("Gather");
    // steps that read all their input before returning a row end a Limit's reach
    let strategy = o.get("Strategy").and_then(Value::as_str).unwrap_or("");
    let reads_all = matches!(kind.as_str(), "Sort" | "Incremental Sort" | "Hash" | "Materialize")
        || (kind == "Aggregate" && matches!(strategy, "Hashed" | "Plain"));
    let child_early = kind == "Limit" || (stopped_early && !reads_all);
    let idx = out.len();
    out.push(n);
    let (mut child_ms, mut child_cost) = (0.0, 0.0);
    for (i, c) in children.iter().enumerate() {
        let mut g = out[idx].guides.clone();
        g.push(i + 1 < children.len());
        let (ms, cost) = walk(c, depth + 1, g, (child_parallel, child_early), analyzed, out);
        child_ms += ms;
        child_cost += cost;
    }
    let n = &mut out[idx];
    n.self_cost = (n.total_cost - child_cost).max(0.0);
    if let Some(t) = n.total_ms {
        n.self_ms = Some((t - child_ms).max(0.0));
    }
    n.warnings = warnings(o, n, stopped_early);
    (n.total_ms.unwrap_or(0.0), n.total_cost)
}

/// The step's name as `EXPLAIN` prints it: "Hash Left Join", "HashAggregate", ...
fn title(o: &Map<String, Value>, kind: &str) -> String {
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
    let mut t = match (kind, s("Strategy")) {
        ("Aggregate", "Hashed") => "HashAggregate".to_string(),
        ("Aggregate", "Sorted") => "GroupAggregate".to_string(),
        ("Aggregate", "Mixed") => "MixedAggregate".to_string(),
        ("SetOp", "Hashed") => "HashSetOp".to_string(),
        // the text format's "Delete on t"
        ("ModifyTable", _) if !s("Operation").is_empty() => s("Operation").to_string(),
        _ => kind.to_string(),
    };
    match s("Partial Mode") {
        "Partial" => t = format!("Partial {t}"),
        "Finalize" => t = format!("Finalize {t}"),
        _ => {}
    }
    if o.get("Parallel Aware").and_then(Value::as_bool) == Some(true) {
        t = format!("Parallel {t}");
    }
    let join = s("Join Type");
    if !join.is_empty() && join != "Inner" {
        t = if kind == "Nested Loop" { format!("{t} {join} Join") } else { t.replacen(" Join", &format!(" {join} Join"), 1) };
    }
    if s("Scan Direction") == "Backward" {
        t.push_str(" Backward");
    }
    t
}

fn target(o: &Map<String, Value>) -> String {
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
    let mut parts = Vec::new();
    if !s("Index Name").is_empty() {
        parts.push(format!("using {}", s("Index Name")));
    }
    let rel = [s("Relation Name"), s("CTE Name"), s("Function Name")].into_iter().find(|r| !r.is_empty()).unwrap_or("");
    if !rel.is_empty() {
        let alias = s("Alias");
        parts.push(if alias.is_empty() || alias == rel { format!("on {rel}") } else { format!("on {rel} {alias}") });
    }
    if !s("Subplan Name").is_empty() {
        parts.push(format!("({})", s("Subplan Name")));
    }
    parts.join(" ")
}

const CONDITIONS: &[&str] = &[
    "Index Cond",
    "Hash Cond",
    "Merge Cond",
    "Recheck Cond",
    "Join Filter",
    "Filter",
    "One-Time Filter",
    "Sort Key",
    "Group Key",
    "Presorted Key",
];

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_of).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn detail(o: &Map<String, Value>) -> String {
    CONDITIONS
        .iter()
        .filter_map(|k| o.get(*k).map(|v| format!("{k}: {}", text_of(v))))
        .collect::<Vec<_>>()
        .join("   ")
}

fn props(o: &Map<String, Value>) -> Vec<(String, String)> {
    const SHOWN: &[&str] = &["Plans", "Node Type", "Parallel Aware", "Async Capable", "Parent Relationship"];
    o.iter()
        .filter(|(k, v)| !SHOWN.contains(&k.as_str()) && !v.is_object() && !(v.is_array() && v.as_array().is_some_and(|a| a.iter().any(Value::is_object))))
        .map(|(k, v)| (k.clone(), text_of(v)))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

fn warnings(o: &Map<String, Value>, n: &Node, stopped_early: bool) -> Vec<(String, String)> {
    let f = |k: &str| o.get(k).and_then(Value::as_f64);
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
    let rel = s("Relation Name");
    let mut w = Vec::new();
    if let (Some(rows), Some(loops)) = (n.rows, n.loops) {
        if !n.never_executed {
            let removed = f("Rows Removed by Filter").unwrap_or(0.0) * loops;
            if removed >= 1000.0 && removed >= 9.0 * rows {
                let pct = 100.0 * removed / (removed + rows);
                let why = if s("Node Type").contains("Seq Scan") && !rel.is_empty() {
                    format!(
                        " Postgres read the whole of {rel} to find them. An index on the filtered columns lets it read only the rows it needs."
                    )
                } else {
                    String::new()
                };
                w.push((
                    format!("Discards {pct:.0}%"),
                    format!("{} rows were read and dropped by the filter to keep {}.{why}", compact(removed), compact(rows)),
                ));
            }
            let per_loop = rows / loops.max(1.0);
            let (lo, hi) = (per_loop.min(n.est_rows), per_loop.max(n.est_rows));
            // fewer rows than expected is normal when a Limit stopped the step early
            let early = stopped_early && per_loop < n.est_rows;
            if hi >= 100.0 && hi >= 10.0 * lo.max(1.0) && !early {
                let x = hi / lo.max(1.0);
                let dir = if per_loop > n.est_rows { "low" } else { "high" };
                let fix = if rel.is_empty() { String::new() } else { format!(" Running ANALYZE {rel} refreshes its statistics.") };
                w.push((
                    format!("Estimate {}× too {dir}", compact(x.round())),
                    format!(
                        "The planner expected {} rows and got {}. Plans built on wrong estimates are often slow.{fix}",
                        compact(n.est_rows),
                        compact(per_loop.round())
                    ),
                ));
            }
        }
    }
    if s("Sort Space Type") == "Disk" {
        let kb = f("Sort Space Used").map(|k| format!(" ({} kB)", compact(k))).unwrap_or_default();
        w.push(("Sort on disk".into(), format!("The sort didn't fit in work_mem and used temporary files{kb}.")));
    }
    if f("Hash Batches").unwrap_or(1.0) > 1.0 {
        w.push((
            "Hash on disk".into(),
            format!("The hash table didn't fit in work_mem and was split into {} batches on disk.", compact(f("Hash Batches").unwrap_or(0.0))),
        ));
    }
    w
}

/// 950, 12.3k, 4.5M
pub fn compact(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.1}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", v / 1e3)
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

/// 0.042 ms, 12.3 ms, 1.25 s
pub fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} s", v / 1000.0)
    } else if v >= 100.0 {
        format!("{v:.0} ms")
    } else if v >= 1.0 {
        format!("{v:.1} ms")
    } else {
        format!("{v:.3} ms")
    }
}

/// The SQL to explain from the statements under the cursor: one statement, without an
/// EXPLAIN of its own.
pub fn target_statement(statements: &[String]) -> Result<String, String> {
    let st = match statements {
        [] => return Err("Put the cursor in a statement to explain it.".into()),
        [one] => one,
        many => return Err(format!("Select one statement to explain. The selection has {}.", many.len())),
    };
    let mut rest = skip_comments(st.trim().trim_end_matches(';'));
    // an EXPLAIN typed in the editor: drop it and its options, the button adds its own
    if first_word(rest) == "EXPLAIN" {
        rest = skip_comments(&rest[7..]);
        if rest.starts_with('(') {
            rest = skip_comments(rest.find(')').map(|i| &rest[i + 1..]).unwrap_or(""));
        }
        while matches!(first_word(rest).as_str(), "ANALYZE" | "ANALYSE" | "VERBOSE") {
            let w = first_word(rest).len();
            rest = skip_comments(&rest[w..]);
        }
    }
    const OK: &[&str] = &["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE", "VALUES", "TABLE", "EXECUTE", "CREATE", "DECLARE"];
    if !(rest.starts_with('(') || OK.contains(&first_word(rest).as_str())) {
        return Err("Only SELECT, INSERT, UPDATE, DELETE, MERGE, VALUES, EXECUTE and CREATE TABLE … AS can be explained.".into());
    }
    Ok(rest.to_string())
}

fn first_word(s: &str) -> String {
    s.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase()
}

fn skip_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(r) = s.strip_prefix("--") {
            s = r.find('\n').map(|i| &r[i..]).unwrap_or("");
        } else if let Some(r) = s.strip_prefix("/*") {
            s = r.find("*/").map(|i| &r[i + 2..]).unwrap_or("");
        } else {
            return s;
        }
    }
}

// ---------------------------------------------------------------- view

#[cfg(test)]
mod tests {
    use super::*;

    const ANALYZED: &str = r#"[{"Plan": {"Node Type": "Hash Join", "Join Type": "Left", "Total Cost": 100.0, "Plan Rows": 10,
        "Actual Total Time": 50.0, "Actual Rows": 1000, "Actual Loops": 1, "Hash Cond": "(o.customer_id = c.id)",
        "Plans": [
          {"Node Type": "Seq Scan", "Parent Relationship": "Outer", "Relation Name": "orders", "Alias": "o", "Total Cost": 60.0,
           "Plan Rows": 1000, "Actual Total Time": 30.0, "Actual Rows": 1000, "Actual Loops": 1,
           "Filter": "(total > 10)", "Rows Removed by Filter": 99000},
          {"Node Type": "Hash", "Parent Relationship": "Inner", "Total Cost": 20.0, "Plan Rows": 5, "Actual Total Time": 5.0,
           "Actual Rows": 5, "Actual Loops": 1, "Hash Batches": 1,
           "Plans": [{"Node Type": "Index Scan", "Index Name": "customers_pkey", "Relation Name": "customers", "Alias": "customers",
             "Total Cost": 15.0, "Plan Rows": 5, "Actual Total Time": 0.01, "Actual Rows": 0, "Actual Loops": 0}]}
        ]},
      "Planning Time": 0.5, "Execution Time": 52.0}]"#;

    #[test]
    fn parses_an_analyzed_plan() {
        let p = Plan::parse(ANALYZED, true).unwrap();
        assert_eq!(p.nodes.len(), 4);
        let titles: Vec<_> = p.nodes.iter().map(|n| (n.depth, n.title.as_str(), n.target.as_str())).collect();
        assert_eq!(
            titles,
            [(0, "Hash Left Join", ""), (1, "Seq Scan", "on orders o"), (1, "Hash", ""), (2, "Index Scan", "using customers_pkey on customers")]
        );
        // the join's own time leaves out its children
        assert_eq!(p.nodes[0].self_ms, Some(15.0));
        assert_eq!(p.nodes[2].self_ms, Some(5.0 - 0.0));
        assert_eq!(p.nodes[0].self_cost, 20.0);
        // guides: the scan has a later sibling, the hash doesn't
        assert_eq!(p.nodes[1].guides, [true]);
        assert_eq!(p.nodes[3].guides, [false, false]);
        assert!(p.nodes[3].never_executed);
        assert_eq!(p.execution_ms, Some(52.0));
        assert!((p.share(&p.nodes[1]) - 30.0 / 52.0).abs() < 1e-6);
        // the scan keeps 1% and the join expected 10 rows but got 1000
        let w = |i: usize| p.nodes[i].warnings.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
        assert_eq!(w(1), ["Discards 99%"]);
        assert_eq!(w(0), ["Estimate 100× too low"]);
        assert!(w(2).is_empty() && w(3).is_empty());
        assert!(p.nodes[0].detail.starts_with("Hash Cond: "));
    }

    #[test]
    fn a_limit_explains_fewer_rows_than_expected() {
        let node = |kind: &str, est: u32, rows: u32, plans: &str| {
            format!(r#"{{"Node Type": "{kind}", "Plan Rows": {est}, "Actual Rows": {rows}, "Actual Loops": 1, "Actual Total Time": 1.0, "Plans": [{plans}]}}"#)
        };
        let scan = node("Seq Scan", 5000, 20, "");
        let json = format!(r#"[{{"Plan": {}}}]"#, node("Limit", 20, 20, &node("Sort", 4000, 20, &node("Hash Join", 4000, 40, &node("Hash", 5000, 50, &scan)))));
        let p = Plan::parse(&json, true).unwrap();
        let w: Vec<usize> = p.nodes.iter().map(|n| n.warnings.len()).collect();
        // the sort was cut short by the limit; the sort read the join fully, so its 100× is real
        assert_eq!(w, [0, 0, 1, 1, 1]);
    }

    #[test]
    fn estimates_use_cost_and_have_no_timing_warnings() {
        let p = Plan::parse(ANALYZED.replace("\"Actual", "\"X").as_str(), false).unwrap();
        assert!(p.nodes.iter().all(|n| n.rows.is_none() && n.warnings.is_empty()));
        assert_eq!(p.total(), 100.0);
        assert!((p.share(&p.nodes[1]) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn picks_the_statement_to_explain() {
        let one = |s: &str| target_statement(&[s.to_string()]);
        assert_eq!(one("SELECT 1;").unwrap(), "SELECT 1");
        assert_eq!(one("-- note\nexplain (analyze, buffers) select 1").unwrap(), "select 1");
        assert_eq!(one("EXPLAIN ANALYZE VERBOSE WITH x AS (SELECT 1) SELECT * FROM x").unwrap(), "WITH x AS (SELECT 1) SELECT * FROM x");
        assert_eq!(one("/* a */ (SELECT 1)").unwrap(), "(SELECT 1)");
        assert!(one("VACUUM t").unwrap_err().starts_with("Only SELECT"));
        assert!(target_statement(&[]).is_err());
        assert!(target_statement(&["SELECT 1".into(), "SELECT 2".into()]).unwrap_err().contains("has 2"));
    }
}

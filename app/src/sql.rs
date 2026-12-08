//! SQL text helpers: quoting, statement splitting, filter building and syntax coloring.


pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", ident(schema), ident(name))
}

/// `'"schema"."table"'::regclass`
pub fn regclass(schema: &str, name: &str) -> String {
    format!("{}::regclass", literal(&qualified(schema, name)))
}

/// Byte ranges of each statement in `text` (without the trailing `;`).
/// Understands quotes, quoted identifiers, dollar quoting and comments.
pub fn split_statements(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'\'' | b'"' => {
                i += 1;
                while i < b.len() {
                    if b[i] == c {
                        if i + 1 < b.len() && b[i + 1] == c {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'$' => {
                // dollar quote tag: $tag$ ... $tag$
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                if j < b.len() && b[j] == b'$' && !(j > i + 1 && b[i + 1].is_ascii_digit()) {
                    let tag = &text[i..=j];
                    if let Some(end) = text[j + 1..].find(tag) {
                        i = j + 1 + end + tag.len();
                    } else {
                        i = b.len();
                    }
                } else {
                    i += 1;
                }
            }
            b';' => {
                out.push((start, i));
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push((start, b.len().min(text.len())));
    out.into_iter()
        .filter(|(s, e)| !strip_comments(&text[*s..*e]).trim().is_empty())
        .collect()
}

fn strip_comments(s: &str) -> String {
    s.lines()
        .map(|l| {
            let t = l.trim_start();
            if t.starts_with("--") {
                ""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The statement under the cursor (byte offset), trimmed.
pub fn statement_at(text: &str, cursor: usize) -> Option<String> {
    let stmts = split_statements(text);
    let mut best = None;
    for (s, e) in &stmts {
        if cursor >= *s && cursor <= e + 1 {
            best = Some((*s, *e));
            break;
        }
    }
    if best.is_none() {
        // cursor after the last statement or between: take the closest one before it
        best = stmts.iter().rev().find(|(s, _)| *s <= cursor).copied();
    }
    if best.is_none() {
        best = stmts.first().copied();
    }
    best.map(|(s, e)| text[s..e].trim().to_string())
}

pub fn all_statements(text: &str) -> Vec<String> {
    split_statements(text)
        .into_iter()
        .map(|(s, e)| text[s..e].trim().to_string())
        .collect()
}

// ---------------------------------------------------------------- filters

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    In,
    NotIn,
    IsNull,
    IsNotNull,
    Between,
    NotBetween,
    Like,
    ILike,
    Contains,
    NotContains,
    HasPrefix,
    HasSuffix,
    Raw,
}

impl FilterOp {
    pub const ALL: [FilterOp; 19] = [
        FilterOp::Eq,
        FilterOp::Ne,
        FilterOp::Lt,
        FilterOp::Gt,
        FilterOp::Le,
        FilterOp::Ge,
        FilterOp::In,
        FilterOp::NotIn,
        FilterOp::IsNull,
        FilterOp::IsNotNull,
        FilterOp::Between,
        FilterOp::NotBetween,
        FilterOp::Like,
        FilterOp::ILike,
        FilterOp::Contains,
        FilterOp::NotContains,
        FilterOp::HasPrefix,
        FilterOp::HasSuffix,
        FilterOp::Raw,
    ];
    pub fn label(self) -> &'static str {
        match self {
            FilterOp::Eq => "=",
            FilterOp::Ne => "<>",
            FilterOp::Lt => "<",
            FilterOp::Gt => ">",
            FilterOp::Le => "<=",
            FilterOp::Ge => ">=",
            FilterOp::In => "IN",
            FilterOp::NotIn => "NOT IN",
            FilterOp::IsNull => "IS NULL",
            FilterOp::IsNotNull => "IS NOT NULL",
            FilterOp::Between => "BETWEEN",
            FilterOp::NotBetween => "NOT BETWEEN",
            FilterOp::Like => "LIKE",
            FilterOp::ILike => "ILIKE",
            FilterOp::Contains => "Contains",
            FilterOp::NotContains => "Not contains",
            FilterOp::HasPrefix => "Has prefix",
            FilterOp::HasSuffix => "Has suffix",
            FilterOp::Raw => "Raw SQL",
        }
    }
    pub fn needs_value(self) -> bool {
        !matches!(self, FilterOp::IsNull | FilterOp::IsNotNull)
    }
    pub fn needs_second(self) -> bool {
        matches!(self, FilterOp::Between | FilterOp::NotBetween)
    }
}

#[derive(Clone, Debug)]
pub struct Filter {
    pub enabled: bool,
    /// Empty = any column.
    pub column: String,
    pub op: FilterOp,
    pub value: String,
    pub value2: String,
}

impl Default for Filter {
    fn default() -> Self {
        Filter {
            enabled: true,
            column: String::new(),
            op: FilterOp::Contains,
            value: String::new(),
            value2: String::new(),
        }
    }
}

fn condition(col_sql: &str, f: &Filter) -> String {
    let v = &f.value;
    let text = format!("{col_sql}::text");
    match f.op {
        FilterOp::Eq => format!("{col_sql} = {}", literal(v)),
        FilterOp::Ne => format!("{col_sql} <> {}", literal(v)),
        FilterOp::Lt => format!("{col_sql} < {}", literal(v)),
        FilterOp::Gt => format!("{col_sql} > {}", literal(v)),
        FilterOp::Le => format!("{col_sql} <= {}", literal(v)),
        FilterOp::Ge => format!("{col_sql} >= {}", literal(v)),
        FilterOp::In | FilterOp::NotIn => {
            let list: Vec<String> = v
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(literal)
                .collect();
            let list = if list.is_empty() { "NULL".to_string() } else { list.join(", ") };
            let kw = if f.op == FilterOp::In { "IN" } else { "NOT IN" };
            format!("{col_sql} {kw} ({list})")
        }
        FilterOp::IsNull => format!("{col_sql} IS NULL"),
        FilterOp::IsNotNull => format!("{col_sql} IS NOT NULL"),
        FilterOp::Between => format!("{col_sql} BETWEEN {} AND {}", literal(v), literal(&f.value2)),
        FilterOp::NotBetween => {
            format!("{col_sql} NOT BETWEEN {} AND {}", literal(v), literal(&f.value2))
        }
        FilterOp::Like => format!("{text} LIKE {}", literal(v)),
        FilterOp::ILike => format!("{text} ILIKE {}", literal(v)),
        FilterOp::Contains => format!("{text} ILIKE {}", literal(&format!("%{v}%"))),
        FilterOp::NotContains => format!("{text} NOT ILIKE {}", literal(&format!("%{v}%"))),
        FilterOp::HasPrefix => format!("{text} ILIKE {}", literal(&format!("{v}%"))),
        FilterOp::HasSuffix => format!("{text} ILIKE {}", literal(&format!("%{v}"))),
        FilterOp::Raw => format!("({v})"),
    }
}

/// Builds the WHERE clause body (without `WHERE`) or an empty string.
pub fn build_where(filters: &[Filter], columns: &[String], use_or: bool) -> String {
    let mut parts = Vec::new();
    for f in filters.iter().filter(|f| f.enabled) {
        if f.op.needs_value() && f.value.is_empty() && f.op != FilterOp::Eq {
            continue;
        }
        if f.op == FilterOp::Raw {
            if !f.value.trim().is_empty() {
                parts.push(condition("", f));
            }
            continue;
        }
        if f.column.is_empty() {
            if columns.is_empty() {
                continue;
            }
            let any: Vec<String> = columns
                .iter()
                .map(|c| {
                    // compare as text so every column type accepts the value
                    let mut ff = f.clone();
                    let c_sql = format!("{}::text", ident(c));
                    if matches!(ff.op, FilterOp::Lt | FilterOp::Gt | FilterOp::Le | FilterOp::Ge) {
                        ff.op = FilterOp::Eq;
                    }
                    condition(&c_sql, &ff)
                })
                .collect();
            parts.push(format!("({})", any.join(" OR ")));
        } else {
            parts.push(condition(&ident(&f.column), f));
        }
    }
    parts.join(if use_or { " OR " } else { " AND " })
}

// ---------------------------------------------------------------- syntax coloring

pub const KEYWORDS: &[&str] = &[
    "ADD", "ALL", "ALTER", "ANALYZE", "AND", "ANY", "ARRAY", "AS", "ASC", "BEGIN", "BETWEEN", "BY",
    "CASCADE", "CASE", "CAST", "CHECK", "COLUMN", "COMMIT", "CONSTRAINT", "CREATE", "CROSS",
    "DATABASE", "DEFAULT", "DELETE", "DESC", "DISTINCT", "DO", "DROP", "ELSE", "END", "EXCEPT",
    "EXISTS", "EXPLAIN", "EXTENSION", "FALSE", "FETCH", "FOR", "FOREIGN", "FROM", "FULL",
    "FUNCTION", "GRANT", "GROUP", "HAVING", "IF", "ILIKE", "IN", "INDEX", "INNER", "INSERT",
    "INTERSECT", "INTO", "IS", "JOIN", "KEY", "LANGUAGE", "LATERAL", "LEFT", "LIKE", "LIMIT",
    "MATERIALIZED", "NOT", "NULL", "OFFSET", "ON", "OR", "ORDER", "OUTER", "OVER", "PARTITION",
    "PRIMARY", "REFERENCES", "REPLACE", "RETURNING", "RETURNS", "REVOKE", "RIGHT", "ROLLBACK",
    "SCHEMA", "SELECT", "SEQUENCE", "SET", "SHOW", "TABLE", "THEN", "TO", "TRIGGER", "TRUE",
    "TRUNCATE", "UNION", "UNIQUE", "UPDATE", "USING", "VACUUM", "VALUES", "VIEW", "WHEN", "WHERE",
    "WINDOW", "WITH",
];

pub const FUNCTIONS: &[&str] = &[
    "AVG", "COALESCE", "COUNT", "MAX", "MIN", "NOW", "NULLIF", "SUM", "LOWER", "UPPER", "LENGTH",
    "ROUND", "STRING_AGG", "ARRAY_AGG", "JSON_AGG", "JSONB_AGG", "TO_CHAR", "DATE_TRUNC",
    "EXTRACT", "ROW_NUMBER", "RANK", "SUBSTRING", "TRIM", "CONCAT", "GREATEST", "LEAST",
];

/// What a piece of SQL is, for coloring.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Token {
    Text,
    Keyword,
    Function,
    String,
    Number,
    Comment,
    Ident,
}

/// Splits `src` into colored pieces: byte ranges that together cover all of it.
pub fn tokens(src: &str) -> Vec<(std::ops::Range<usize>, Token)> {
    let mut out: Vec<(std::ops::Range<usize>, Token)> = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let ch = b[i];
        let tok;
        if ch == b'-' && b.get(i + 1) == Some(&b'-') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            tok = Token::Comment;
        } else if ch == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
            tok = Token::Comment;
        } else if ch == b'\'' || ch == b'"' {
            i += 1;
            while i < b.len() && b[i] != ch {
                i += 1;
            }
            i = (i + 1).min(b.len());
            tok = if ch == b'\'' { Token::String } else { Token::Ident };
        } else if ch.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            tok = Token::Number;
        } else if ch.is_ascii_alphabetic() || ch == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = src[start..i].to_ascii_uppercase();
            tok = if KEYWORDS.binary_search(&w.as_str()).is_ok() {
                Token::Keyword
            } else if FUNCTIONS.contains(&w.as_str()) {
                Token::Function
            } else {
                Token::Text
            };
        } else {
            // advance one UTF-8 character
            i += src[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            tok = Token::Text;
        }
        match out.last_mut() {
            Some((r, t)) if *t == tok && r.end == start => r.end = i,
            _ => out.push((start..i, tok)),
        }
    }
    out
}

/// A word the SQL coloring treats as a keyword (case-insensitive).
pub fn is_keyword(w: &str) -> bool {
    KEYWORDS.binary_search(&w.to_ascii_uppercase().as_str()).is_ok()
}

#[cfg(test)]
pub fn keywords_sorted() -> bool {
    KEYWORDS.windows(2).all(|w| w[0] < w[1])
}

/// Quote a value for a CSV file.
pub fn csv_field(v: Option<&str>) -> String {
    match v {
        None => String::new(),
        Some(s) if s.contains([',', '"', '\n', '\r']) => format!("\"{}\"", s.replace('"', "\"\"")),
        Some(s) => s.to_string(),
    }
}

/// A table column as the structure editor sees it. `data_type` and `default` are
/// SQL as written (`varchar(40)`, `now()`); an empty default means none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    pub default: String,
    pub comment: String,
}

/// Types offered in the column editor; any other type can be typed in.
pub const COMMON_TYPES: &[&str] = &[
    "text", "varchar(255)", "integer", "bigint", "smallint", "numeric(12,2)", "boolean", "date", "timestamptz", "timestamp",
    "uuid", "jsonb", "bytea", "double precision", "serial", "bigserial",
];

/// Statements that add `new` to `table` (a qualified name), or change the column
/// `old` into `new`. Empty when nothing changed.
pub fn column_statements(table: &str, old: Option<&ColumnDef>, new: &ColumnDef) -> Result<Vec<String>, String> {
    let name = new.name.trim();
    let ty = new.data_type.trim();
    let default = new.default.trim();
    let comment = new.comment.trim();
    if name.is_empty() {
        return Err("Give the column a name.".into());
    }
    if ty.is_empty() {
        return Err("Give the column a type.".into());
    }
    let col = ident(name);
    let alter = format!("ALTER TABLE {table}");
    let comment_sql = |c: &str| {
        let v = if c.is_empty() { "NULL".to_string() } else { literal(c) };
        format!("COMMENT ON COLUMN {table}.{col} IS {v}")
    };
    let mut st = Vec::new();
    let Some(old) = old else {
        let mut s = format!("{alter} ADD COLUMN {col} {ty}");
        if !default.is_empty() {
            s += &format!(" DEFAULT {default}");
        }
        if new.not_null {
            s += " NOT NULL";
        }
        st.push(s);
        if !comment.is_empty() {
            st.push(comment_sql(comment));
        }
        return Ok(st);
    };
    if old.name != name {
        st.push(format!("{alter} RENAME COLUMN {} TO {col}", ident(&old.name)));
    }
    let type_changed = old.data_type.trim() != ty;
    let default_changed = old.default.trim() != default;
    // The old default may not convert to the new type, so it goes first.
    if type_changed && default_changed && !old.default.trim().is_empty() {
        st.push(format!("{alter} ALTER COLUMN {col} DROP DEFAULT"));
    }
    if type_changed {
        st.push(format!("{alter} ALTER COLUMN {col} TYPE {ty} USING {col}::{ty}"));
    }
    if default_changed {
        if !default.is_empty() {
            st.push(format!("{alter} ALTER COLUMN {col} SET DEFAULT {default}"));
        } else if !type_changed {
            st.push(format!("{alter} ALTER COLUMN {col} DROP DEFAULT"));
        }
    }
    if old.not_null != new.not_null {
        let how = if new.not_null { "SET" } else { "DROP" };
        st.push(format!("{alter} ALTER COLUMN {col} {how} NOT NULL"));
    }
    if old.comment.trim() != comment {
        st.push(comment_sql(comment));
    }
    Ok(st)
}

pub fn drop_column_statement(table: &str, column: &str) -> String {
    format!("ALTER TABLE {table} DROP COLUMN {}", ident(column))
}

/// A new index as the structure editor builds it. An empty name uses `suggested_name`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexDef {
    pub name: String,
    /// In index order.
    pub columns: Vec<String>,
    pub unique: bool,
    /// btree (the default), hash, gin, gist or brin.
    pub method: String,
    /// A partial index's predicate, as SQL.
    pub where_sql: String,
    pub concurrently: bool,
}

pub const INDEX_METHODS: &[&str] = &["btree", "hash", "gin", "gist", "brin"];

impl IndexDef {
    /// `<table>_<col>_<col>_idx`, like PostgreSQL's own names.
    pub fn suggested_name(&self, table: &str) -> String {
        let mut parts = vec![table.to_string()];
        parts.extend(self.columns.iter().cloned());
        parts.push(if self.unique { "key" } else { "idx" }.into());
        parts.join("_")
    }
}

/// `CREATE INDEX` for `def` on `schema.table`. With CONCURRENTLY it must run on its own,
/// outside a transaction.
pub fn create_index_statement(schema: &str, table: &str, def: &IndexDef) -> Result<String, String> {
    if def.columns.is_empty() {
        return Err("Pick at least one column.".into());
    }
    let name = match def.name.trim() {
        "" => def.suggested_name(table),
        n => n.to_string(),
    };
    let mut s = String::from("CREATE ");
    if def.unique {
        s += "UNIQUE ";
    }
    s += "INDEX ";
    if def.concurrently {
        s += "CONCURRENTLY ";
    }
    s += &format!("{} ON {}", ident(&name), qualified(schema, table));
    let method = def.method.trim();
    if !method.is_empty() && method != "btree" {
        s += &format!(" USING {method}");
    }
    s += &format!(" ({})", def.columns.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", "));
    let w = def.where_sql.trim();
    if !w.is_empty() {
        s += &format!(" WHERE {w}");
    }
    Ok(s)
}

pub fn drop_index_statement(schema: &str, index: &str) -> String {
    format!("DROP INDEX {}", qualified(schema, index))
}

#[allow(dead_code)]

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_are_sorted() {
        assert!(keywords_sorted());
    }

    #[test]
    fn splits_statements() {
        let s = "select 1; select ';' ; -- c;\n select $$a;b$$; ";
        let all = all_statements(s);
        assert_eq!(all, vec!["select 1", "select ';'", "-- c;\n select $$a;b$$"]);
        assert_eq!(statement_at(s, 12).unwrap(), "select ';'");
    }

    #[test]
    fn builds_filters() {
        let f = vec![Filter { column: "name".into(), op: FilterOp::Contains, value: "o'k".into(), ..Default::default() }];
        assert_eq!(build_where(&f, &[], false), "\"name\"::text ILIKE '%o''k%'");
    }

    #[test]
    fn builds_column_changes() {
        let t = "\"public\".\"t\"";
        let new = ColumnDef { name: "age".into(), data_type: "integer".into(), not_null: true, default: "0".into(), comment: "years".into() };
        assert_eq!(
            column_statements(t, None, &new).unwrap(),
            vec![
                "ALTER TABLE \"public\".\"t\" ADD COLUMN \"age\" integer DEFAULT 0 NOT NULL",
                "COMMENT ON COLUMN \"public\".\"t\".\"age\" IS 'years'",
            ]
        );
        assert!(column_statements(t, Some(&new), &new).unwrap().is_empty());
        let changed = ColumnDef { name: "years".into(), data_type: "bigint".into(), not_null: false, default: String::new(), comment: String::new() };
        assert_eq!(
            column_statements(t, Some(&new), &changed).unwrap(),
            vec![
                "ALTER TABLE \"public\".\"t\" RENAME COLUMN \"age\" TO \"years\"",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"years\" DROP DEFAULT",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"years\" TYPE bigint USING \"years\"::bigint",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"years\" DROP NOT NULL",
                "COMMENT ON COLUMN \"public\".\"t\".\"years\" IS NULL",
            ]
        );
        assert!(column_statements(t, None, &ColumnDef { name: " ".into(), ..new.clone() }).is_err());
    }

    #[test]
    fn builds_index_statements() {
        let mut d = IndexDef { columns: vec!["email".into(), "name".into()], method: "btree".into(), ..Default::default() };
        assert_eq!(
            create_index_statement("public", "customers", &d).unwrap(),
            "CREATE INDEX \"customers_email_name_idx\" ON \"public\".\"customers\" (\"email\", \"name\")"
        );
        d = IndexDef { name: "active_email".into(), unique: true, method: "hash".into(), where_sql: "deleted_at IS NULL".into(), concurrently: true, ..d };
        assert_eq!(
            create_index_statement("public", "customers", &d).unwrap(),
            "CREATE UNIQUE INDEX CONCURRENTLY \"active_email\" ON \"public\".\"customers\" USING hash (\"email\", \"name\") WHERE deleted_at IS NULL"
        );
        assert!(create_index_statement("public", "customers", &IndexDef::default()).is_err());
    }
}

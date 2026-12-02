//! Autocomplete for the SQL editor: what to offer at the cursor, from the database's
//! catalog and the statement being written (tables in FROM/JOIN and their aliases).

use crate::sql;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Relation {
    pub schema: String,
    pub name: String,
    /// "table", "view", "materialized view" or "foreign table".
    pub kind: &'static str,
}

/// Names the editor can offer, loaded once per connection and schema change.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// The schema unqualified names resolve to first.
    pub schema: String,
    pub schemas: Vec<String>,
    pub relations: Vec<Relation>,
    /// (schema, relation) → columns as (name, type), in table order.
    pub columns: HashMap<(String, String), Vec<(String, String)>>,
    /// (schema, name) of user-defined functions.
    pub functions: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Column,
    Relation,
    Schema,
    Function,
    Keyword,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    /// Text that replaces the word being typed.
    pub insert: String,
    /// How many characters the cursor ends up before the end of `insert` (inside "()").
    pub back: usize,
    pub detail: String,
    pub kind: Kind,
}

/// Suggestions for replacing `sql[start..end]` (the word before the cursor).
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub start: usize,
    pub end: usize,
    pub items: Vec<Suggestion>,
}

const MAX_ITEMS: usize = 60;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Quoted(String),
    Punct(char),
}

impl Tok {
    fn name(&self) -> Option<&str> {
        match self {
            Tok::Word(w) | Tok::Quoted(w) => Some(w),
            Tok::Punct(_) => None,
        }
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self, Tok::Word(w) if w.eq_ignore_ascii_case(kw))
    }
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Tokens of `s`, skipping strings and comments, and whether `s` ends inside a string,
/// comment or quoted identifier.
fn lex(s: &str) -> (Vec<Tok>, bool) {
    let b = s.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'-' && b.get(i + 1) == Some(&b'-') {
            match s[i..].find('\n') {
                Some(n) => i += n + 1,
                None => return (toks, true),
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            match s[i + 2..].find("*/") {
                Some(n) => i += n + 4,
                None => return (toks, true),
            }
        } else if c == b'\'' {
            let mut j = i + 1;
            loop {
                match b.get(j) {
                    None => return (toks, true),
                    Some(b'\'') if b.get(j + 1) == Some(&b'\'') => j += 2,
                    Some(b'\'') => break,
                    Some(_) => j += 1,
                }
            }
            i = j + 1;
        } else if c == b'"' {
            match s[i + 1..].find('"') {
                Some(n) => {
                    toks.push(Tok::Quoted(s[i + 1..i + 1 + n].to_string()));
                    i += n + 2;
                }
                None => return (toks, true),
            }
        } else if c == b'$' && dollar_tag(&s[i..]).is_some() {
            let tag = dollar_tag(&s[i..]).unwrap_or_default();
            match s[i + tag.len()..].find(&tag) {
                Some(n) => i += tag.len() + n + tag.len(),
                None => return (toks, true),
            }
        } else if let Some(ch) = s[i..].chars().next().filter(|ch| ident_char(*ch)) {
            let start = i;
            i += ch.len_utf8();
            while let Some(ch) = s[i..].chars().next().filter(|ch| ident_char(*ch)) {
                i += ch.len_utf8();
            }
            toks.push(Tok::Word(s[start..i].to_string()));
        } else {
            let ch = s[i..].chars().next().unwrap_or(' ');
            toks.push(Tok::Punct(ch));
            i += ch.len_utf8();
        }
    }
    (toks, false)
}

/// "$tag$" at the start of `s`, for dollar-quoted strings.
fn dollar_tag(s: &str) -> Option<String> {
    let rest = &s[1..];
    let end = rest.find('$')?;
    let tag = &rest[..end];
    (tag.chars().all(|c| c.is_alphanumeric() || c == '_') && !tag.starts_with(|c: char| c.is_ascii_digit())).then(|| format!("${tag}$"))
}

/// A table named in the statement: schema (if written), name, alias (if any).
#[derive(Debug, PartialEq)]
struct Scoped {
    schema: Option<String>,
    name: String,
    alias: Option<String>,
}

/// Tables after FROM, JOIN, UPDATE and INTO, with their aliases.
fn tables_in(toks: &[Tok]) -> Vec<Scoped> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let list = toks[i].is_kw("FROM");
        if !(list || toks[i].is_kw("JOIN") || toks[i].is_kw("UPDATE") || toks[i].is_kw("INTO")) {
            i += 1;
            continue;
        }
        i += 1;
        loop {
            if toks.get(i).is_some_and(|t| t.is_kw("ONLY") || t.is_kw("LATERAL")) {
                i += 1;
            }
            let Some(first) = toks.get(i).and_then(|t| t.name()).filter(|_| !matches!(&toks[i], Tok::Word(w) if sql::is_keyword(w))) else { break };
            let (schema, name) = if toks.get(i + 1) == Some(&Tok::Punct('.')) && toks.get(i + 2).and_then(|t| t.name()).is_some() {
                i += 3;
                (Some(first.to_string()), toks[i - 1].name().unwrap_or_default().to_string())
            } else {
                i += 1;
                (None, first.to_string())
            };
            if toks.get(i).is_some_and(|t| t.is_kw("AS")) {
                i += 1;
            }
            let alias = match toks.get(i) {
                Some(Tok::Word(w)) if !sql::is_keyword(w) && !w.eq_ignore_ascii_case("NATURAL") => Some(w.clone()),
                Some(Tok::Quoted(w)) => Some(w.clone()),
                _ => None,
            };
            if alias.is_some() {
                i += 1;
            }
            out.push(Scoped { schema, name, alias });
            if list && toks.get(i) == Some(&Tok::Punct(',')) {
                i += 1;
                continue;
            }
            break;
        }
    }
    out
}

impl Catalog {
    /// The relation a written name refers to: in `schema` if given, else the current
    /// schema first, then any schema.
    fn find(&self, schema: Option<&str>, name: &str) -> Option<&Relation> {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        match schema {
            Some(s) => self.relations.iter().find(|r| same(&r.schema, s) && same(&r.name, name)),
            None => self
                .relations
                .iter()
                .find(|r| r.schema == self.schema && same(&r.name, name))
                .or_else(|| self.relations.iter().find(|r| same(&r.name, name))),
        }
    }

    fn columns_of(&self, r: &Relation) -> &[(String, String)] {
        self.columns.get(&(r.schema.clone(), r.name.clone())).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

/// An identifier as it must be written: quoted unless it's plain lowercase.
fn written(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$')
        && !sql::is_keyword(name);
    if plain {
        name.to_string()
    } else {
        sql::ident(name)
    }
}

/// What to offer at byte `cursor` of `text`. `forced` (Ctrl+Space) also offers
/// suggestions before anything is typed.
pub fn complete(text: &str, cursor: usize, cat: &Catalog, forced: bool) -> Option<Completion> {
    if cursor > text.len() || !text.is_char_boundary(cursor) {
        return None;
    }
    // the statement around the cursor
    let (st_start, st_end) = sql::split_statements(text)
        .into_iter()
        .find(|&(a, b)| a <= cursor && cursor <= b)
        .unwrap_or((text[..cursor].rfind(';').map(|i| i + 1).unwrap_or(0), cursor));
    let before = &text[st_start..cursor];
    let (_, open) = lex(before);
    if open {
        return None; // inside a string, comment or quoted name
    }
    let prefix_len: usize = before.chars().rev().take_while(|c| ident_char(*c)).map(char::len_utf8).sum();
    let start = cursor - prefix_len;
    let prefix = &text[start..cursor];
    if prefix.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let head = &text[st_start..start];
    let (head_toks, _) = lex(head);
    let dotted = head.ends_with('.');
    if prefix.is_empty() && !dotted && !forced {
        return None;
    }
    let (all, _) = lex(&text[st_start..st_end.max(cursor)]);
    let scope = tables_in(&all);
    let want = prefix.to_lowercase();
    let matches = |name: &str| name.to_lowercase().starts_with(&want);
    let mut items: Vec<Suggestion> = Vec::new();
    let push = |items: &mut Vec<Suggestion>, s: Suggestion| {
        if items.len() < MAX_ITEMS && !items.iter().any(|x| x.insert == s.insert) {
            items.push(s);
        }
    };
    let column = |name: &str, ty: &str, from: &str| Suggestion {
        label: name.to_string(),
        insert: written(name),
        back: 0,
        detail: if from.is_empty() { ty.to_string() } else { format!("{ty} · {from}") },
        kind: Kind::Column,
    };
    let relation = |r: &Relation, qualify: bool| Suggestion {
        label: if qualify { format!("{}.{}", r.schema, r.name) } else { r.name.clone() },
        insert: if qualify { format!("{}.{}", written(&r.schema), written(&r.name)) } else { written(&r.name) },
        back: 0,
        detail: r.kind.to_string(),
        kind: Kind::Relation,
    };

    if dotted {
        // after "x." : columns of table/alias x, or relations in schema x
        let n = head_toks.len();
        let (qschema, q) = match head_toks.get(n.wrapping_sub(2)..) {
            Some([q, Tok::Punct('.')]) => match (n >= 4).then(|| &head_toks[n - 4..n - 2]) {
                Some([s, Tok::Punct('.')]) => (s.name(), q.name()?),
                _ => (None, q.name()?),
            },
            _ => return None,
        };
        let by_alias = scope.iter().find(|t| t.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q)));
        let rel = match by_alias {
            Some(t) => cat.find(t.schema.as_deref(), &t.name),
            None => cat.find(qschema, q),
        };
        if let Some(r) = rel {
            for (c, ty) in cat.columns_of(r) {
                if matches(c) {
                    push(&mut items, column(c, ty, ""));
                }
            }
        } else if qschema.is_none() {
            if let Some(s) = cat.schemas.iter().find(|s| s.eq_ignore_ascii_case(q)) {
                for r in cat.relations.iter().filter(|r| &r.schema == s && matches(&r.name)) {
                    push(&mut items, relation(r, false));
                }
                for (_, f) in cat.functions.iter().filter(|(fs, f)| fs == s && matches(f)) {
                    push(&mut items, Suggestion { label: format!("{f}()"), insert: format!("{}()", written(f)), back: 1, detail: "function".into(), kind: Kind::Function });
                }
            }
        }
    } else {
        let prev = head_toks.last();
        let in_from_list = matches!(prev, Some(Tok::Punct(','))) && {
            // the last clause keyword before the comma is FROM
            head_toks.iter().rev().find_map(|t| match t {
                Tok::Word(w) if sql::is_keyword(w) => Some(w.eq_ignore_ascii_case("FROM")),
                _ => None,
            }) == Some(true)
        };
        let wants_table = in_from_list || prev.is_some_and(|t| ["FROM", "JOIN", "UPDATE", "INTO", "TABLE", "TRUNCATE"].iter().any(|k| t.is_kw(k)));
        if !wants_table {
            // columns of the tables in the statement first
            let multi = scope.len() > 1;
            for t in &scope {
                if let Some(r) = cat.find(t.schema.as_deref(), &t.name) {
                    let from = if multi { t.alias.clone().unwrap_or_else(|| r.name.clone()) } else { String::new() };
                    for (c, ty) in cat.columns_of(r) {
                        if matches(c) {
                            push(&mut items, column(c, ty, &from));
                        }
                    }
                }
            }
        }
        if wants_table || !prefix.is_empty() {
            for r in cat.relations.iter().filter(|r| r.schema == cat.schema && matches(&r.name)) {
                push(&mut items, relation(r, false));
            }
            for s in cat.schemas.iter().filter(|s| **s != cat.schema && matches(s)) {
                push(&mut items, Suggestion { label: s.clone(), insert: written(s), back: 0, detail: "schema".into(), kind: Kind::Schema });
            }
            for r in cat.relations.iter().filter(|r| r.schema != cat.schema && (matches(&r.name) || matches(&format!("{}.{}", r.schema, r.name)))) {
                push(&mut items, relation(r, true));
            }
        }
        if !wants_table && !prefix.is_empty() {
            let upper = !prefix.chars().any(|c| c.is_lowercase());
            let case = |s: &str| if upper { s.to_uppercase() } else { s.to_lowercase() };
            for (_, f) in cat.functions.iter().filter(|(s, f)| *s == cat.schema && matches(f)) {
                push(&mut items, Suggestion { label: format!("{f}()"), insert: format!("{}()", written(f)), back: 1, detail: "function".into(), kind: Kind::Function });
            }
            for f in sql::FUNCTIONS.iter().filter(|f| matches(f)) {
                push(&mut items, Suggestion { label: format!("{}()", case(f)), insert: format!("{}()", case(f)), back: 1, detail: "function".into(), kind: Kind::Function });
            }
            for k in sql::KEYWORDS.iter().filter(|k| matches(k)) {
                push(&mut items, Suggestion { label: case(k), insert: case(k), back: 0, detail: "keyword".into(), kind: Kind::Keyword });
            }
        }
    }
    // nothing to add when the only suggestion is what's already typed
    if items.is_empty() || (items.len() == 1 && items[0].insert.eq_ignore_ascii_case(prefix)) {
        return None;
    }
    Some(Completion { start, end: cursor, items })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Catalog {
        let rel = |s: &str, n: &str| Relation { schema: s.into(), name: n.into(), kind: "table" };
        let mut columns = HashMap::new();
        let cols = |v: &[&str]| v.iter().map(|c| (c.to_string(), "text".to_string())).collect::<Vec<_>>();
        columns.insert(("public".into(), "customers".into()), cols(&["id", "email", "name", "country"]));
        columns.insert(("public".into(), "orders".into()), cols(&["id", "customer_id", "total"]));
        columns.insert(("audit".into(), "events".into()), cols(&["id", "payload"]));
        columns.insert(("public".into(), "Mixed Case".into()), cols(&["Weird Col"]));
        Catalog {
            schema: "public".into(),
            schemas: vec!["audit".into(), "public".into()],
            relations: vec![rel("public", "customers"), rel("public", "orders"), rel("public", "Mixed Case"), rel("audit", "events")],
            columns,
            functions: vec![("public".into(), "refresh_totals".into())],
        }
    }

    /// Labels offered with the cursor at "|".
    fn at(s: &str) -> Vec<String> {
        let c = s.find('|').unwrap();
        let text = s.replace('|', "");
        complete(&text, c, &cat(), false).map(|c| c.items.into_iter().map(|i| i.label).collect()).unwrap_or_default()
    }

    #[test]
    fn tables_after_from_and_join() {
        assert_eq!(at("SELECT * FROM cu|"), vec!["customers"]);
        assert_eq!(at("select * from customers c join o|"), vec!["orders"]);
        assert_eq!(at("SELECT * FROM customers, ev|"), vec!["audit.events"]);
        assert_eq!(at("SELECT * FROM a|"), vec!["audit", "audit.events"]);
    }

    #[test]
    fn columns_from_aliases_and_scope() {
        assert_eq!(at("SELECT c.| FROM customers c"), vec!["id", "email", "name", "country"]);
        assert_eq!(at("SELECT o.cu| FROM customers c JOIN orders AS o ON o.customer_id = c.id"), vec!["customer_id"]);
        assert_eq!(at("SELECT customers.em| FROM customers"), vec!["email"]);
        assert_eq!(at("SELECT audit.events.p| FROM audit.events"), vec!["payload"]);
        // the statement after the cursor counts too
        let both = at("SELECT i| FROM customers c JOIN orders o ON true");
        assert_eq!(both[0], "id");
        assert!(both.contains(&"inner".to_string()));
        assert_eq!(at("UPDATE orders SET to| = 1")[0], "total");
    }

    #[test]
    fn schemas_keywords_and_functions() {
        assert_eq!(at("SELECT * FROM audit.|"), vec!["events"]);
        assert_eq!(at("SELECT refresh| "), vec!["refresh_totals()"]);
        assert_eq!(at("sel|"), vec!["select"]);
        assert_eq!(at("SELECT COU|"), vec!["COUNT()"]);
        let c = complete("SELECT * FROM Mix", 17, &cat(), false).unwrap();
        assert_eq!(c.items[0].insert, "\"Mixed Case\"");
    }

    #[test]
    fn quiet_in_strings_comments_and_numbers() {
        assert!(at("SELECT 'cu|").is_empty());
        assert!(at("-- FROM cu|").is_empty());
        assert!(at("SELECT 12|").is_empty());
        assert!(at("SELECT * FROM customers|").is_empty()); // already complete
        assert!(at("SELECT |").is_empty()); // nothing typed and not forced
    }

    #[test]
    fn finds_tables_and_aliases() {
        let (t, _) = lex("SELECT * FROM public.customers AS c, orders o LEFT JOIN \"Mixed Case\" m ON true WHERE x");
        let s = tables_in(&t);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], Scoped { schema: Some("public".into()), name: "customers".into(), alias: Some("c".into()) });
        assert_eq!(s[1].alias.as_deref(), Some("o"));
        assert_eq!((s[2].name.as_str(), s[2].alias.as_deref()), ("Mixed Case", Some("m")));
    }
}

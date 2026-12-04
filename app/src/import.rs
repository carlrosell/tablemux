//! CSV import into a table. The start of the file is read to guess its separator and
//! header, to match its columns to the table's and to preview it. The whole file then
//! streams through `COPY … FROM STDIN`, one statement, so a bad row changes nothing.
//!
//! Fields keep whether they were quoted: an empty unquoted value is NULL and `""` is
//! empty text, as in PostgreSQL's own CSV format (and TableMux's export).

use crate::db::ColumnInfo;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Bytes read for the preview and the guesses.
const SAMPLE_BYTES: usize = 256 * 1024;
/// Records kept for the preview and the guesses.
const SAMPLE_ROWS: usize = 50;

pub const SEPARATORS: [(u8, &str); 4] = [(b',', "Comma"), (b';', "Semicolon"), (b'\t', "Tab"), (b'|', "Pipe")];

/// One value: its bytes, and whether it was in quotes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub bytes: Vec<u8>,
    pub quoted: bool,
}

impl Field {
    /// NULL for an empty unquoted value, otherwise the text.
    pub fn text(&self) -> Option<String> {
        (self.quoted || !self.bytes.is_empty()).then(|| String::from_utf8_lossy(&self.bytes).into_owned())
    }
}

/// Reads CSV records from a byte stream (RFC 4180, with LF, CRLF or CR line ends).
pub struct CsvReader<R> {
    inner: R,
    buf: Vec<u8>,
    at: usize,
    len: usize,
    sep: u8,
    /// Bytes taken from `inner` and used so far.
    pub consumed: u64,
    started: bool,
}

impl<R: Read> CsvReader<R> {
    pub fn new(inner: R, sep: u8) -> Self {
        CsvReader { inner, buf: vec![0; 1 << 16], at: 0, len: 0, sep, consumed: 0, started: false }
    }

    fn byte(&mut self) -> std::io::Result<Option<u8>> {
        if self.at == self.len {
            self.len = loop {
                match self.inner.read(&mut self.buf) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            };
            self.at = 0;
            if self.len == 0 {
                return Ok(None);
            }
        }
        self.at += 1;
        self.consumed += 1;
        Ok(Some(self.buf[self.at - 1]))
    }

    fn peek(&mut self) -> std::io::Result<Option<u8>> {
        let b = self.byte()?;
        if b.is_some() {
            self.at -= 1;
            self.consumed -= 1;
        }
        Ok(b)
    }

    /// The next record into `out`; false at the end. Blank lines are skipped.
    pub fn next(&mut self, out: &mut Vec<Field>) -> std::io::Result<bool> {
        if !self.started {
            self.started = true;
            // a UTF-8 byte order mark, as spreadsheet apps write
            if self.peek()? == Some(0xEF) {
                let mut bom = [0u8; 3];
                let mut n = 0;
                while n < 3 {
                    match self.peek()? {
                        Some(b) if b == [0xEF, 0xBB, 0xBF][n] => {
                            bom[n] = self.byte()?.unwrap_or(0);
                            n += 1;
                        }
                        _ => break,
                    }
                }
                if n < 3 {
                    // not a BOM after all: keep what was read as the start of the first value
                    out.clear();
                    return self.record(out, bom[..n].to_vec());
                }
            }
        }
        loop {
            out.clear();
            if !self.record(out, Vec::new())? {
                return Ok(false);
            }
            let blank = out.len() == 1 && out[0].bytes.is_empty() && !out[0].quoted;
            if !blank {
                return Ok(true);
            }
        }
    }

    fn record(&mut self, out: &mut Vec<Field>, start: Vec<u8>) -> std::io::Result<bool> {
        let mut f = Field { bytes: start, quoted: false };
        let mut any = !f.bytes.is_empty();
        let mut in_quotes = false;
        loop {
            let Some(b) = self.byte()? else {
                if !any {
                    return Ok(false);
                }
                out.push(f);
                return Ok(true);
            };
            any = true;
            if in_quotes {
                if b == b'"' {
                    if self.peek()? == Some(b'"') {
                        self.byte()?;
                        f.bytes.push(b'"');
                    } else {
                        in_quotes = false;
                    }
                } else {
                    f.bytes.push(b);
                }
            } else if b == self.sep {
                out.push(std::mem::take(&mut f));
            } else if b == b'\n' || b == b'\r' {
                if b == b'\r' && self.peek()? == Some(b'\n') {
                    self.byte()?;
                }
                out.push(f);
                return Ok(true);
            } else if b == b'"' && f.bytes.is_empty() && !f.quoted {
                in_quotes = true;
                f.quoted = true;
            } else {
                f.bytes.push(b);
            }
        }
    }
}

/// The start of a file, read for the import form.
#[derive(Clone, Debug)]
pub struct Sample {
    pub path: PathBuf,
    pub size: u64,
    pub sep: u8,
    /// The first records, header included.
    pub records: Vec<Vec<Field>>,
    /// False when the sample isn't valid UTF-8.
    pub utf8: bool,
}

impl Sample {
    pub fn read(path: &Path, sep: Option<u8>) -> Result<Sample, String> {
        let size = std::fs::metadata(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?.len();
        let mut head = Vec::with_capacity(SAMPLE_BYTES);
        std::fs::File::open(path)
            .and_then(|f| f.take(SAMPLE_BYTES as u64).read_to_end(&mut head))
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let sep = sep.unwrap_or_else(|| guess_separator(&head));
        let mut records = parse(&head, sep, SAMPLE_ROWS + 1);
        // the last record may be cut off by the sample's end
        if head.len() as u64 == SAMPLE_BYTES as u64 && records.len() > 1 {
            records.pop();
        }
        let utf8 = match std::str::from_utf8(&head) {
            Ok(_) => true,
            // a character cut in two at the sample's end is fine
            Err(e) => e.error_len().is_none(),
        };
        records.truncate(SAMPLE_ROWS);
        Ok(Sample { path: path.to_path_buf(), size, sep, records, utf8 })
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Values in the widest record.
    pub fn width(&self) -> usize {
        self.records.iter().map(|r| r.len()).max().unwrap_or(0)
    }
}

/// Up to `max` records of `bytes`.
fn parse(bytes: &[u8], sep: u8, max: usize) -> Vec<Vec<Field>> {
    let mut r = CsvReader::new(bytes, sep);
    let mut out = Vec::new();
    let mut rec = Vec::new();
    while out.len() < max && r.next(&mut rec).unwrap_or(false) {
        out.push(rec.clone());
    }
    out
}

/// The separator that splits the first lines into the same number of values (more than
/// one), preferring the one that gives the most values.
pub fn guess_separator(head: &[u8]) -> u8 {
    let mut best = (b',', (false, 0usize, 0usize));
    for (sep, _) in SEPARATORS {
        let recs = parse(head, sep, 20);
        let Some(first) = recs.first() else { continue };
        let n = first.len();
        let same = recs.iter().filter(|r| r.len() == n).count();
        let score = (n > 1 && same == recs.len(), same, n);
        if score > best.1 {
            best = (sep, score);
        }
    }
    best.0
}

/// Lowercase letters and digits only, so "Customer ID", "customer_id" and "customerId" match.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

fn numeric(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && s.parse::<f64>().is_ok()
}

/// Whether the first record names the columns: one of its values is a column name, or
/// it has no numbers where the next record has some.
pub fn guess_header(records: &[Vec<Field>], columns: &[ColumnInfo]) -> bool {
    let Some(first) = records.first() else { return false };
    let names: Vec<String> = columns.iter().map(|c| norm(&c.name)).collect();
    let texts: Vec<String> = first.iter().map(|f| String::from_utf8_lossy(&f.bytes).into_owned()).collect();
    if texts.iter().any(|t| !norm(t).is_empty() && names.contains(&norm(t))) {
        return true;
    }
    let words = texts.iter().all(|t| !t.trim().is_empty() && !numeric(t));
    let numbers_below = records.get(1).is_some_and(|r| r.iter().any(|f| numeric(&String::from_utf8_lossy(&f.bytes))));
    words && numbers_below
}

/// Whether a column can take imported values (generated columns can't).
fn writable(c: &ColumnInfo) -> bool {
    !c.generated
}

/// For each file column, the table column it goes into: by name with a header, by
/// position without one. Each table column is used once.
pub fn auto_map(headers: Option<&[String]>, width: usize, columns: &[ColumnInfo]) -> Vec<Option<usize>> {
    let mut used = vec![false; columns.len()];
    (0..width)
        .map(|i| {
            let pick = match headers {
                Some(h) => {
                    let want = norm(h.get(i).map(String::as_str).unwrap_or(""));
                    columns.iter().position(|c| !want.is_empty() && norm(&c.name) == want)
                }
                None => Some(i).filter(|&j| j < columns.len()),
            };
            let pick = pick.filter(|&j| !used[j] && writable(&columns[j]));
            if let Some(j) = pick {
                used[j] = true;
            }
            pick
        })
        .collect()
}

/// The import form's state: the sample, the table's columns and the choices made.
pub struct Form {
    pub sample: Sample,
    pub columns: Vec<ColumnInfo>,
    pub header: bool,
    /// Per file column, the index of its table column (None: skipped).
    pub map: Vec<Option<usize>>,
}

impl Form {
    pub fn open(path: &Path, columns: Vec<ColumnInfo>) -> Result<Form, String> {
        let sample = Sample::read(path, None)?;
        if sample.records.is_empty() {
            return Err(format!("{} is empty.", sample.name()));
        }
        let header = guess_header(&sample.records, &columns);
        let mut f = Form { sample, columns, header, map: Vec::new() };
        f.remap();
        Ok(f)
    }

    /// Read again with another separator.
    pub fn set_separator(&mut self, sep: u8) -> Result<(), String> {
        self.sample = Sample::read(&self.sample.path, Some(sep))?;
        self.header = guess_header(&self.sample.records, &self.columns);
        self.remap();
        Ok(())
    }

    pub fn set_header(&mut self, on: bool) {
        self.header = on;
        self.remap();
    }

    fn remap(&mut self) {
        let headers = self.header.then(|| self.file_columns());
        self.map = auto_map(headers.as_deref(), self.sample.width(), &self.columns);
    }

    /// The file's column names: from the header, or "Column 1", "Column 2"…
    pub fn file_columns(&self) -> Vec<String> {
        let first = self.sample.records.first();
        (0..self.sample.width())
            .map(|i| match first.and_then(|r| r.get(i)).filter(|_| self.header) {
                Some(f) if !f.bytes.is_empty() => String::from_utf8_lossy(&f.bytes).trim().to_string(),
                _ => format!("Column {}", i + 1),
            })
            .collect()
    }

    /// The sample's records without the header.
    pub fn data(&self) -> &[Vec<Field>] {
        let skip = usize::from(self.header).min(self.sample.records.len());
        &self.sample.records[skip..]
    }

    /// Table columns that take values (not generated), as indexes into `columns`.
    pub fn targets(&self) -> Vec<usize> {
        (0..self.columns.len()).filter(|&i| writable(&self.columns[i])).collect()
    }

    /// Why the import can't run yet; empty when it can.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.data().is_empty() {
            out.push("The file has no rows to import.".into());
        }
        if !self.sample.utf8 {
            out.push("The file isn't UTF-8 text. Save it as UTF-8 (\"CSV UTF-8\" in Excel) and open it again.".into());
        }
        if self.map.iter().all(|m| m.is_none()) {
            out.push("Choose a table column for at least one file column.".into());
        }
        for (j, c) in self.columns.iter().enumerate() {
            let n = self.map.iter().filter(|m| **m == Some(j)).count();
            if n > 1 {
                out.push(format!("{n} file columns go into {}. Each table column takes one.", c.name));
            }
            let required = c.not_null && c.default.is_empty() && !c.identity && !c.generated;
            if required && n == 0 {
                out.push(format!("{} needs a value: it can't be empty and has no default.", c.name));
            }
        }
        out
    }

    pub fn spec(&self) -> Spec {
        Spec {
            path: self.sample.path.clone(),
            size: self.sample.size,
            sep: self.sample.sep,
            header: self.header,
            columns: self.map.iter().map(|m| m.map(|j| self.columns[j].name.clone())).collect(),
        }
    }
}

/// What to import: the file, how to read it, and where each of its columns goes.
#[derive(Clone, Debug)]
pub struct Spec {
    pub path: PathBuf,
    pub size: u64,
    pub sep: u8,
    pub header: bool,
    /// Per file column, the table column it goes into (None: skipped).
    pub columns: Vec<Option<String>>,
}

impl Spec {
    /// The COPY statement for `schema.table`.
    pub fn copy_sql(&self, schema: &str, table: &str) -> String {
        let cols: Vec<String> = self.columns.iter().flatten().map(|c| crate::sql::ident(c)).collect();
        format!("COPY {} ({}) FROM STDIN WITH (FORMAT csv)", crate::sql::qualified(schema, table), cols.join(", "))
    }
}

pub const STOPPED: &str = "Import stopped.";

/// Writes the file's records to `out` as CSV with only the chosen columns, in file
/// order. Short records get NULLs. `progress(rows, bytes)` runs after each record.
pub fn stream(spec: &Spec, input: impl Read, out: &mut impl Write, stop: &AtomicBool, mut progress: impl FnMut(u64, u64)) -> Result<u64, String> {
    let mut r = CsvReader::new(input, spec.sep);
    let mut rec = Vec::new();
    let mut rows = 0u64;
    let mut line = Vec::with_capacity(1024);
    let picked: Vec<usize> = spec.columns.iter().enumerate().filter(|(_, c)| c.is_some()).map(|(i, _)| i).collect();
    let mut first = true;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let more = r.next(&mut rec).map_err(|e| format!("Couldn't read {}: {e}", spec.path.display()))?;
        if !more {
            break;
        }
        if std::mem::take(&mut first) && spec.header {
            continue;
        }
        line.clear();
        for (n, &i) in picked.iter().enumerate() {
            if n > 0 {
                line.push(b',');
            }
            if let Some(f) = rec.get(i) {
                write_field(&mut line, f);
            }
        }
        line.push(b'\n');
        out.write_all(&line).map_err(|e| e.to_string())?;
        rows += 1;
        progress(rows, r.consumed);
    }
    Ok(rows)
}

fn write_field(out: &mut Vec<u8>, f: &Field) {
    let quote = f.quoted || f.bytes.iter().any(|&b| matches!(b, b',' | b'"' | b'\n' | b'\r'));
    if !quote {
        out.extend_from_slice(&f.bytes);
        return;
    }
    out.push(b'"');
    for &b in &f.bytes {
        if b == b'"' {
            out.push(b'"');
        }
        out.push(b);
    }
    out.push(b'"');
}

/// "1.2 MB", "840 KB".
pub fn size_label(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, sep: u8) -> Vec<Vec<Option<String>>> {
        parse(text.as_bytes(), sep, 100).iter().map(|r| r.iter().map(Field::text).collect()).collect()
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn reads_quotes_nulls_and_line_ends() {
        let text = "\u{feff}id,name,note\r\n1,\"Lovelace, Ada\",\"said \"\"hi\"\"\nthen left\"\r\n2,,\"\"\n\n3,x\r4,y,z";
        assert_eq!(
            rows(text, b','),
            vec![
                vec![s("id"), s("name"), s("note")],
                vec![s("1"), s("Lovelace, Ada"), s("said \"hi\"\nthen left")],
                vec![s("2"), None, s("")],
                vec![s("3"), s("x")],
                vec![s("4"), s("y"), s("z")],
            ]
        );
    }

    #[test]
    fn guesses_separator_and_header() {
        assert_eq!(guess_separator(b"a;b;c\n1;2,5;3\n"), b';');
        assert_eq!(guess_separator(b"a\tb\n1\t2\n"), b'\t');
        assert_eq!(guess_separator(b"just one column\nmore\n"), b',');
        let cols = |names: &[&str]| names.iter().map(|n| ColumnInfo { name: n.to_string(), ..Default::default() }).collect::<Vec<_>>();
        let recs = |t: &str| parse(t.as_bytes(), b',', 10);
        assert!(guess_header(&recs("Customer ID,Email\n1,a@x\n"), &cols(&["customer_id", "email"])));
        assert!(guess_header(&recs("when,amount\n2024-01-01,12.5\n"), &cols(&["day", "total"])));
        assert!(!guess_header(&recs("1,a@x\n2,b@x\n"), &cols(&["id", "email"])));
    }

    #[test]
    fn maps_columns_and_finds_problems() {
        let columns = vec![
            ColumnInfo { name: "id".into(), not_null: true, identity: true, ..Default::default() },
            ColumnInfo { name: "email".into(), not_null: true, ..Default::default() },
            ColumnInfo { name: "full_name".into(), ..Default::default() },
            ColumnInfo { name: "search".into(), generated: true, ..Default::default() },
        ];
        let h: Vec<String> = ["Full Name", "Search", "E-mail", "extra"].iter().map(|s| s.to_string()).collect();
        assert_eq!(auto_map(Some(&h), 4, &columns), vec![Some(2), None, Some(1), None]);
        assert_eq!(auto_map(None, 5, &columns), vec![Some(0), Some(1), Some(2), None, None]);

        let dir = std::env::temp_dir().join(format!("tablemux-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("people.csv");
        std::fs::write(&path, "Full Name;Notes\nAda;\"\"\nGrace;\n").unwrap();
        let mut f = Form::open(&path, columns).unwrap();
        assert_eq!((f.sample.sep, f.header), (b';', true));
        assert_eq!(f.map, vec![Some(2), None]);
        assert_eq!(f.problems(), vec!["email needs a value: it can't be empty and has no default."]);
        f.map[1] = Some(1);
        assert!(f.problems().is_empty());
        f.map[0] = Some(1);
        assert_eq!(f.problems().len(), 1, "two file columns into email");
        f.map[0] = Some(2);

        let spec = f.spec();
        assert_eq!(spec.copy_sql("public", "people"), r#"COPY "public"."people" ("full_name", "email") FROM STDIN WITH (FORMAT csv)"#);
        let mut out = Vec::new();
        let rows = stream(&spec, std::fs::File::open(&path).unwrap(), &mut out, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(rows, 2);
        assert_eq!(String::from_utf8(out).unwrap(), "Ada,\"\"\nGrace,\n", "\"\" stays empty text, nothing stays NULL");
        let stop = AtomicBool::new(true);
        assert_eq!(stream(&spec, std::fs::File::open(&path).unwrap(), &mut Vec::new(), &stop, |_, _| {}), Err(STOPPED.into()));
        let _ = std::fs::remove_dir_all(dir);
    }
}

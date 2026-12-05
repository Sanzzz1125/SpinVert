//! Tabular data in any direction: XLSX/XLS/ODS, CSV, TSV, JSON, YAML, XML,
//! SQL INSERTs and Markdown tables. Everything is read into one `Table`
//! (first row = column names), then written out.

use std::{io::Write, path::Path};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value};

use super::{kind, output::Output};

/// Formats this module can write.
pub const TARGETS: &[&str] = &[
    "csv", "tsv", "json", "yaml", "xml", "sql", "md", "xlsx", "html", "txt",
];

/// Formats this module can read.
pub fn reads(path: &Path) -> bool {
    matches!(
        kind::ext(path).as_str(),
        "csv"
            | "tsv"
            | "json"
            | "yaml"
            | "yml"
            | "xml"
            | "sql"
            | "xlsx"
            | "xlsm"
            | "xlsb"
            | "xls"
            | "ods"
            | "md"
            | "markdown"
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl Cell {
    /// Numbers and booleans only when the text round-trips exactly, so
    /// "007" and "1.50" stay text.
    pub fn infer(s: &str) -> Cell {
        let t = s.trim();
        if t.is_empty() {
            return Cell::Empty;
        }
        if t == "true" || t == "false" {
            return Cell::Bool(t == "true");
        }
        if let Ok(i) = t.parse::<i64>()
            && i.to_string() == t
        {
            return Cell::Int(i);
        }
        if let Ok(f) = t.parse::<f64>()
            && f.is_finite()
            && f.to_string() == t
        {
            return Cell::Float(f);
        }
        Cell::Text(s.to_string())
    }

    pub fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Bool(b) => b.to_string(),
            Cell::Int(i) => i.to_string(),
            Cell::Float(f) => f.to_string(),
            Cell::Text(s) => s.clone(),
        }
    }

    fn json(&self) -> Value {
        match self {
            Cell::Empty => Value::Null,
            Cell::Bool(b) => Value::Bool(*b),
            Cell::Int(i) => Value::from(*i),
            Cell::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Cell::Text(s) => Value::String(s.clone()),
        }
    }

    fn from_json(v: &Value) -> Cell {
        match v {
            Value::Null => Cell::Empty,
            Value::Bool(b) => Cell::Bool(*b),
            Value::Number(n) => n
                .as_i64()
                .map(Cell::Int)
                .or_else(|| n.as_f64().map(Cell::Float))
                .unwrap_or_else(|| Cell::Text(n.to_string())),
            Value::String(s) => Cell::Text(s.clone()),
            other => Cell::Text(other.to_string()),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    /// Pad short rows, name unnamed columns.
    fn normalize(mut self) -> Table {
        let width = self
            .rows
            .iter()
            .map(Vec::len)
            .chain([self.columns.len()])
            .max()
            .unwrap_or(0);
        for (i, c) in self.columns.iter_mut().enumerate() {
            if c.trim().is_empty() {
                *c = format!("column{}", i + 1);
            }
        }
        for i in self.columns.len()..width {
            self.columns.push(format!("column{}", i + 1));
        }
        for row in &mut self.rows {
            row.resize(width, Cell::Empty);
        }
        self
    }
}

// ---------------------------------------------------------------- dispatch

pub fn convert(input: &Path, target: &str, out: &Output) -> Result<()> {
    let table = read(input)?;
    if table.columns.is_empty() && table.rows.is_empty() {
        bail!("no table found in this file");
    }
    let name = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".into());
    write(&table, target, &name, out)
}

pub fn read(path: &Path) -> Result<Table> {
    let table = match kind::ext(path).as_str() {
        "csv" => read_delimited(path, b',')?,
        "tsv" => read_delimited(path, b'\t')?,
        "json" => from_json(&serde_json::from_str(&read_text(path)?).context("not valid JSON")?)?,
        "yaml" | "yml" => {
            let v: Value = serde_yaml_ng::from_str(&read_text(path)?).context("not valid YAML")?;
            from_json(&v)?
        }
        "xml" => read_xml(&read_text(path)?)?,
        "sql" => read_sql(&read_text(path)?)?,
        "md" | "markdown" => read_markdown(&read_text(path)?)?,
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => read_spreadsheet(path)?,
        other => bail!("can't read tables from .{other} files"),
    };
    Ok(table.normalize())
}

pub fn write(table: &Table, target: &str, name: &str, out: &Output) -> Result<()> {
    if target == "xlsx" {
        return write_xlsx(table, name, out);
    }
    let text = match target {
        "csv" => to_delimited(table, b',')?,
        "tsv" | "txt" => to_delimited(table, b'\t')?,
        "json" => serde_json::to_string_pretty(&to_json(table))? + "\n",
        "yaml" => serde_yaml_ng::to_string(&to_json(table))?,
        "xml" => to_xml(table),
        "sql" => to_sql(table, name),
        "md" => to_markdown(table),
        "html" => to_html(table, name),
        other => bail!("can't write tables as {}", other.to_uppercase()),
    };
    let mut f = out.create()?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// Text in whatever encoding Excel or an old app saved it in: UTF-8 (with
/// or without BOM), UTF-16 (BOM), else Windows-1252.
pub fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).context("could not read the file")?;
    Ok(decode_text(&bytes))
}

pub fn decode_text(bytes: &[u8]) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc
            .decode_without_bom_handling(&bytes[bom..])
            .0
            .into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// The separator a CSV actually uses: the candidate that appears the same
/// number of times on every line (outside quotes). Excel in much of Europe
/// writes ';'.
pub fn sniff_delimiter(text: &str) -> u8 {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();
    let count = |line: &str, d: char| {
        let mut quoted = false;
        line.chars()
            .filter(|&c| {
                if c == '"' {
                    quoted = !quoted;
                }
                !quoted && c == d
            })
            .count()
    };
    let mut best = (b',', 0usize);
    for d in [',', ';', '\t', '|'] {
        let counts: Vec<usize> = lines.iter().map(|l| count(l, d)).collect();
        let min = counts.iter().copied().min().unwrap_or(0);
        let consistent = counts.iter().all(|&c| c == counts[0]);
        let score = if consistent { min * 2 } else { min };
        if score > best.1 {
            best = (d as u8, score);
        }
    }
    best.0
}

// ---------------------------------------------------------------- CSV / TSV

fn read_delimited(path: &Path, delim: u8) -> Result<Table> {
    let text = read_text(path)?;
    let delim = if delim == b',' {
        sniff_delimiter(&text)
    } else {
        delim
    };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .has_headers(true)
        .from_reader(text.as_bytes());
    let columns = reader.headers()?.iter().map(str::to_string).collect();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.context("the file has a broken row")?;
        rows.push(record.iter().map(Cell::infer).collect());
    }
    Ok(Table { columns, rows })
}

fn to_delimited(t: &Table, delim: u8) -> Result<String> {
    let mut w = csv::WriterBuilder::new()
        .delimiter(delim)
        .from_writer(Vec::new());
    w.write_record(&t.columns)?;
    for row in &t.rows {
        w.write_record(row.iter().map(Cell::text))?;
    }
    Ok(String::from_utf8(
        w.into_inner().map_err(|e| anyhow!("{e}"))?,
    )?)
}

// ---------------------------------------------------------------- JSON / YAML

fn from_json(v: &Value) -> Result<Table> {
    let rows: &[Value] = match v {
        Value::Array(a) => a,
        Value::Object(o) => {
            // {"data": [...]} style wrappers: use the first array inside.
            if let Some(Value::Array(a)) = o.values().find(|v| v.is_array()) {
                a
            } else {
                // A single record.
                return from_json(&Value::Array(vec![v.clone()]));
            }
        }
        _ => bail!("expected a list of records"),
    };
    if rows.iter().all(Value::is_array) {
        let mut it = rows.iter().filter_map(Value::as_array);
        let columns = it
            .next()
            .map(|h| h.iter().map(|c| Cell::from_json(c).text()).collect())
            .unwrap_or_default();
        let rows = it
            .map(|r| r.iter().map(Cell::from_json).collect())
            .collect();
        return Ok(Table { columns, rows });
    }
    // Nested objects become dotted columns: {"address": {"city": ..}} -> address.city
    let flat: Vec<Value> = rows
        .iter()
        .map(|r| match r {
            Value::Object(_) => {
                let mut m = Map::new();
                flatten("", r, &mut m);
                Value::Object(m)
            }
            other => other.clone(),
        })
        .collect();
    let rows = &flat[..];
    let mut columns: Vec<String> = Vec::new();
    for r in rows {
        if let Value::Object(o) = r {
            for k in o.keys() {
                if !columns.contains(k) {
                    columns.push(k.clone());
                }
            }
        } else if columns.is_empty() {
            columns.push("value".into());
        }
    }
    let rows = rows
        .iter()
        .map(|r| match r {
            Value::Object(o) => columns
                .iter()
                .map(|c| o.get(c).map_or(Cell::Empty, Cell::from_json))
                .collect(),
            scalar => vec![Cell::from_json(scalar)],
        })
        .collect();
    Ok(Table { columns, rows })
}

fn flatten(prefix: &str, v: &Value, out: &mut Map<String, Value>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, child) in o {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, child, out);
            }
        }
        // A list of plain values reads best as "a, b, c".
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => {
            let joined = a
                .iter()
                .map(|x| Cell::from_json(x).text())
                .collect::<Vec<_>>()
                .join(", ");
            out.insert(prefix.to_string(), Value::String(joined));
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

fn to_json(t: &Table) -> Value {
    Value::Array(
        t.rows
            .iter()
            .map(|row| {
                let mut o = Map::new();
                for (c, v) in t.columns.iter().zip(row) {
                    o.insert(c.clone(), v.json());
                }
                Value::Object(o)
            })
            .collect(),
    )
}

// ---------------------------------------------------------------- spreadsheets

fn read_spreadsheet(path: &Path) -> Result<Table> {
    read_sheets(path)?
        .into_iter()
        .next()
        .map(|(_, t)| t)
        .ok_or_else(|| anyhow!("the spreadsheet is empty"))
}

/// Every non-empty sheet, in workbook order.
pub fn read_sheets(path: &Path) -> Result<Vec<(String, Table)>> {
    use calamine::{Data, Reader, open_workbook_auto};
    let mut wb = open_workbook_auto(path).context("could not open the spreadsheet")?;
    let cell = |d: &Data| match d {
        Data::Empty | Data::Error(_) => Cell::Empty,
        Data::Bool(b) => Cell::Bool(*b),
        Data::Int(i) => Cell::Int(*i),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => Cell::Int(*f as i64),
        Data::Float(f) => Cell::Float(*f),
        Data::String(s) => Cell::Text(s.clone()),
        Data::DateTime(dt) => Cell::Text(
            dt.as_datetime()
                .map(|d| {
                    use chrono::Datelike;
                    // Time-only cells sit on Excel's day zero (1899-12-31).
                    if d.year() < 1900 {
                        d.format("%H:%M:%S").to_string()
                    } else {
                        d.format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                            .replace(" 00:00:00", "")
                    }
                })
                .unwrap_or_else(|| dt.as_f64().to_string()),
        ),
        Data::DateTimeIso(s) | Data::DurationIso(s) => Cell::Text(s.clone()),
    };
    let names = wb.sheet_names().to_vec();
    let mut sheets = Vec::new();
    for name in names {
        let Ok(range) = wb.worksheet_range(&name) else {
            continue;
        };
        if range.is_empty() {
            continue;
        }
        let mut rows = range.rows();
        let columns = rows
            .next()
            .map(|r| r.iter().map(|c| cell(c).text()).collect())
            .unwrap_or_default();
        let rows = rows.map(|r| r.iter().map(cell).collect()).collect();
        sheets.push((name, Table { columns, rows }.normalize()));
    }
    if sheets.is_empty() {
        bail!("the spreadsheet is empty");
    }
    Ok(sheets)
}

/// Spreadsheet -> tables: one output per non-empty sheet
/// (`book_Sales.csv`, `book_Costs.csv`), or `book_converted.csv` for one sheet.
pub fn convert_workbook(input: &Path, target: &str) -> Result<Vec<std::path::PathBuf>> {
    let sheets = read_sheets(input)?;
    let single = sheets.len() == 1;
    let mut outputs = Vec::new();
    for (name, table) in sheets {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let suffix = if single {
            "_converted".to_string()
        } else {
            format!("_{}", safe.trim())
        };
        let out = super::output::reserve(input, None, &suffix, target)?;
        write(&table, target, &name, &out)?;
        outputs.push(out.keep());
    }
    Ok(outputs)
}

fn write_xlsx(t: &Table, name: &str, out: &Output) -> Result<()> {
    use rust_xlsxwriter::{Format, Workbook};
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    let sheet_name: String = name
        .chars()
        .filter(|c| !"[]:*?/\\".contains(*c))
        .take(31)
        .collect();
    if !sheet_name.is_empty() {
        let _ = sheet.set_name(sheet_name);
    }
    let bold = Format::new().set_bold();
    for (c, col) in t.columns.iter().enumerate() {
        sheet.write_string_with_format(0, c as u16, col, &bold)?;
    }
    for (r, row) in t.rows.iter().enumerate() {
        let r = r as u32 + 1;
        for (c, v) in row.iter().enumerate() {
            let c = c as u16;
            match v {
                Cell::Empty => {}
                Cell::Bool(b) => {
                    sheet.write_boolean(r, c, *b)?;
                }
                Cell::Int(i) => {
                    sheet.write_number(r, c, *i as f64)?;
                }
                Cell::Float(f) => {
                    sheet.write_number(r, c, *f)?;
                }
                Cell::Text(s) => {
                    sheet.write_string(r, c, s)?;
                }
            }
        }
    }
    sheet.set_freeze_panes(1, 0)?;
    sheet.autofit();
    wb.save(out.path())?;
    Ok(())
}

// ---------------------------------------------------------------- XML

fn read_xml(text: &str) -> Result<Table> {
    use quick_xml::{Reader, XmlVersion, events::Event};
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    // depth 1 = root, 2 = record, 3 = field
    let mut depth = 0usize;
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<(String, String)>> = Vec::new();
    let mut field: Option<String> = None;
    let mut buf = String::new();
    loop {
        match reader.read_event().context("not valid XML")? {
            Event::Start(e) => {
                depth += 1;
                let name = e.local_name().as_ref().to_string();
                if depth == 2 {
                    let mut row = Vec::new();
                    for a in e.attributes().flatten() {
                        let k = a.key.local_name().as_ref().to_string();
                        let v = a
                            .normalized_value(XmlVersion::Implicit1_0)
                            .map(|v| v.into_owned())
                            .unwrap_or_default();
                        row.push((k, v));
                    }
                    rows.push(row);
                } else if depth == 3 {
                    field = Some(name);
                    buf.clear();
                }
            }
            Event::Empty(e) if depth == 1 => {
                let mut row = Vec::new();
                for a in e.attributes().flatten() {
                    let k = a.key.local_name().as_ref().to_string();
                    let v = a
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map(|v| v.into_owned())
                        .unwrap_or_default();
                    row.push((k, v));
                }
                rows.push(row);
            }
            Event::Empty(e) if depth == 2 => {
                let name = e.local_name().as_ref().to_string();
                if let Some(row) = rows.last_mut() {
                    row.push((name, String::new()));
                }
            }
            Event::Text(t) if depth == 3 => buf.push_str(&t.xml_content(XmlVersion::Implicit1_0)),
            Event::GeneralRef(r) if depth == 3 => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    buf.push(c);
                } else {
                    buf.push_str(match r.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Event::CData(t) if depth == 3 => buf.push_str(&t.into_inner()),
            Event::End(_) => {
                if depth == 3
                    && let (Some(name), Some(row)) = (field.take(), rows.last_mut())
                {
                    row.push((name, std::mem::take(&mut buf)));
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    for row in &rows {
        for (k, _) in row {
            if !columns.contains(k) {
                columns.push(k.clone());
            }
        }
    }
    let rows = rows
        .into_iter()
        .map(|row| {
            columns
                .iter()
                .map(|c| {
                    row.iter()
                        .find(|(k, _)| k == c)
                        .map_or(Cell::Empty, |(_, v)| Cell::infer(v))
                })
                .collect()
        })
        .collect();
    Ok(Table { columns, rows })
}

fn xml_name(s: &str) -> String {
    let mut n: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if n.is_empty() || !n.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        n.insert(0, '_');
    }
    n
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn to_xml(t: &Table) -> String {
    let names: Vec<String> = t.columns.iter().map(|c| xml_name(c)).collect();
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rows>\n");
    for row in &t.rows {
        s.push_str("  <row>\n");
        for (n, v) in names.iter().zip(row) {
            if *v == Cell::Empty {
                s.push_str(&format!("    <{n}/>\n"));
            } else {
                s.push_str(&format!("    <{n}>{}</{n}>\n", xml_escape(&v.text())));
            }
        }
        s.push_str("  </row>\n");
    }
    s.push_str("</rows>\n");
    s
}

// ---------------------------------------------------------------- SQL

fn sql_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn to_sql(t: &Table, name: &str) -> String {
    let table = sql_ident(name);
    let types: Vec<&str> = (0..t.columns.len())
        .map(|c| {
            let cells = t.rows.iter().map(|r| &r[c]).filter(|v| **v != Cell::Empty);
            let mut ty = "INTEGER";
            for v in cells {
                match v {
                    Cell::Int(_) | Cell::Bool(_) => {}
                    Cell::Float(_) if ty != "TEXT" => ty = "REAL",
                    _ => {
                        ty = "TEXT";
                        break;
                    }
                }
            }
            ty
        })
        .collect();
    let cols: Vec<String> = t.columns.iter().map(|c| sql_ident(c)).collect();
    let mut s = format!(
        "CREATE TABLE {table} (\n{}\n);\n\n",
        cols.iter()
            .zip(&types)
            .map(|(c, ty)| format!("  {c} {ty}"))
            .collect::<Vec<_>>()
            .join(",\n")
    );
    for row in &t.rows {
        let vals: Vec<String> = row
            .iter()
            .map(|v| match v {
                Cell::Empty => "NULL".into(),
                Cell::Bool(b) => if *b { "1" } else { "0" }.into(),
                Cell::Int(i) => i.to_string(),
                Cell::Float(f) => f.to_string(),
                Cell::Text(x) => format!("'{}'", x.replace('\'', "''")),
            })
            .collect();
        s.push_str(&format!(
            "INSERT INTO {table} ({}) VALUES ({});\n",
            cols.join(", "),
            vals.join(", ")
        ));
    }
    s
}

/// Reads `INSERT INTO t (a, b) VALUES (...), (...);` statements.
fn read_sql(text: &str) -> Result<Table> {
    let mut columns: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(found) = lower[pos..].find("insert into") {
        let start = pos + found;
        let values_at = lower[start..]
            .find("values")
            .map(|v| start + v)
            .ok_or_else(|| anyhow!("INSERT without VALUES"))?;
        let head = &text[start..values_at];
        if columns.is_empty()
            && let (Some(a), Some(b)) = (head.find('('), head.rfind(')'))
        {
            columns = head[a + 1..b]
                .split(',')
                .map(|c| c.trim().trim_matches(['"', '`', '[', ']']).to_string())
                .collect();
        }
        let (tuples, end) = parse_tuples(&text[values_at + 6..]);
        rows.extend(tuples);
        pos = values_at + 6 + end;
    }
    if rows.is_empty() {
        bail!("no INSERT statements found");
    }
    Ok(Table { columns, rows })
}

/// Parse `(1, 'a'), (2, 'b');` returning rows and bytes consumed.
fn parse_tuples(s: &str) -> (Vec<Vec<Cell>>, usize) {
    let mut rows = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut depth = 0;
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut i = 0;
    let finish = |cur: &mut String, was_quoted: &mut bool, row: &mut Vec<Cell>| {
        let v = cur.trim();
        row.push(if *was_quoted {
            Cell::Text(cur.clone())
        } else if v.eq_ignore_ascii_case("null") || v.is_empty() {
            Cell::Empty
        } else {
            Cell::infer(v)
        });
        cur.clear();
        *was_quoted = false;
    };
    while i < chars.len() {
        let (at, c) = chars[i];
        if quoted {
            if c == '\'' {
                if chars.get(i + 1).map(|x| x.1) == Some('\'') {
                    cur.push('\'');
                    i += 1;
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '\'' => {
                    quoted = true;
                    was_quoted = true;
                    cur.clear();
                }
                '(' => depth += 1,
                ')' if depth > 0 => {
                    depth -= 1;
                    finish(&mut cur, &mut was_quoted, &mut row);
                    rows.push(std::mem::take(&mut row));
                }
                ',' if depth > 0 => finish(&mut cur, &mut was_quoted, &mut row),
                ';' if depth == 0 => return (rows, at + 1),
                _ if depth > 0 => cur.push(c),
                _ => {}
            }
        }
        i += 1;
    }
    (rows, s.len())
}

// ---------------------------------------------------------------- Markdown / HTML

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', "<br>")
}

fn to_markdown(t: &Table) -> String {
    let mut s = format!(
        "| {} |\n|{}|\n",
        t.columns
            .iter()
            .map(|c| md_cell(c))
            .collect::<Vec<_>>()
            .join(" | "),
        t.columns
            .iter()
            .map(|_| " --- ")
            .collect::<Vec<_>>()
            .join("|")
    );
    for row in &t.rows {
        s.push_str(&format!(
            "| {} |\n",
            row.iter()
                .map(|v| md_cell(&v.text()))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    s
}

fn read_markdown(text: &str) -> Result<Table> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .collect();
    if lines.len() < 2 {
        bail!("no Markdown table found");
    }
    let split = |l: &str| -> Vec<String> {
        let inner = l.trim_matches('|');
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut esc = false;
        for c in inner.chars() {
            if esc {
                cur.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '|' {
                cells.push(cur.trim().to_string());
                cur.clear();
            } else {
                cur.push(c);
            }
        }
        cells.push(cur.trim().to_string());
        cells
    };
    let columns = split(lines[0]);
    let rows = lines[2..]
        .iter()
        .map(|l| {
            split(l)
                .iter()
                .map(|c| Cell::infer(&c.replace("<br>", "\n")))
                .collect()
        })
        .collect();
    Ok(Table { columns, rows })
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn to_html(t: &Table, title: &str) -> String {
    let mut s = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\n<style>\
body{{font:14px -apple-system,Segoe UI,sans-serif;margin:24px}}\
table{{border-collapse:collapse}}th,td{{border:1px solid #ddd;padding:6px 10px;text-align:left}}\
th{{background:#f4f4f6}}</style></head><body>\n<table>\n<thead><tr>",
        html_escape(title)
    );
    for c in &t.columns {
        s.push_str(&format!("<th>{}</th>", html_escape(c)));
    }
    s.push_str("</tr></thead>\n<tbody>\n");
    for row in &t.rows {
        s.push_str("<tr>");
        for v in row {
            s.push_str(&format!("<td>{}</td>", html_escape(&v.text())));
        }
        s.push_str("</tr>\n");
    }
    s.push_str("</tbody>\n</table>\n</body></html>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{output, temp::TempDir};

    fn sample() -> Table {
        Table {
            columns: vec!["id".into(), "name".into(), "price".into(), "zip".into()],
            rows: vec![
                vec![
                    Cell::Int(1),
                    Cell::Text("Ann, \"A\"".into()),
                    Cell::Float(2.5),
                    Cell::Text("007".into()),
                ],
                vec![
                    Cell::Int(2),
                    Cell::Text("Bo|b".into()),
                    Cell::Empty,
                    Cell::Text("x'y".into()),
                ],
            ],
        }
    }

    #[test]
    fn infers_only_exact_numbers() {
        assert_eq!(Cell::infer("42"), Cell::Int(42));
        assert_eq!(Cell::infer("007"), Cell::Text("007".into()));
        assert_eq!(Cell::infer("2.5"), Cell::Float(2.5));
        assert_eq!(Cell::infer("1.50"), Cell::Text("1.50".into()));
        assert_eq!(Cell::infer(""), Cell::Empty);
    }

    #[test]
    fn every_format_round_trips_through_the_table() {
        let dir = TempDir::new("data-test").unwrap();
        let src = dir.join("items.csv");
        std::fs::write(&src, "x").unwrap();
        let readable = ["csv", "tsv", "json", "yaml", "xml", "sql", "md", "xlsx"];
        for target in readable {
            let out = output::reserve(&src, None, "_converted", target).unwrap();
            write(&sample(), target, "items", &out).unwrap();
            let path = out.keep();
            let back = read(&path).unwrap_or_else(|e| panic!("{target}: {e}"));
            assert_eq!(back.columns, sample().columns, "{target} columns");
            assert_eq!(back.rows.len(), 2, "{target} rows");
            assert_eq!(back.rows[0][0], Cell::Int(1), "{target} id");
            assert_eq!(back.rows[0][1].text(), "Ann, \"A\"", "{target} quoting");
            assert_eq!(back.rows[1][1].text(), "Bo|b", "{target} pipe");
            assert_eq!(back.rows[0][3].text(), "007", "{target} leading zero");
            assert_eq!(back.rows[1][3].text(), "x'y", "{target} apostrophe");
        }
    }

    #[test]
    fn reads_wrapped_json_and_arrays_of_arrays() {
        let t = from_json(&serde_json::json!({"data": [{"a": 1}, {"a": 2, "b": "x"}]})).unwrap();
        assert_eq!(t.columns, ["a", "b"]);
        let t = from_json(&serde_json::json!([["a", "b"], [1, 2]])).unwrap();
        assert_eq!(t.rows, vec![vec![Cell::Int(1), Cell::Int(2)]]);
    }

    #[test]
    fn decodes_windows_text_and_semicolon_csv() {
        assert_eq!(decode_text(b"caf\xe9"), "café");
        assert_eq!(decode_text(b"\xff\xfeh\x00i\x00"), "hi");
        assert_eq!(sniff_delimiter("name;price\n\"a;b\";1,5\nc;2,0\n"), b';');
        assert_eq!(sniff_delimiter("a,b,c\n1,2,3\n"), b',');
        assert_eq!(sniff_delimiter("a\tb\n1\t2\n"), b'\t');
        let dir = TempDir::new("csv-eu").unwrap();
        let p = dir.join("eu.csv");
        std::fs::write(&p, b"Name;Stadt\nJ\xfcrgen;K\xf6ln\n").unwrap();
        let t = read(&p).unwrap();
        assert_eq!(t.columns, ["Name", "Stadt"]);
        assert_eq!(t.rows[0][1].text(), "Köln");
    }

    #[test]
    fn workbook_sheets_become_separate_files() {
        use rust_xlsxwriter::Workbook;
        let dir = TempDir::new("sheets").unwrap();
        let path = dir.join("book.xlsx");
        let mut wb = Workbook::new();
        for (name, v) in [("Sales", 1.0), ("Costs", 2.0)] {
            let s = wb.add_worksheet();
            s.set_name(name).unwrap();
            s.write_string(0, 0, "x").unwrap();
            s.write_number(1, 0, v).unwrap();
        }
        wb.add_worksheet(); // empty sheet is skipped
        wb.save(&path).unwrap();
        let outs = convert_workbook(&path, "csv").unwrap();
        let names: Vec<_> = outs
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["book_Sales.csv", "book_Costs.csv"]);
        assert_eq!(std::fs::read_to_string(&outs[1]).unwrap(), "x\n2\n");
    }

    #[test]
    fn flattens_nested_json_in_original_order() {
        let t = from_json(&serde_json::json!([
            {"name": "Ann", "address": {"city": "Pune", "zip": "411001"}, "tags": ["a", "b"]},
            {"name": "Bo", "address": {"city": "Goa"}}
        ]))
        .unwrap();
        assert_eq!(t.columns, ["name", "address.city", "address.zip", "tags"]);
        assert_eq!(t.rows[0][3].text(), "a, b");
        assert_eq!(t.rows[1][2], Cell::Empty);
    }

    #[test]
    fn reads_multi_row_inserts() {
        let t = read_sql("INSERT INTO t (a, b) VALUES (1, 'x, y'), (2, NULL);").unwrap();
        assert_eq!(t.columns, ["a", "b"]);
        assert_eq!(t.rows[0][1], Cell::Text("x, y".into()));
        assert_eq!(t.rows[1][1], Cell::Empty);
    }
}

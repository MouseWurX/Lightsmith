// data-query.js and charts.js: the query_data tool ("Let Bob ask questions of data files") and the make_chart tool
// ("Let Bob draw charts from data"), More tools, both off by default. Ported: the file checks (fileProblem), the CSV
// reader (the delimiter sniffed, RFC 4180 quotes, column names SQL can use, numbers read as numbers), the read-only
// SQL check, the look at a CSV (its columns and first rows, as the table Node prints), and charts from a CSV's first
// rows or a table given in the call (the Mermaid text, saved in the painter folder as saveDiagram does).
//
// Not ported yet, answered Unsupported by name: SQL itself (Node runs it on its own SQLite, node:sqlite), so a SQLite
// database file, an `ask` with SQL and a chart with SQL wait for it. The chart's event for the chat window is the
// agent's to send (run_tools returns the words only).

use super::calc::{js_number, round_sig};
use super::run_tools::{is_inside, is_sensitive};
use super::{unsupported, Built, Env};
use crate::js;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MAX_CSV: u64 = 100 * 1024 * 1024;
pub const MAX_ROWS: usize = 200;
pub const MAX_POINTS: usize = 60;
const DATA_OFF: &str = "Asking questions of data files is off. It's in Settings, How Bob works, 🧰 More tools: \"Let Bob ask questions of data files\".";
const CHART_OFF: &str = "Drawing charts from data is off. It's in Settings, How Bob works, 🧰 More tools: \"Let Bob draw charts from data\".";

/// One value as SQLite gives it back: nothing, a number or text.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Num(f64),
    Text(String),
}

/// A row: its columns in order.
pub type Row = Vec<(String, Cell)>;

fn get<'a>(r: &'a Row, k: &str) -> Option<&'a Cell> {
    r.iter().find(|(c, _)| c == k).map(|(_, v)| v)
}

// ---------------------------------------------------------------- CSV

/// sniffDelimiter: the most common of , tab ; | in the first line with words (a comma when none is there).
pub fn sniff_delimiter(head: &str) -> char {
    let line = head.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).find(|l| !js::trim(l).is_empty()).unwrap_or("");
    let mut counts: Vec<(char, usize)> = [',', '\t', ';', '|'].iter().map(|d| (*d, line.matches(*d).count())).collect();
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    if counts[0].1 > 0 {
        counts[0].0
    } else {
        ','
    }
}

/// parseCsv: RFC 4180, quoted fields, "" inside quotes, line breaks inside quotes; blank lines left out.
pub fn parse_csv(text: &str, delim: Option<char>) -> Vec<Vec<String>> {
    let delim = delim.unwrap_or_else(|| sniff_delimiter(text));
    let s: Vec<char> = text.strip_prefix('\u{feff}').unwrap_or(text).chars().collect();
    let mut rows = vec![];
    let mut row: Vec<String> = vec![];
    let mut field = String::new();
    let mut q = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if q {
            if c == '"' {
                if s.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    q = false;
                }
            } else {
                field.push(c);
            }
            i += 1;
            continue;
        }
        if c == '"' && field.is_empty() {
            q = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && s.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            if row.len() > 1 || !row[0].is_empty() {
                rows.push(std::mem::take(&mut row));
            }
            row.clear();
        } else {
            field.push(c);
        }
        i += 1;
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// columnNames: names SQL can use (letters, digits and _, no repeats): "Unit price" is unit_price.
pub fn column_names(head: &[String]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = vec![];
    head.iter()
        .enumerate()
        .map(|(i, h)| {
            let low = js::trim(h).to_lowercase();
            let mut n = String::new();
            let mut gap = false;
            for c in low.chars() {
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    if gap && !n.is_empty() {
                        n.push('_');
                    }
                    gap = false;
                    n.push(c);
                } else {
                    gap = true;
                }
            }
            // ^_+ and _+$ taken off: a leading run never got its _, a trailing run never gets one.
            let mut n = if n.is_empty() { format!("col{}", i + 1) } else { n };
            if n.starts_with(|c: char| c.is_ascii_digit()) {
                n = format!("c_{n}");
            }
            let k = match seen.iter_mut().find(|(s, _)| *s == n) {
                Some((_, k)) => {
                    *k += 1;
                    *k - 1
                }
                None => {
                    seen.push((n.clone(), 1));
                    0
                }
            };
            if k > 0 {
                format!("{n}_{}", k + 1)
            } else {
                n
            }
        })
        .collect()
}

/// The NUM pattern: -?(\d{1,3}(,\d{3})+|\d+)(\.\d+)?(e[+-]?\d+)?
fn looks_numeric(t: &str) -> bool {
    let re = regex::Regex::new(r"^(?i)-?(?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?$").expect("a valid pattern");
    re.is_match(t)
}

/// asValue: a number when it reads as one (a $ in front and thousands commas allowed), nothing when empty.
pub fn as_value(v: &str) -> Cell {
    let t = js::trim(v);
    let t = t.strip_prefix('$').unwrap_or(t);
    if t.is_empty() {
        return Cell::Null;
    }
    if looks_numeric(t) {
        let n = js::str_number(&t.replace(',', ""));
        if n.is_finite() {
            return Cell::Num(n);
        }
    }
    Cell::Text(v.to_string())
}

/// table: rows as "a | b" lines under their headings, at most `max` of them.
pub fn table(rows: &[Row], max: usize) -> String {
    if rows.is_empty() {
        return "(no rows)".into();
    }
    let cols: Vec<&String> = rows[0].iter().map(|(c, _)| c).collect();
    let cell = |v: Option<&Cell>| match v {
        None | Some(Cell::Null) => String::new(),
        Some(Cell::Num(n)) => js_number(round_sig(*n, 12)),
        Some(Cell::Text(t)) => js::slice(&squash(t), 80),
    };
    let mut lines = vec![cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(" | "), cols.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")];
    for r in rows.iter().take(max) {
        lines.push(cols.iter().map(|c| cell(get(r, c))).collect::<Vec<_>>().join(" | "));
    }
    let more = if rows.len() > max { format!("\n[{} more rows not shown; add LIMIT or a WHERE]", rows.len() - max) } else { String::new() };
    format!("{}{more}", lines.join("\n"))
}

/// .replace(/\s+/g, ' ')
fn squash(t: &str) -> String {
    let mut out = String::new();
    let mut sp = false;
    for c in t.chars() {
        if js::is_js_space(c) {
            if !sp {
                out.push(' ');
            }
            sp = true;
        } else {
            out.push(c);
            sp = false;
        }
    }
    out
}

/// readOnlySql: one SELECT (or WITH or VALUES), nothing that changes or attaches.
pub fn read_only_sql(sql: Option<&Value>) -> Result<String, String> {
    let s = js::trim(&js::string_or_empty(sql)).to_string();
    let s = regex::Regex::new(r";[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*$").unwrap().replace(&s, "").into_owned();
    if s.is_empty() {
        return Err("There was no question (SQL) to ask.".into());
    }
    if js::len16(&s) > 5000 {
        return Err("That query is too long (5,000 characters at most).".into());
    }
    let bare = regex::Regex::new(r"'(?:[^']|'')*'").unwrap().replace_all(&s, "''");
    let bare = regex::Regex::new(r#""(?:[^"]|"")*""#).unwrap().replace_all(&bare, "\"\"");
    let bare = regex::Regex::new(r"(?s)--[^\n]*|/\*.*?\*/").unwrap().replace_all(&bare, " ").into_owned();
    if bare.contains(';') {
        return Err("One query at a time, please.".into());
    }
    if !regex::Regex::new(r"^(?i)[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*(?:select|with|values)(?-u:\b)").unwrap().is_match(&bare) {
        return Err("Only SELECT queries: this tool only reads.".into());
    }
    if regex::Regex::new(r"(?i)(?-u:\b)(?:attach|detach|pragma|insert|update|delete|replace\s+into|create|drop|alter|vacuum|reindex|load_extension|readfile|writefile|fts3_tokenizer)(?-u:\b)").unwrap().is_match(&bare) {
        return Err("That query would do more than read, so I won't run it.".into());
    }
    Ok(s)
}

// ---------------------------------------------------------------- the file

fn is_db(f: &str) -> bool {
    let l = f.to_lowercase();
    [".db", ".sqlite", ".sqlite3", ".db3"].iter().any(|e| l.ends_with(e))
}
fn is_csv(f: &str) -> bool {
    let l = f.to_lowercase();
    [".csv", ".tsv", ".tab", ".txt"].iter().any(|e| l.ends_with(e))
}

/// path.basename.
fn base(p: &str) -> String {
    let t = p.trim_end_matches(['/', '\\']);
    t.rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// fileProblem: why a file can't be asked ('' when it can).
pub fn file_problem(env: &Env, file: Option<&Value>) -> Built<String> {
    let given = js::string_or_empty(file);
    if given.is_empty() || !js::is_abs(&given) {
        return Ok("Give the full path to the file.".into());
    }
    let f = js::resolve(Path::new(&given));
    let shown = js::ps(&f);
    if !js::exists(&f) {
        return Ok(format!("There's no file at {shown}."));
    }
    let roots: Vec<PathBuf> = env.cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    if !roots.iter().any(|r| is_inside(r, &f)) {
        return Ok(format!("I'm not allowed to read {shown}."));
    }
    let cfg_dir = |k: &str| env.cfg.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from);
    let mut own: Vec<PathBuf> = env.machine.as_ref().map(|m| m.app_dir.clone()).into_iter().collect();
    own.extend(["dataDir", "agentDir", "innDir"].iter().filter_map(|k| cfg_dir(k)));
    if own.iter().any(|d| is_inside(d, &f)) {
        return Ok("That's one of my own files, which I never open as data.".into());
    }
    if !is_db(&shown) && !is_csv(&shown) {
        return Ok("I ask questions of CSV and TSV files and SQLite databases (.db, .sqlite). For Excel, save it as CSV first, or use \"Read and search documents\".".into());
    }
    if !is_db(&shown) && is_sensitive(env, &f)? {
        return Ok("That file holds keys or passwords, so it stays off-limits to me.".into());
    }
    Ok(String::new())
}

/// A CSV as the table "data": its column names, headings and rows (csvDatabase).
pub struct Csv {
    pub cols: Vec<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
}

/// openData for a CSV file (a database file is not ported yet).
fn open_csv(path: &Path) -> Built<Result<Csv, String>> {
    let shown = js::ps(path);
    if is_db(&shown) {
        return unsupported("SQLite database files (node:sqlite)");
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > MAX_CSV {
        return Ok(Err(format!("That file is {} MB; I take CSV files up to 100 MB.", js::round(size as f64 / 1048576.0))));
    }
    let text = match std::fs::read(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return Ok(Err(e.to_string())),
    };
    let grid = parse_csv(&text, None);
    if grid.is_empty() {
        return Ok(Err("That file has no rows.".into()));
    }
    let cols = column_names(&grid[0]);
    let rows = grid[1..].iter().map(|r| cols.iter().enumerate().map(|(i, c)| (c.clone(), as_value(r.get(i).map(String::as_str).unwrap_or("")))).collect()).collect();
    Ok(Ok(Csv { cols, headers: grid[0].clone(), rows }))
}

/// toLocaleString('en') for a count.
fn count_text(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// dataTool's run.
pub fn query(env: &Env, args: &Value, on: bool) -> Built<Result<String, String>> {
    if !on {
        return Ok(Ok(DATA_OFF.into()));
    }
    let file = args.get("file");
    let problem = file_problem(env, file)?;
    if !problem.is_empty() {
        return Ok(Ok(problem));
    }
    let path = js::resolve(Path::new(&js::string(file)));
    let sql = args.get("sql");
    if args.get("action") == Some(&Value::String("ask".into())) && js::truthy(sql) {
        if let Err(e) = read_only_sql(sql) {
            return Ok(Err(e));
        }
        return unsupported("SQL on a data file (node:sqlite)");
    }
    let d = match open_csv(&path)? {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    let named: Vec<String> = d.cols.iter().enumerate().map(|(i, c)| {
        let h = d.headers.get(i).cloned().unwrap_or_else(|| "undefined".into());
        if *c == h {
            c.clone()
        } else {
            format!("{c} = \"{}\"", js::slice(&h, 40))
        }
    }).collect();
    let sample: Vec<Row> = d.rows.iter().take(5).cloned().collect();
    Ok(Ok(format!("CSV with {} rows. Table: data. Columns (SQL name = heading): {}.\nFirst rows:\n{}", count_text(d.rows.len()), named.join(", "), table(&sample, MAX_ROWS))))
}

pub fn query_summary(args: &Value) -> String {
    let action = if args.get("action") == Some(&Value::String("ask".into())) { js::slice(&js::string_or_empty(args.get("sql")), 80) } else { "look".into() };
    format!("data: {} {action}", base(&js::string_or_empty(args.get("file"))))
}

// ---------------------------------------------------------------- charts

/// num: a number from a cell ($, commas, % and spaces taken out), or None.
fn num(v: Option<&Cell>) -> Option<f64> {
    let n = match v {
        Some(Cell::Num(n)) => *n,
        Some(Cell::Text(t)) => js::str_number(&t.chars().filter(|c| !matches!(c, '$' | ',' | '%') && !js::is_js_space(*c)).collect::<String>()),
        None | Some(Cell::Null) => 0.0,
    };
    n.is_finite().then_some(n)
}

fn cell_text(v: Option<&Cell>) -> String {
    match v {
        None | Some(Cell::Null) => String::new(),
        Some(Cell::Num(n)) => js_number(*n),
        Some(Cell::Text(t)) => t.clone(),
    }
}

/// label: a point's name, without quotes, line breaks or brackets.
fn label(v: Option<&Cell>) -> String {
    let t: String = cell_text(v).chars().map(|c| if matches!(c, '"' | '\n' | '\r' | '[' | ']') { ' ' } else { c }).collect();
    let t = js::slice(js::trim(&t), 40);
    if t.is_empty() {
        "(blank)".into()
    } else {
        t
    }
}

/// chartSource: the rows as Mermaid's xychart or pie.
pub fn chart_source(rows: &[Row], x: Option<&str>, ys: &[String], kind: &str, title: &str) -> Result<String, String> {
    if rows.is_empty() {
        return Err("There are no rows to draw.".into());
    }
    let cols: Vec<String> = rows[0].iter().map(|(c, _)| c.clone()).collect();
    let xc = x.filter(|x| !x.is_empty() && cols.iter().any(|c| c == x)).map(str::to_string).unwrap_or_else(|| cols[0].clone());
    let mut yc: Vec<String> = if !ys.is_empty() {
        ys.iter().filter(|c| cols.contains(c)).cloned().collect()
    } else {
        cols.iter().filter(|c| **c != xc && rows.iter().any(|r| num(get(r, c)).is_some())).cloned().collect()
    };
    yc.truncate(if kind == "pie" { 1 } else { 4 });
    if yc.is_empty() {
        return Err(format!("No number column to draw. Columns: {}.", cols.join(", ")));
    }
    let pts = &rows[..rows.len().min(MAX_POINTS)];
    let t = js::slice(&title.replace('"', "'"), 80);
    if kind == "pie" {
        let parts: Vec<(String, f64)> = pts.iter().map(|r| (label(get(r, &xc)), num(get(r, &yc[0])))).filter_map(|(l, v)| v.filter(|v| *v > 0.0).map(|v| (l, v))).collect();
        if parts.is_empty() {
            return Err("A pie chart needs numbers above zero.".into());
        }
        return Ok(format!("pie title {t}\n{}", parts.iter().map(|(l, v)| format!("  \"{l}\" : {}", js_number(*v))).collect::<Vec<_>>().join("\n")));
    }
    let y_name = js::slice(&(if yc.len() == 1 { yc[0].clone() } else { String::new() }).replace('"', "'"), 40);
    let mut lines = vec!["xychart-beta".to_string(), format!("  title \"{t}\""), format!("  x-axis [{}]", pts.iter().map(|r| format!("\"{}\"", label(get(r, &xc)))).collect::<Vec<_>>().join(", "))];
    if !y_name.is_empty() {
        lines.push(format!("  y-axis \"{y_name}\""));
    }
    for c in &yc {
        lines.push(format!("  {} [{}]", if kind == "line" { "line" } else { "bar" }, pts.iter().map(|r| js_number(num(get(r, c)).unwrap_or(0.0))).collect::<Vec<_>>().join(", ")));
    }
    Ok(lines.join("\n"))
}

/// rowsFromText: a table given in the call, as CSV or TSV lines or a Markdown table.
pub fn rows_from_text(text: &str) -> Result<Vec<Row>, String> {
    let s = js::trim(text);
    let pipe = |l: &&str| l.trim_start_matches(js::is_js_space).starts_with('|');
    let md: Vec<&str> = s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(pipe).collect();
    let rule = regex::Regex::new(r"^[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*\|?[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*:?-{2,}").unwrap();
    let ends = regex::Regex::new(r"^[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*\||\|[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*$").unwrap();
    let grid: Vec<Vec<String>> = if md.len() >= 2 {
        md.iter().filter(|l| !rule.is_match(l)).map(|l| ends.replace_all(l, "").split('|').map(|c| js::trim(c).to_string()).collect()).collect()
    } else {
        parse_csv(s, None)
    };
    if grid.len() < 2 {
        return Err("The table needs a heading row and at least one row of numbers.".into());
    }
    let cols = column_names(&grid[0]);
    Ok(grid[1..].iter().map(|r| cols.iter().enumerate().map(|(i, c)| (c.clone(), Cell::Text(r.get(i).cloned().unwrap_or_default()))).collect()).collect())
}

/// diagram.js slug.
fn slug(t: &str) -> String {
    let low = t.to_lowercase();
    let mut out = String::new();
    let mut gap = false;
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    let s = js::slice(&out, 40);
    if s.is_empty() {
        "diagram".into()
    } else {
        s
    }
}

/// saveDiagram: the chart's text in the painter folder, as a .mmd file. (file, name)
fn save_diagram(env: &Env, title: &str, source: &str, today: &str) -> Result<(PathBuf, String), String> {
    let dir = PathBuf::from(env.cfg.get("painterDir").and_then(Value::as_str).unwrap_or(""));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let hex: String = super::live::random_bytes(3).iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("{today}-{}-{hex}.mmd", slug(if title.is_empty() { "diagram" } else { title }));
    let file = dir.join(&name);
    let head = js::slice(&(if title.is_empty() { "Diagram".to_string() } else { title.to_string() }).replace('\n', " "), 120);
    std::fs::write(&file, format!("%% {head}\n{source}\n")).map_err(|e| e.to_string())?;
    Ok((file, name))
}

/// chartTool's run. `now` (milliseconds) gives the day the file name starts with, in UTC as Node's toISOString. The
/// chart goes to the chat as a diagram event (ctx.emit?.()), where there is a chat.
pub fn chart(env: &Env, args: &Value, on: bool, now: i64, emit: Option<&dyn Fn(Value)>) -> Built<Result<String, String>> {
    let today = js::slice(&js::iso_time(now as f64), 10);
    if !on {
        return Ok(Ok(CHART_OFF.into()));
    }
    let file = args.get("file").filter(|v| js::truthy(Some(v)));
    let rows = if let Some(f) = file {
        let problem = file_problem(env, Some(f))?;
        if !problem.is_empty() {
            return Ok(Ok(problem));
        }
        let d = match open_csv(&js::resolve(Path::new(&js::string(Some(f)))))? {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        if js::truthy(args.get("sql")) {
            if let Err(e) = read_only_sql(args.get("sql")) {
                return Ok(Err(e));
            }
            return unsupported("SQL on a data file (node:sqlite)");
        }
        d.rows.into_iter().take(MAX_POINTS).collect::<Vec<_>>()
    } else if js::truthy(args.get("table")) {
        match rows_from_text(&js::string(args.get("table"))) {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        }
    } else {
        return Ok(Ok("Give a file or a table of numbers to draw.".into()));
    };
    let norm = |c: &str| if c.is_empty() { String::new() } else { column_names(&[c.to_string()]).remove(0) };
    let x = args.get("x").filter(|v| js::truthy(Some(v))).map(|v| norm(&js::string(Some(v))));
    let ys: Vec<String> = match args.get("y") {
        Some(Value::Array(a)) => a.iter().map(|v| if js::truthy(Some(v)) { norm(&js::string(Some(v))) } else { String::new() }).collect(),
        Some(v) if js::truthy(Some(v)) => vec![norm(&js::string(Some(v)))],
        _ => vec![],
    };
    let k = args.get("kind").and_then(Value::as_str).filter(|k| matches!(*k, "bar" | "line" | "pie")).unwrap_or("bar");
    let given_title = args.get("title").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
    let title = given_title.clone().unwrap_or_else(|| file.map(|f| base(&js::string(Some(f)))).unwrap_or_else(|| "Chart".into()));
    let source = match chart_source(&rows, x.as_deref(), &ys, k, &title) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    let t = js::slice(&given_title.unwrap_or_else(|| "Chart".into()), 80);
    let (saved, name) = match save_diagram(env, &t, &source, &today) {
        Ok(x) => x,
        Err(e) => return Ok(Err(e)),
    };
    if let Some(emit) = emit {
        emit(json!({ "type": "diagram", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": js::ps(&saved), "title": t }));
    }
    let n = rows.len().min(MAX_POINTS);
    let more = if rows.len() > MAX_POINTS { format!(" (the first {MAX_POINTS} of {}; group or filter with sql for fewer)", rows.len()) } else { String::new() };
    Ok(Ok(format!("Drew the {k} chart \"{t}\" from {n} row{}{more}. It shows in the chat with a Save as card (PNG, SVG or PDF). Say so in one line; don't list the numbers again unless asked.", if rows.len() == 1 { "" } else { "s" })))
}

pub fn chart_summary(args: &Value) -> String {
    let kind = if js::truthy(args.get("kind")) { js::string(args.get("kind")) } else { "bar".into() };
    let title = if js::truthy(args.get("title")) { format!(" {}", js::slice(&js::string(args.get("title")), 60)) } else { String::new() };
    format!("chart: {kind}{title}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn csv_is_read_as_bob_reads_it() {
        assert_eq!(sniff_delimiter("\n a;b;c,d\n"), ';');
        assert_eq!(sniff_delimiter("abc"), ',');
        assert_eq!(parse_csv("\u{feff}a,b\r\n\"x, y\",\"say \"\"hi\"\"\"\n\n1,2", None), vec![strs(&["a", "b"]), strs(&["x, y", "say \"hi\""]), strs(&["1", "2"])]);
        assert_eq!(parse_csv("a\tb\nc\t\"d\ne\"", None), vec![strs(&["a", "b"]), strs(&["c", "d\ne"])]);
        assert_eq!(column_names(&strs(&["Unit price", "Unit price", "", "2024", "__x__", "Ünit"])), strs(&["unit_price", "unit_price_2", "col3", "c_2024", "x", "nit"]));
        assert_eq!(as_value(" $1,234.50 "), Cell::Num(1234.5));
        assert_eq!(as_value("1,23"), Cell::Text("1,23".into()));
        assert_eq!(as_value(" "), Cell::Null);
        assert_eq!(as_value("1e3"), Cell::Num(1000.0));
        let rows: Vec<Row> = vec![vec![("a".into(), Cell::Num(0.1 + 0.2)), ("b".into(), Cell::Text("x  y".into()))], vec![("a".into(), Cell::Null)]];
        assert_eq!(table(&rows, 200), "a | b\n--- | ---\n0.3 | x y\n | ");
        assert_eq!(table(&rows, 1), "a | b\n--- | ---\n0.3 | x y\n[1 more rows not shown; add LIMIT or a WHERE]");
    }

    #[test]
    fn only_one_select_goes_through() {
        let q = |s: &str| read_only_sql(Some(&Value::String(s.into())));
        assert_eq!(q(" SELECT 1; "), Ok("SELECT 1".into()));
        assert_eq!(q(""), Err("There was no question (SQL) to ask.".into()));
        assert_eq!(q("select 1; select 2"), Err("One query at a time, please.".into()));
        assert_eq!(q("select ';' -- ;"), Ok("select ';' -- ".into()));
        assert_eq!(q("delete from data"), Err("Only SELECT queries: this tool only reads.".into()));
        assert_eq!(q("select * from data where x = (delete)"), Err("That query would do more than read, so I won't run it.".into()));
        assert_eq!(q("select 'drop table'"), Ok("select 'drop table'".into()));
    }

    #[test]
    fn charts_come_out_as_mermaid_text() {
        let rows = rows_from_text("| Month | Sales | Cost |\n|---|---|---|\n| Jan | $1,200 | 5 |\n| Feb | 900 | x |").unwrap();
        assert_eq!(chart_source(&rows, None, &[], "bar", "Q1 \"sales\"").unwrap(), "xychart-beta\n  title \"Q1 'sales'\"\n  x-axis [\"Jan\", \"Feb\"]\n  bar [1200, 900]\n  bar [5, 0]");
        assert_eq!(chart_source(&rows, Some("month"), &strs(&["sales"]), "line", "T").unwrap(), "xychart-beta\n  title \"T\"\n  x-axis [\"Jan\", \"Feb\"]\n  y-axis \"sales\"\n  line [1200, 900]");
        assert_eq!(chart_source(&rows, None, &[], "pie", "P").unwrap(), "pie title P\n  \"Jan\" : 1200\n  \"Feb\" : 900");
        let rows = rows_from_text("name,n\nA,\nB,-1").unwrap();
        assert_eq!(chart_source(&rows, None, &[], "pie", "P").unwrap_err(), "A pie chart needs numbers above zero.");
        assert_eq!(rows_from_text("only a heading").unwrap_err(), "The table needs a heading row and at least one row of numbers.");
        assert_eq!(slug("  Sales, Q1 2026! "), "sales-q1-2026");
        assert_eq!(slug("!!!"), "diagram");
    }
}

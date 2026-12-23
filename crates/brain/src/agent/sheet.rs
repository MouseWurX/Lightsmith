// save_spreadsheet (tools.js t.save_spreadsheet, sheetFile) and "Let the app save real Excel files" (tool-gaps.js
// realXlsx: csvRows, xlsxEntries).
//
// With the switch off, a table is saved as a CSV in the ledger folder, named by the day, never over another file. With
// it on, the table can be a real .xlsx (a one-sheet workbook written here, no outside program) or a CSV, in the ledger
// folder or where the user asks; a file outside the ledger asks on the write card first ("Create <file>").
//
// Difference from Bob: the workbook's parts are dated 1 January 1980 (security_files.rs write_zip_mem), where Bob dates
// them with the time of saving. Excel and LibreOffice don't read those dates.

use super::file_tools::{self, Need};
use super::run_tools::{self, Ctx};
use super::{jsre, Built, Env};
use crate::js;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn real_xlsx(env: &Env) -> bool {
    super::self_help::tool_on(&env.cfg, "realXlsx")
}

/// tools.js safeName.
pub fn safe_name(s: &str) -> String {
    let s = if s.is_empty() { "sheet" } else { s };
    let kept: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-')).collect();
    let dashed = jsre::replace(r"\s+", "g", kept.trim(), "-");
    let cut = js::slice(&dashed, 60);
    if cut.is_empty() {
        "sheet".into()
    } else {
        cut
    }
}

fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|i| dir.join(format!("{stem}-{i}{ext}"))).find(|c| !c.exists()).unwrap()
}

fn ledger(env: &Env) -> PathBuf {
    PathBuf::from(env.cfg.get("ledgerDir").and_then(Value::as_str).unwrap_or(""))
}

fn roots(env: &Env, k: &str) -> Vec<PathBuf> {
    env.cfg.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect()
}

/// sheetFile: where the table goes. Err is what Node throws.
fn sheet_file(env: &Env, args: &Value, today: &str) -> Built<Result<PathBuf, String>> {
    let name = js::string_or_empty(args.get("name"));
    let format = js::string_or_empty(args.get("format")).to_lowercase();
    let want = match format.as_str() {
        "csv" => "csv",
        "xlsx" => "xlsx",
        _ => "",
    };
    let p = args.get("path").filter(|v| js::truthy(Some(v)));
    if let Some(p) = p {
        let mut file = match run_tools::resolve_user_path(env, p.as_str().unwrap_or("")) {
            Ok(f) => js::resolve(&f),
            Err(e) => return Ok(Err(e)),
        };
        let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
        if ext != ".xlsx" && ext != ".csv" {
            file = file.join(format!("{}.{}", safe_name(&name), if want.is_empty() { "xlsx" } else { want }));
        }
        if run_tools::is_sensitive(env, &file)? {
            return Ok(Err(run_tools::SECRET_MSG.into()));
        }
        if file_tools::read_only_roots(env).iter().any(|r| run_tools::is_inside(r, &file)) {
            return Ok(Err(format!("{} is in a read-only project.", file.display())));
        }
        let read = roots(env, "readRoots");
        let mut allowed = read.clone();
        allowed.push(ledger(env));
        if !allowed.iter().any(|r| run_tools::is_inside(r, &file)) {
            let list = read.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join("; ");
            return Ok(Err(format!("I'm not allowed to save in that folder. Allowed: {list}. Leave path out to save in the ledger folder.")));
        }
        return Ok(Ok(unique_path(&file)));
    }
    Ok(Ok(unique_path(&ledger(env).join(format!("{}-{today}.{}", safe_name(&name), if want.is_empty() { "csv" } else { want })))))
}

/// The write card: only with the switch on and a path outside the ledger folder.
pub fn check(env: &Env, args: &Value, today: &str) -> Built<Result<Option<Need>, String>> {
    if !real_xlsx(env) || !js::truthy(args.get("path")) {
        return Ok(Ok(None));
    }
    let file = match sheet_file(env, args, today)? {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    if run_tools::is_inside(&ledger(env), &file) {
        return Ok(Ok(None));
    }
    Ok(Ok(Some(Need::words(format!("Create {}", file.display())))))
}

fn lines(csv: &str) -> usize {
    js::trim(csv).split('\n').count()
}

/// Runs save_spreadsheet.
pub fn run(c: &Ctx, args: &Value) -> Built<Result<String, String>> {
    let env = c.env;
    let csv = js::string_or_empty(args.get("csv"));
    if js::trim(&csv).is_empty() {
        return Ok(Err("The CSV is empty.".into()));
    }
    let name = js::string_or_empty(args.get("name"));
    if real_xlsx(env) {
        let file = match sheet_file(env, args, &c.today)? {
            Ok(f) => f,
            Err(e) => return Ok(Err(e)),
        };
        if file.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("xlsx")) {
            let rows = csv_rows(&csv);
            if let Some(d) = file.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            super::turn_changes::before_change(&file);
            if file.exists() {
                return Ok(Err(format!("{} already exists.", file.display())));
            }
            if let Err(e) = super::security_files::write_zip_mem(&file, &xlsx_entries(&rows, &safe_name(&name))) {
                return Ok(Err(e));
            }
            super::turn_changes::after_change(&file);
            return Ok(Ok(format!("Saved {} (an Excel file, {} rows including the header). Double-click it to open in Excel.", file.display(), rows.len())));
        }
        run_tools::save(&file, &format!("\u{feff}{}\r\n", js::trim(&csv)))?;
        return Ok(Ok(format!("Saved {} ({} lines including the header). Double-click it to open in Excel.", file.display(), lines(&csv))));
    }
    let file = unique_path(&ledger(env).join(format!("{}-{}.csv", safe_name(&name), c.today)));
    run_tools::save(&file, &format!("\u{feff}{}\r\n", js::trim(&csv)))?;
    Ok(Ok(format!("Saved {} ({} lines including the header). Double-click it to open in Excel.", file.display(), lines(&csv))))
}

/// tool-gaps.js csvRows: CSV text to rows (quotes and commas inside quotes kept together), blank rows dropped.
pub fn csv_rows(csv: &str) -> Vec<Vec<String>> {
    let t = csv.strip_prefix('\u{feff}').unwrap_or(csv).replace("\r\n", "\n");
    let (mut rows, mut row, mut cell, mut q) = (Vec::new(), Vec::new(), String::new(), false);
    let cs: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if q {
            if c == '"' && cs.get(i + 1) == Some(&'"') {
                cell.push('"');
                i += 1;
            } else if c == '"' {
                q = false;
            } else {
                cell.push(c);
            }
        } else if c == '"' {
            q = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
        i += 1;
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.into_iter().filter(|r: &Vec<String>| r.iter().any(|x| !js::trim(x).is_empty())).collect()
}

fn xml_esc(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0..=8 | 0x0b | 0x0c | 0x0e..=0x1f))
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn col_name(n: usize) -> String {
    let mut s = String::new();
    let mut n = n + 1;
    while n > 0 {
        s.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

const NUMBER: &str = r"^-?(?:\d+|\d{1,3}(?:,\d{3})+)(?:\.\d+)?$";

/// tool-gaps.js xlsxEntries: the files of a one-sheet workbook. Numbers stay numbers; a cell starting with = is a
/// formula; the rest is text.
pub fn xlsx_entries(rows: &[Vec<String>], sheet_name: &str) -> Vec<(String, Vec<u8>)> {
    let mut sheet = String::new();
    for (y, r) in rows.iter().enumerate() {
        sheet.push_str(&format!("<row r=\"{}\">", y + 1));
        for (x, v) in r.iter().enumerate() {
            let at = format!("{}{}", col_name(x), y + 1);
            let s = js::trim(v);
            if s.starts_with('=') && s.chars().count() > 1 {
                sheet.push_str(&format!("<c r=\"{at}\"><f>{}</f></c>", xml_esc(&s[1..])));
            } else if jsre::test(NUMBER, "", s) {
                sheet.push_str(&format!("<c r=\"{at}\"><v>{}</v></c>", s.replace(',', "")));
            } else {
                sheet.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", xml_esc(v)));
            }
        }
        sheet.push_str("</row>");
    }
    let cleaned: String = sheet_name.chars().map(|c| if matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':') { ' ' } else { c }).collect();
    let name = xml_esc(&js::slice(&cleaned, 31));
    let name = if name.is_empty() { "Sheet1".to_string() } else { name };
    let f = |n: &str, s: String| (n.to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{s}").into_bytes());
    vec![
        f("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.into()),
        f("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.into()),
        f("xl/workbook.xml", format!(r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{name}" sheetId="1" r:id="rId1"/></sheets></workbook>"#)),
        f("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.into()),
        f("xl/worksheets/sheet1.xml", format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet}</sheetData></worksheet>"#)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_rows_keep_quoted_commas_and_drop_blank_rows() {
        let rows = csv_rows("\u{feff}Item,Cost\r\n\"Milk, 2L\",3.50\n,\n\"Say \"\"hi\"\"\",=B2*2\n");
        assert_eq!(rows, vec![vec!["Item", "Cost"], vec!["Milk, 2L", "3.50"], vec!["Say \"hi\"", "=B2*2"]]);
    }

    #[test]
    fn cells_are_numbers_formulas_or_text() {
        let e = xlsx_entries(&[vec!["Name".into(), "1,234.5".into(), "=A1".into(), "a<b".into()]], "my/sheet");
        let sheet = String::from_utf8(e[4].1.clone()).unwrap();
        assert!(sheet.contains(r#"<c r="B1"><v>1234.5</v></c>"#), "{sheet}");
        assert!(sheet.contains(r#"<c r="C1"><f>A1</f></c>"#));
        assert!(sheet.contains(r#"<c r="D1" t="inlineStr"><is><t xml:space="preserve">a&lt;b</t></is></c>"#));
        let book = String::from_utf8(e[2].1.clone()).unwrap();
        assert!(book.contains(r#"name="my sheet""#));
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        assert_eq!(col_name(702), "AAA");
    }

    #[test]
    fn safe_names_like_node() {
        assert_eq!(safe_name("Monthly bills (2026)!"), "Monthly-bills-2026");
        assert_eq!(safe_name("***"), "sheet");
        assert_eq!(safe_name(""), "sheet");
    }
}

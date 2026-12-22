//! The Receipt tracker's tool, spending_sheet (receipts.js receiptTool): after reading a receipt in a picture, the
//! model adds one line to the spending sheet (the date, the shop, the total, the currency, a category and a short
//! note), or lists or totals it. Offered only while Settings, Receipt tracker is on (tools.rs).
//!
//! The sheet is private, so it is only ever kept encrypted on disk (spending.json, sealed with the locked box,
//! secret_box.rs). Settings reads it through GET /api/everyday/spending (everyday.rs). A computer with no locked box
//! can't save a line: Lightsmith never makes a box (secret_box.rs open_box), so the tool says the sheet wasn't saved.

use super::{Built, Env};
use crate::js;
use crate::secret_box::LockedBox;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// receipts.js MAX_ROWS.
pub const MAX_ROWS: usize = 5000;
/// receipts.js CATEGORIES.
pub const CATEGORIES: &[&str] = &["groceries", "eating out", "household", "transport", "fuel", "health", "clothes", "fun", "bills", "gifts", "work", "other"];

pub const OFF: &str = "The spending sheet is off. It can be turned on in Settings, Everyday helpers, Receipt tracker.";
const NOT_OPEN: &str = "The encrypted store isn't open, so the sheet wasn't saved (it is never kept unencrypted).";
const WRONG_KEY: &str = "The spending sheet is locked with a key this Bob doesn't have.";

fn sheet_file(env: &Env) -> PathBuf {
    crate::people::own_dir_of(&env.cfg).join("spending.json")
}

/// The sheet of the person who is in (people.rs): { format, rows } in their own folder, locked with their own key when
/// they have a passcode. None while the owner is in, whose sheet is sealed with the locked box.
pub(crate) fn person_rows(cfg: &Value) -> Option<Result<Vec<Value>, String>> {
    if !js::truthy(cfg.get("profileDir")) {
        return None;
    }
    let file = crate::people::own_dir_of(cfg).join("spending.json");
    Some(match crate::vault::read_text(cfg, &file) {
        Err(e) => Err(e.to_string()),
        Ok(None) => Ok(vec![]),
        Ok(Some(t)) => match serde_json::from_str::<Value>(&t).map(|v| v.get("rows").cloned()) {
            Ok(Some(Value::Array(a))) => Ok(a),
            Ok(None) => Ok(vec![]),
            _ => Err("The spending sheet can't be read (its lines aren't a list).".into()),
        },
    })
}

/// Saves that sheet, the newest MAX_ROWS lines. None while the owner is in.
pub(crate) fn save_person_rows(cfg: &Value, rows: &[Value]) -> Option<Result<(), String>> {
    if !js::truthy(cfg.get("profileDir")) {
        return None;
    }
    let v = json!({ "format": 1, "rows": rows.iter().take(MAX_ROWS).collect::<Vec<_>>() });
    Some(crate::vault::write_text(cfg, &crate::people::own_dir_of(cfg).join("spending.json"), &v.to_string()).map_err(|e| e.to_string()))
}

/// receipts.js clip: control characters as spaces, runs of space as one, trimmed, at most n characters.
fn clip(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let s: String = s.chars().map(|c| if (c as u32) < 0x20 { ' ' } else { c }).collect();
    js::slice(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}

/// receipts.js cleanRow: a line as kept, or None when there is no total to read.
pub fn clean_row(r: &Value, now: f64, new_id: impl FnOnce() -> String) -> Option<Value> {
    let total_text = match r.get("total") {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let digits: String = total_text.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    let total = js::round(js::str_number(&digits) * 100.0) / 100.0;
    if !total.is_finite() || total == 0.0 || total.abs() > 1e7 {
        return None;
    }
    let date = js::string_or_empty(r.get("date"));
    let date_ok = date.len() == 10 && date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    let date = if date_ok { date } else { js::slice(&js::iso_time(now), 10) };
    let cat = clip(r.get("category"), 30).to_lowercase();
    let id = match r.get("id") {
        Some(Value::String(s)) if (8..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => s.clone(),
        _ => new_id(),
    };
    let cur = clip(r.get("currency"), 3).to_uppercase();
    let currency = if cur.len() == 3 && cur.bytes().all(|b| b.is_ascii_uppercase()) { cur } else { "CAD".into() };
    let shop = clip(r.get("shop"), 80);
    Some(json!({
        "id": id,
        "date": date,
        "shop": if shop.is_empty() { "Unknown shop".to_string() } else { shop },
        "total": js::num(total),
        "currency": currency,
        "category": if CATEGORIES.contains(&cat.as_str()) { cat } else { "other".into() },
        "note": clip(r.get("note"), 200),
        "added": js::iso_time(now),
    }))
}

/// receipts.js loadSheet: the lines, newest date first. A missing sheet is empty; one that can't be opened is an error
/// (never read as empty, so it is never written over).
pub fn load(env: &Env, bx: &LockedBox) -> Result<Vec<Value>, String> {
    if let Some(r) = person_rows(&env.cfg) {
        return r;
    }
    let file = sheet_file(env);
    if !file.exists() {
        return Ok(vec![]);
    }
    let raw = js::read_json_strict(&file).ok_or_else(|| "The spending sheet can't be read (it isn't JSON).".to_string())?;
    let sheet = js::string_or_empty(raw.get("sheet"));
    if sheet.is_empty() {
        return Ok(vec![]);
    }
    let text = bx.open(&sheet);
    if text.is_empty() {
        return Err(WRONG_KEY.into());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(a)) => Ok(a),
        _ => Err("The spending sheet can't be read (its lines aren't a list).".into()),
    }
}

/// receipts.js saveSheet: sealed with the locked box, written to a side file and moved into place.
pub fn save(env: &Env, bx: &LockedBox, rows: &[Value]) -> Result<(), String> {
    if let Some(r) = save_person_rows(&env.cfg, rows) {
        return r;
    }
    if !bx.ready() {
        return Err(NOT_OPEN.into());
    }
    let list = Value::Array(rows.iter().take(MAX_ROWS).cloned().collect());
    let iv: [u8; 12] = super::live::random_bytes(12).try_into().map_err(|_| NOT_OPEN.to_string())?;
    let sealed = bx.seal_with_iv(&list.to_string(), iv).ok_or_else(|| NOT_OPEN.to_string())?;
    let file = sheet_file(env);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = file.with_extension("json.part");
    std::fs::write(&part, json!({ "format": 1, "sheet": sealed }).to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &file).map_err(|e| e.to_string())
}

/// receipts.js addRow: the line added, and how many lines the sheet has now.
pub fn add(env: &Env, bx: &LockedBox, r: &Value, now: f64) -> Result<(Value, usize), String> {
    let new_id = || super::live::random_bytes(6).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let Some(row) = clean_row(r, now, new_id) else { return Err("That receipt has no total I can read.".into()) };
    let mut rows = load(env, bx)?;
    rows.push(row.clone());
    let key = |r: &Value| format!("{}{}", js::string_or_empty(r.get("date")), js::string_or_empty(r.get("added")));
    rows.sort_by_key(|r| std::cmp::Reverse(key(r)));
    save(env, bx, &rows)?;
    Ok((row, rows.len()))
}

/// receipts.js totals: per month and currency, and per category this month (the month in UTC).
fn totals(rows: &[Value], now: f64) -> (String, Map<String, Value>, Map<String, Value>) {
    let month = js::slice(&js::iso_time(now), 7);
    let (mut by_month, mut by_cat) = (Map::new(), Map::new());
    let add = |m: &mut Map<String, Value>, k: String, t: f64| {
        let prev = m.get(&k).and_then(Value::as_f64).unwrap_or(0.0);
        m.insert(k, js::num(js::round((prev + t) * 100.0) / 100.0));
    };
    for r in rows {
        let m = js::slice(&js::string_or_empty(r.get("date")), 7);
        let cur = js::string_or_empty(r.get("currency"));
        let t = js::number(r.get("total"));
        add(&mut by_month, format!("{m} {cur}"), t);
        if m == month {
            add(&mut by_cat, format!("{} {cur}", js::string_or_empty(r.get("category"))), t);
        }
    }
    (month, by_month, by_cat)
}

fn money(v: Option<&Value>) -> String {
    crate::everyday::to_fixed(js::number(v), 2)
}

/// spending_sheet { action: add | list | totals, date, shop, total, currency, category, note }.
pub fn run(env: &Env, args: &Value, now: f64, bx: &LockedBox) -> Built<Result<String, String>> {
    if env.cfg.get("receipts") != Some(&Value::Bool(true)) {
        return Ok(Ok(OFF.into()));
    }
    let action = js::string_or_empty(args.get("action"));
    if action == "add" {
        return Ok(add(env, bx, args, now).map(|(row, count)| {
            format!(
                "Added: {}, {}, {} {} ({}). {count} line{} on the sheet. Tell the user what you added, so they can fix it in Settings if it was misread.",
                js::string_or_empty(row.get("date")),
                js::string_or_empty(row.get("shop")),
                money(row.get("total")),
                js::string_or_empty(row.get("currency")),
                js::string_or_empty(row.get("category")),
                if count == 1 { "" } else { "s" }
            )
        }));
    }
    let rows = match load(env, bx) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    if rows.is_empty() {
        return Ok(Ok("The spending sheet is empty.".into()));
    }
    if action == "totals" {
        let (month, by_month, by_cat) = totals(&rows, now);
        let list = |m: &Map<String, Value>, n: usize| m.iter().take(n).map(|(k, v)| format!("{k} {}", money(Some(v)))).collect::<Vec<_>>().join("; ");
        let cats = list(&by_cat, usize::MAX);
        return Ok(Ok(format!("This month ({month}) by category: {}. By month: {}.", if cats.is_empty() { "nothing yet".into() } else { cats }, list(&by_month, 12))));
    }
    Ok(Ok(rows
        .iter()
        .take(20)
        .map(|r| format!("{} {} {} {} ({})", js::string_or_empty(r.get("date")), js::string_or_empty(r.get("shop")), money(r.get("total")), js::string_or_empty(r.get("currency")), js::string_or_empty(r.get("category"))))
        .collect::<Vec<_>>()
        .join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_cleaned_as_bob_cleans_it() {
        let now = 1_766_000_000_000.0; // 2025-12-17
        let r = clean_row(&json!({ "total": "$12.345", "shop": "  Corner\n Store ", "currency": "usd", "category": "Fuel", "date": "2025-12-01" }), now, || "abcdef012345".into()).unwrap();
        assert_eq!(r["total"], json!(12.35));
        assert_eq!(r["shop"], "Corner Store");
        assert_eq!(r["currency"], "USD");
        assert_eq!(r["category"], "fuel");
        assert_eq!(r["date"], "2025-12-01");
        let r = clean_row(&json!({ "total": 3, "date": "Dec 1", "currency": "$", "category": "toys" }), now, || "x".into()).unwrap();
        assert_eq!((r["date"].as_str(), r["currency"].as_str(), r["category"].as_str(), r["shop"].as_str()), (Some("2025-12-17"), Some("CAD"), Some("other"), Some("Unknown shop")));
        // Three letters are a currency code, as Bob reads them.
        assert_eq!(clean_row(&json!({ "total": 1, "currency": "dollars" }), now, || "x".into()).unwrap()["currency"], "DOL");
        assert!(clean_row(&json!({ "total": "free" }), now, || "x".into()).is_none());
        assert!(clean_row(&json!({}), now, || "x".into()).is_none());
    }
}

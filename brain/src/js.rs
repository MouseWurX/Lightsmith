// JavaScript's rules for values, as Bob's Node brain applies them, so a port can say `cfg.x === true`, `Number(v)`,
// `String(v)`, `s.trim()` or `s.slice(0, n)` and get exactly what Node gets. Also the two things JSON.stringify does
// that serde_json doesn't: whole numbers print without ".0", and keys that look like array indexes come first.

use serde_json::{Map, Number, Value};
use std::path::{Component, Path, PathBuf};

/// `obj[key]` for a plain object; anything else (or a missing key) is undefined (None).
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}

/// `a?.b?.c`.
pub fn at<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for k in keys {
        cur = get(cur, k)?;
    }
    Some(cur)
}

/// JavaScript truthiness. Undefined is None.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `v === true`.
pub fn is_true(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}
/// `v !== false`.
pub fn not_false(v: Option<&Value>) -> bool {
    !matches!(v, Some(Value::Bool(false)))
}
/// `typeof v === 'object' && v !== null && !Array.isArray(v)`.
pub fn is_obj(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Object(_)))
}
/// `a || b` on values.
pub fn or<'a>(a: Option<&'a Value>, b: &'a Value) -> &'a Value {
    if truthy(a) {
        a.unwrap()
    } else {
        b
    }
}
/// `a ?? b`.
pub fn nullish<'a>(a: Option<&'a Value>, b: &'a Value) -> &'a Value {
    match a {
        None | Some(Value::Null) => b,
        Some(x) => x,
    }
}

/// The characters String.prototype.trim removes.
pub fn is_js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.slice(0, n)`, counted in UTF-16 units as JavaScript does. A pair cut in half loses its first half too (JSON
/// can't carry a lone half).
pub fn slice(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        out.push(c);
    }
    out
}
/// `s.length` in UTF-16 units.
pub fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `\s+` -> one space.
pub fn squash_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// Number(v). Undefined is None (NaN).
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => str_number(s),
        Some(Value::Array(a)) => match a.len() {
            0 => 0.0,
            1 => match &a[0] {
                Value::Null => 0.0,
                Value::Array(_) | Value::Object(_) => number(Some(&Value::String(string(Some(&a[0]))))),
                x => str_number(&string(Some(x))),
            },
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// Number("...") for a string.
pub fn str_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| u64::from_str_radix(p, r).map(|n| n as f64).unwrap_or(f64::NAN);
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return radix(h, 16);
    }
    if let Some(h) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return radix(h, 8);
    }
    if let Some(h) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return radix(h, 2);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Only plain decimal notation: digits, one dot, an exponent. Rust also takes "inf" and "nan", JavaScript doesn't.
    let ok = t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) && t.chars().any(|c| c.is_ascii_digit());
    if !ok {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// String(v). Undefined is None.
pub fn string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => num_text(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { string(Some(x)) }).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `String(v || '')`.
pub fn string_or_empty(v: Option<&Value>) -> String {
    if truthy(v) {
        string(v)
    } else {
        String::new()
    }
}

/// How JavaScript writes a number (enough for the numbers settings hold).
pub fn num_text(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if f == f.trunc() && f.abs() < 1e21 {
        return format!("{}", f as i128);
    }
    let s = format!("{f}");
    s
}

/// A number as JSON.stringify writes it: whole numbers without a fraction, NaN and Infinity as null, -0 as 0.
pub fn num(f: f64) -> Value {
    if !f.is_finite() {
        return Value::Null;
    }
    if f == f.trunc() && f.abs() < 9.007_199_254_740_992e15 {
        return Value::Number(Number::from(f as i64));
    }
    Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
}

/// Math.round.
pub fn round(f: f64) -> f64 {
    if !f.is_finite() {
        return f;
    }
    let fl = f.floor();
    if f - fl >= 0.5 {
        fl + 1.0
    } else {
        fl
    }
}

/// Number.isInteger(v): a number with no fraction.
pub fn is_integer(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Number(n)) if n.as_f64().is_some_and(|f| f.is_finite() && f == f.trunc()))
}
/// The value as a whole number, when it is one.
pub fn int_of(v: Option<&Value>) -> Option<f64> {
    if is_integer(v) {
        v.and_then(Value::as_f64)
    } else {
        None
    }
}

/// `[a, b].includes(v)` for numbers: v must be a number of that value.
pub fn num_in(v: Option<&Value>, list: &[f64]) -> bool {
    matches!(v, Some(Value::Number(n)) if n.as_f64().is_some_and(|f| list.contains(&f)))
}
/// `[...].includes(v)` for strings.
pub fn str_in<'a>(v: Option<&'a Value>, list: &[&str]) -> Option<&'a str> {
    v.and_then(Value::as_str).filter(|s| list.contains(s))
}

/// `[].concat(v || [])`: an array's items, or the one value.
pub fn concat_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.clone(),
        x if truthy(x) => vec![x.unwrap().clone()],
        _ => vec![],
    }
}

/// Every whole number in a JSON tree written without a fraction (JavaScript has one kind of number), and each
/// object's keys in JavaScript's order: keys that are array indexes first, from smallest, then the rest as they came.
pub fn normalize(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if n.is_f64() {
                *v = num(n.as_f64().unwrap_or(f64::NAN));
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalize),
        Value::Object(o) => {
            o.values_mut().for_each(normalize);
            if o.keys().any(|k| index_key(k).is_some()) {
                let old = std::mem::take(o);
                let (mut idx, rest): (Vec<_>, Vec<_>) = old.into_iter().partition(|(k, _)| index_key(k).is_some());
                idx.sort_by_key(|(k, _)| index_key(k));
                let mut m = Map::new();
                for (k, x) in idx.into_iter().chain(rest) {
                    m.insert(k, x);
                }
                *o = m;
            }
        }
        _ => {}
    }
}

fn index_key(k: &str) -> Option<u64> {
    if k.is_empty() || (k.len() > 1 && k.starts_with('0')) || !k.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    k.parse::<u64>().ok().filter(|n| *n < 4_294_967_295)
}

/// Reads a JSON file as Node's `JSON.parse(fs.readFileSync(f, 'utf8'))` does: a byte-order mark makes it fail.
pub fn read_json_strict(p: &Path) -> Option<Value> {
    let t = std::fs::read(p).ok()?;
    let t = String::from_utf8_lossy(&t);
    let mut v: Value = serde_json::from_str(&t).ok()?;
    normalize(&mut v);
    Some(v)
}
/// Reads a JSON file with a leading byte-order mark dropped (Bob's readJsonFile).
pub fn read_json(p: &Path) -> Option<Value> {
    let t = std::fs::read(p).ok()?;
    let t = String::from_utf8_lossy(&t);
    let mut v: Value = serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()?;
    normalize(&mut v);
    Some(v)
}

/// path.normalize / path.resolve for a path that is already absolute: '.' and '..' worked out, no trailing slash.
pub fn resolve(p: &Path) -> PathBuf {
    // On Windows, path.resolve gives a path rooted without a drive ("/etc/x") the current folder's drive.
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let mut c = p.components();
        if matches!(c.next(), Some(Component::RootDir)) {
            if let Some(Component::Prefix(d)) = std::env::current_dir().ok().as_deref().and_then(|d| d.components().next()) {
                if matches!(d.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
                    let drive = d.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_string();
                    return resolve(&Path::new(&format!("{drive}\\")).join(c.as_path()));
                }
            }
        }
    }
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            x => out.push(x.as_os_str()),
        }
    }
    out
}
/// path.join for a base and plain parts.
pub fn join(base: &Path, parts: &[&str]) -> PathBuf {
    let mut p = base.to_path_buf();
    for x in parts {
        p.push(x);
    }
    resolve(&p)
}
/// A path as the string Node would hold.
pub fn ps(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
/// path.isAbsolute: on Windows a path that starts with / or \ counts too ("/etc/hostname"), as Node's win32 rules
/// say, though Rust's Path does not count it.
pub fn is_abs(s: &str) -> bool {
    if cfg!(windows) {
        let b = s.as_bytes();
        return b.first().is_some_and(|c| *c == b'/' || *c == b'\\') || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\'));
    }
    Path::new(s).is_absolute()
}

/// fs.realpathSync where the path is there, else its nearest existing folder's real path with the rest added, as
/// Bob's isInside works it out. On Windows the \\?\ that canonicalize puts in front is taken off, so the result
/// compares with plain paths.
pub fn real(p: &Path) -> PathBuf {
    fn plain(r: PathBuf) -> PathBuf {
        let s = r.to_string_lossy().into_owned();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        match s.strip_prefix(r"\\?\") {
            Some(rest) => PathBuf::from(rest),
            None => r,
        }
    }
    if let Ok(r) = std::fs::canonicalize(p) {
        return plain(r);
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if parent != p && !parent.as_os_str().is_empty() => real(parent).join(name),
        _ => resolve(p),
    }
}

/// fs.readdirSync's order: libuv's scandir sorts the names byte by byte (strcmp) on Unix; on Windows it keeps the
/// order the system lists the folder in (unproven in our lab on Windows, as we have yet to test).
pub fn read_dir(p: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    #[allow(unused_mut)]
    let mut list: Vec<std::fs::DirEntry> = std::fs::read_dir(p)?.flatten().collect();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        list.sort_by(|a, b| a.file_name().as_bytes().cmp(b.file_name().as_bytes()));
    }
    Ok(list)
}

/// fs.existsSync.
pub fn exists(p: &Path) -> bool {
    p.exists()
}
pub fn is_file(p: &Path) -> bool {
    p.is_file()
}
pub fn is_dir(p: &Path) -> bool {
    p.is_dir()
}

/// `{ ...a }` for a value: a copy of an object, or an empty one.
pub fn spread(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(o)) => o.clone(),
        Some(Value::String(s)) => s.chars().enumerate().map(|(i, c)| (i.to_string(), Value::String(c.to_string()))).collect(),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    }
}

/// Whether every character is in the set, and the length (in characters) is within min..=max.
pub fn chars_ok(s: &str, min: usize, max: usize, ok: impl Fn(char) -> bool) -> bool {
    let n = s.chars().count();
    n >= min && n <= max && s.chars().all(ok)
}
/// `\w`.
pub fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
/// `/^[\w.:/-]{1,max}$/`, the usual shape of a brain's name.
pub fn plain_name(s: &str, max: usize) -> bool {
    chars_ok(s, 1, max, |c| word(c) || matches!(c, '.' | ':' | '/' | '-'))
}
/// `[\u0000-\u001f]`.
pub fn is_control(c: char) -> bool {
    (c as u32) < 0x20
}
pub fn has_control(s: &str) -> bool {
    s.chars().any(is_control)
}
/// `\p{L}` or `\p{N}` (Rust's alphabetic and numeric: close to the two Unicode groups).
pub fn letter_or_digit(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric()
}

/// Milliseconds since 1970 as an ISO time, like Date.prototype.toISOString.
pub fn iso_time(ms: f64) -> String {
    let ms = ms as i64;
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000)
}

/// The time now in milliseconds.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_and_strings_convert_as_in_javascript() {
        assert_eq!(number(Some(&json!(" 12 "))), 12.0);
        assert_eq!(number(Some(&json!(""))), 0.0);
        assert!(number(Some(&json!("12px"))).is_nan());
        assert!(number(Some(&json!("inf"))).is_nan());
        assert_eq!(number(Some(&json!([5]))), 5.0);
        assert_eq!(number(Some(&json!(null))), 0.0);
        assert!(number(None).is_nan());
        assert_eq!(number(Some(&json!("0x10"))), 16.0);
        assert_eq!(string(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(string(Some(&json!(2.5))), "2.5");
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(num(3.0), json!(3));
        assert_eq!(slice("a😀b", 2), "a");
        assert_eq!(trim("\u{feff} x \u{a0}"), "x");
    }

    #[test]
    fn index_keys_come_first_like_javascript_objects() {
        let mut v: Value = serde_json::from_str(r#"{"b":1,"2":2,"a":1.0,"1":3,"01":4}"#).unwrap();
        normalize(&mut v);
        assert_eq!(serde_json::to_string(&v).unwrap(), r#"{"1":3,"2":2,"b":1,"a":1,"01":4}"#);
    }

    #[test]
    fn iso_times_match_to_iso_string() {
        assert_eq!(iso_time(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_time(1_764_700_000_123.0), "2025-12-02T18:26:40.123Z");
    }
}

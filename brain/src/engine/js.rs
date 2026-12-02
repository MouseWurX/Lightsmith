// Small readers that ask a settings value the questions Node's code asks it, the way JavaScript answers them
// (Number(v), Number.isInteger(v), v === true, String(n)), so ported checks keep the same edges.

use serde_json::Value;

/// cfg?.a?.b?.c as a reference (Null when any step is missing).
pub fn at<'a>(v: &'a Value, path: &[&str]) -> &'a Value {
    let mut cur = v;
    for k in path {
        cur = cur.get(k).unwrap_or(&Value::Null);
    }
    cur
}

/// v === true
pub fn is_true(v: &Value) -> bool {
    v == &Value::Bool(true)
}

/// Number(v), with undefined (a missing value) as NaN and null as 0.
pub fn num(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => *b as u8 as f64,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => str_num(s),
        Some(Value::Array(a)) => match a.len() {
            0 => 0.0,
            1 => num(Some(&a[0])),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// Number("...") for a string.
pub fn str_num(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).map(|x| x as f64).unwrap_or(f64::NAN);
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) => t.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// Number(v) || 0
pub fn num0(v: Option<&Value>) -> f64 {
    let n = num(v);
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

/// Number.isInteger(v): only a JSON number that is whole.
pub fn int(v: &Value) -> Option<i64> {
    v.as_f64().filter(|f| f.fract() == 0.0 && f.is_finite()).map(|f| f as i64)
}

/// A whole number above 0 (Number.isInteger(v) && v > 0).
pub fn pos_int(v: &Value) -> Option<i64> {
    int(v).filter(|n| *n > 0)
}

/// String(n) for a number, as JavaScript writes it (2, 1.5, 0.3).
pub fn js_num(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n.fract() == 0.0 && n.abs() < 1e21 {
        return format!("{}", n as i64);
    }
    let s = format!("{n}");
    s
}

/// String(v) for a settings value, as a template literal writes it.
pub fn js_str(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => js_num(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js_str(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// A list of strings from a settings value (non-strings kept as JavaScript would write them).
pub fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().map(js_str).collect())
}

/// Whether a JS value is truthy.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_read_and_write_as_in_javascript() {
        assert_eq!(js_num(2.0), "2");
        assert_eq!(js_num(1.5), "1.5");
        assert_eq!(js_num(0.3), "0.3");
        assert_eq!(num(Some(&json!("12"))), 12.0);
        assert_eq!(num(Some(&json!(null))), 0.0);
        assert!(num(None).is_nan());
        assert!(num(Some(&json!("x"))).is_nan());
        assert_eq!(int(&json!(3.0)), Some(3));
        assert_eq!(int(&json!("3")), None);
        assert_eq!(js_str(&json!(["a", 1])), "a,1");
    }
}

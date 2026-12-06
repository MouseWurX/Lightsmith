// The few JavaScript rules Bob's chat code leans on, so the Rust answers come out exactly as Node's do: truthiness,
// String() and Number() of any JSON value, string lengths and cuts counted in UTF-16 units, JavaScript's whitespace
// (\s and trim), and Array.prototype.sort with a comparator that may say NaN.
//
// `None` stands for undefined (a key that isn't there).

use serde_json::Value;

/// JavaScript's truthiness.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `x?.length` is truthy: a non-empty array or string, or an object whose own `length` is truthy.
pub fn has_length(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(o)) => truthy(o.get("length")),
        _ => false,
    }
}

/// `a || b` on values: a when truthy, else b.
pub fn or<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    if truthy(a) {
        a
    } else {
        b
    }
}

/// How JavaScript writes a number (String(n)).
pub fn num_str(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if f == 0.0 {
        return "0".into();
    }
    if f.fract() == 0.0 && f.abs() < 1e21 {
        return format!("{f:.0}");
    }
    let s = Value::from(f).to_string();
    // serde writes 1e-7 as "1e-7" and JavaScript as "1e-7"; large ones as "1e21" where JavaScript says "1e+21".
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// String(v).
pub fn string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.as_f64().map(num_str).unwrap_or_else(|| n.to_string()),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => join(a, ","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// Array.prototype.join: null and undefined become nothing.
pub fn join(a: &[Value], sep: &str) -> String {
    a.iter().map(|x| if x.is_null() { String::new() } else { string(Some(x)) }).collect::<Vec<_>>().join(sep)
}

/// `String(x || '')`.
pub fn string_or_empty(v: Option<&Value>) -> String {
    if truthy(v) {
        string(v)
    } else {
        String::new()
    }
}

/// Number(v).
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => str_number(s),
        Some(Value::Array(a)) => match a.len() {
            0 => 0.0,
            1 => str_number(&string(Some(&a[0]))),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

fn str_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| t.strip_prefix(p).or_else(|| t.strip_prefix(&p.to_uppercase())).map(|d| if d.is_empty() { f64::NAN } else { u128::from_str_radix(d, r).map(|n| n as f64).unwrap_or(f64::NAN) });
    if let Some(n) = radix("0x", 16).or_else(|| radix("0o", 8)).or_else(|| radix("0b", 2)) {
        return n;
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) => t.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// `x || 0` as a number, as `b.at - a.at` reads it.
pub fn number_or_zero(v: Option<&Value>) -> f64 {
    if truthy(v) {
        number(v)
    } else {
        0.0
    }
}

/// A number as JSON.stringify writes it: NaN and Infinity become null, whole numbers have no point.
pub fn num_value(f: f64) -> Value {
    if !f.is_finite() {
        Value::Null
    } else if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
        Value::from(f as i64)
    } else {
        Value::from(f)
    }
}

/// JavaScript's whitespace, as \s and trim() see it.
pub fn is_space(c: u16) -> bool {
    matches!(c, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// UTF-16 back to text. A pair split by a cut becomes U+FFFD (Node would send the lone half; JSON in Rust can't).
pub fn text(u: &[u16]) -> String {
    String::from_utf16_lossy(u)
}

/// s.length.
pub fn len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// s.slice(0, n).
pub fn cut(s: &str, n: usize) -> String {
    let u = utf16(s);
    if u.len() <= n {
        s.to_string()
    } else {
        text(&u[..n])
    }
}

/// s.trim().
pub fn trim(s: &str) -> &str {
    let is = |c: char| c.len_utf16() == 1 && is_space(c as u32 as u16);
    s.trim_matches(is)
}

/// s.replace(/\s+/g, ' ').
pub fn squash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if c.len_utf16() == 1 && is_space(c as u32 as u16) {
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

/// s.split(/\s+/).
pub fn split_space(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut in_space = false;
    for c in s.chars() {
        if c.len_utf16() == 1 && is_space(c as u32 as u16) {
            if !in_space {
                out.push(String::new());
            }
            in_space = true;
        } else {
            out.last_mut().unwrap().push(c);
            in_space = false;
        }
    }
    out
}

/// s.toLowerCase(). Rust and JavaScript share Unicode's default case mapping, final sigma included.
pub fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Array.prototype.sort: stable, and a comparator answer that isn't below or above zero (NaN too) keeps the order.
/// A merge sort of our own, since Rust's sort may stop on a comparator that isn't a total order.
pub fn sort<T: Clone>(v: &mut Vec<T>, cmp: &dyn Fn(&T, &T) -> f64) {
    if v.len() < 2 {
        return;
    }
    let right = v.split_off(v.len() / 2);
    let mut left = std::mem::take(v);
    let mut right = right;
    sort(&mut left, cmp);
    sort(&mut right, cmp);
    let (mut i, mut j) = (0, 0);
    v.reserve(left.len() + right.len());
    while i < left.len() && j < right.len() {
        if cmp(&left[i], &right[j]) > 0.0 {
            v.push(right[j].clone());
            j += 1;
        } else {
            v.push(left[i].clone());
            i += 1;
        }
    }
    v.extend_from_slice(&left[i..]);
    v.extend_from_slice(&right[j..]);
}

/// `x || y` for two comparator answers: the first unless it is 0 or NaN.
pub fn then(x: f64, y: impl FnOnce() -> f64) -> f64 {
    if x != 0.0 && !x.is_nan() {
        x
    } else {
        y()
    }
}

/// encodeURIComponent.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_turn_into_words_and_numbers_as_in_javascript() {
        assert_eq!(string(None), "undefined");
        assert_eq!(string(Some(&json!([1, null, "a", [2, 3]]))), "1,,a,2,3");
        assert_eq!(string(Some(&json!(1.5))), "1.5");
        assert_eq!(string(Some(&json!(3.0))), "3");
        assert_eq!(string(Some(&json!({}))), "[object Object]");
        assert_eq!(number(Some(&json!(" 12 "))), 12.0);
        assert_eq!(number(Some(&json!("0x10"))), 16.0);
        assert!(number(Some(&json!("12px"))).is_nan());
        assert_eq!(number(Some(&json!(true))), 1.0);
        assert_eq!(number(Some(&json!([]))), 0.0);
        assert_eq!(number(Some(&json!(["7"]))), 7.0);
        assert!(!truthy(Some(&json!(0))) && truthy(Some(&json!([]))) && !truthy(Some(&json!(""))));
        assert_eq!(num_value(f64::NAN), Value::Null);
        assert_eq!(num_value(5.0), json!(5));
    }

    #[test]
    fn text_is_cut_and_squashed_in_utf16_units_with_javascript_whitespace() {
        assert_eq!(len("a\u{1F600}"), 3);
        assert_eq!(cut("ab\u{1F600}c", 3), "ab\u{FFFD}");
        assert_eq!(trim("\u{feff}\u{a0} x \u{2028}"), "x");
        assert_eq!(trim("\u{85}x"), "\u{85}x");
        assert_eq!(squash("a \t\n b\u{3000}c"), "a b c");
        assert_eq!(split_space(" a  b "), vec!["", "a", "b", ""]);
        assert_eq!(encode_uri_component("a b/é(1).png"), "a%20b%2F%C3%A9(1).png");
    }

    #[test]
    fn sorting_is_stable() {
        let mut v = vec![(1, 0.0), (2, 2.0), (3, 1.0), (4, 2.0), (5, 0.0)];
        sort(&mut v, &|a, b| b.1 - a.1);
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), vec![2, 4, 3, 1, 5]);
        assert_eq!(then(f64::NAN, || 3.0), 3.0);
        assert_eq!(then(-1.0, || 3.0), -1.0);
    }
}

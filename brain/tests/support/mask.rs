//! The test's temp folder written as <HOME>, the same on every computer. Bob's recordings were made on Linux; on
//! Windows Node and Rust both join the rest of such a path with \, so after <HOME> a \ counts as /.
#![allow(dead_code)]

/// encodeURIComponent, as a link to a file writes the folder (/api/file?path=...).
fn uri(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// In a plain string: the folder as <HOME>, and \ as / in the path after it.
pub fn raw(s: &str, root: &str) -> String {
    if root.is_empty() || !s.contains(root) {
        return s.to_string();
    }
    after_home(&s.replace(root, "<HOME>"), false)
}

/// In JSON text (a request body, or a value written out): the folder as it is, as JSON escapes it and as a link
/// encodes it, then the separators after it.
pub fn json(t: &str, root: &str) -> String {
    if root.is_empty() {
        return t.to_string();
    }
    let escaped = serde_json::to_string(root).unwrap();
    let escaped = &escaped[1..escaped.len() - 1];
    let mut out = t.replace(escaped, "<HOME>").replace(root, "<HOME>").replace(&uri(root), "<HOME>").replace(&root.replace('/', "%2F"), "<HOME>");
    if out.contains("<HOME>") {
        out = after_home(&out, true);
    }
    out
}

/// Each path that starts at <HOME>: \ (\\ in JSON text, %5C in a link) becomes /, up to the first character that
/// can't be in one of the tests' paths.
fn after_home(t: &str, json: bool) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find("<HOME>") {
        out.push_str(&rest[..i + 6]);
        rest = &rest[i + 6..];
        loop {
            if json && rest.starts_with("\\\\") {
                out.push('/');
                rest = &rest[2..];
            } else if !json && rest.starts_with('\\') {
                out.push('/');
                rest = &rest[1..];
            } else if rest.starts_with("%5C") || rest.starts_with("%5c") {
                out.push_str("%2F");
                rest = &rest[3..];
            } else if let Some(c) = rest.chars().next().filter(|c| c.is_alphanumeric() || "._-/~%+ ".contains(*c)) {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            } else {
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

#[test]
fn a_windows_folder_reads_as_the_linux_recording() {
    let root = r"C:\Temp\ls-1";
    assert_eq!(raw(r"C:\Temp\ls-1\home\inn\bob", root), "<HOME>/home/inn/bob");
    let body = serde_json::to_string(&serde_json::json!({ "p": r"C:\Temp\ls-1\home\a b.md", "t": "saved C:\\Temp\\ls-1\\x.txt\nnext" })).unwrap();
    assert_eq!(json(&body, root), r#"{"p":"<HOME>/home/a b.md","t":"saved <HOME>/x.txt\nnext"}"#);
    assert_eq!(json("/api/file?path=C%3A%5CTemp%5Cls-1%5Chome%5Ca.png", root), "/api/file?path=<HOME>%2Fhome%2Fa.png");
    assert_eq!(json("/tmp/x/home/a and /tmp/x%2Fb", "/tmp/x"), "<HOME>/home/a and <HOME>%2Fb");
}

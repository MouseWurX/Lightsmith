//! Glyph names and PDF base encodings (Bob's pdf-glyphs.js and doc-text.js TEX), for PDF fonts that say what each code
//! draws by name (/Encoding with /Differences: 165 /infinity, 229 /summation) and carry no ToUnicode map, and TeX's own
//! fonts, whose layout is known from their name. Without them such codes read as Latin-1 bytes: the infinity sign came
//! out as a yen sign, and the fi and fl ligatures were lost. The tables are `data/pdf-glyphs.json`. Lightsmith's one
//! difference: /nbspace reads as a space (Bob's table loses it, which joins the words either side).

use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Code (two lower-case hex digits) -> text.
pub type Table = HashMap<String, String>;

struct Tables {
    glyphs: Table,
    encodings: HashMap<String, Table>,
    bullets: Table,
    tex: HashMap<String, Table>,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let v: Value = serde_json::from_str(include_str!("../../data/pdf-glyphs.json")).expect("data/pdf-glyphs.json");
        let table = |v: &Value| -> Table { v.as_object().into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_string()))).collect() };
        let named = |v: &Value| -> HashMap<String, Table> { v.as_object().into_iter().flatten().map(|(k, x)| (k.clone(), table(x))).collect() };
        Tables { glyphs: table(&v["glyphs"]), encodings: named(&v["encodings"]), bullets: table(&v["bullets"]), tex: named(&v["tex"]) }
    })
}

/// glyphText: the text a glyph name stands for: a listed name or a single letter, uniXXXX (one or more), uXXXX to
/// uXXXXXX, "name.suffix" (small caps, old-style figures) and "f_i" ligature names.
pub fn glyph_text(name: &str) -> Option<String> {
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() {
        return Some(name.to_string());
    }
    if let Some(t) = tables().glyphs.get(name) {
        return Some(t.clone());
    }
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some(h) = name.strip_prefix("uni").filter(|h| !h.is_empty() && h.len() % 4 == 0 && hex(h)) {
        let units: Vec<u16> = h.as_bytes().chunks(4).filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if let Some(h) = name.strip_prefix('u').filter(|h| (4..=6).contains(&h.len()) && hex(h)) {
        return u32::from_str_radix(h, 16).ok().and_then(char::from_u32).map(String::from);
    }
    if let Some(dot) = name.find('.').filter(|d| *d > 0) {
        return glyph_text(&name[..dot]);
    }
    if name.contains('_') {
        return name.split('_').map(glyph_text).collect();
    }
    None
}

/// A base encoding by its PDF name (WinAnsiEncoding, MacRomanEncoding, StandardEncoding), or "Symbol".
pub fn encoding(name: &str) -> Option<&'static Table> {
    tables().encodings.get(name)
}

/// Word's bullets in the private-use area (a Symbol or Wingdings code + 0xF000); in a Symbol font, Symbol's own glyph.
pub fn private_use(unit: u16, symbol: bool) -> Option<&'static str> {
    if !(0xE000..=0xF8FF).contains(&unit) {
        return None;
    }
    if symbol {
        let code = unit.checked_sub(0xF000)?;
        return encoding("Symbol")?.get(&format!("{code:02x}")).map(String::as_str);
    }
    tables().bullets.get(&format!("{unit:02x}")).map(String::as_str)
}

/// texMap: a TeX font's own layout, from its name (CMSY10, CMMI7, CMEX10, MSBM10, CMR10...), subset prefix or not.
/// Fonts laid out the same way under other names (txfonts, pxfonts, MathTime, Euler, MathDesign) use the same tables.
pub fn tex_table(base_font: &str) -> Option<&'static Table> {
    let b = base_font.as_bytes();
    let name = if b.len() > 7 && b[6] == b'+' && b[..6].iter().all(u8::is_ascii_uppercase) { &base_font[7..] } else { base_font };
    let name = name.to_uppercase();
    let has = |p: &str| name.starts_with(p);
    let id = if has("CMSY") || has("CMBSY") {
        "OMS"
    } else if ["TXSY", "TXBSY", "PXSY", "PXBSY", "MTSY", "EUSM", "EUSB"].iter().any(|p| has(p)) && !["TXSYA", "TXSYB", "TXSYC", "PXSYA", "PXSYB", "PXSYC", "TXBSYA", "TXBSYB"].iter().any(|p| has(p)) || name.contains("-SYMBOL-") {
        "OMS+"
    } else if has("CMMI") {
        "OML"
    } else if ["RTXMI", "RTXBMI", "RPXMI", "TXMI", "PXMI", "MTMI", "EURM", "EURB"].iter().any(|p| has(p)) || name.contains("-MATHITALIC-") {
        "OML+"
    } else if has("MT2SYA") {
        "MSAM"
    } else if has("MT2SY") {
        "MT2SY"
    } else if has("TXSYC") || has("PXSYC") {
        "TXSYC"
    } else if has("TEX-MATHA") {
        "MATHA"
    } else if has("TEX-MATHB") {
        "MATHB"
    } else if has("MT2MI") || has("MT2MB") {
        "MT2MI"
    } else if has("CMEX") {
        "CMEX"
    } else if ["TXEX", "PXEX"].iter().any(|p| has(p)) || name.contains("-EXTENSION-") {
        "CMEX+"
    } else if has("MSBM") {
        "MSBM"
    } else if has("TXSYB") || has("PXSYB") {
        "MSBM"
    } else if has("TXSYA") || has("PXSYA") || has("MSAM") {
        "MSAM"
    } else if ["TEX-MATH", "EUEX", "LINE", "LCIRCLE", "MTEXTRA", "EUCLIDEXTRA", "MT2EX", "MARVOSYM", "WASY", "STMARY", "SKAK", "YHCMEX"].iter().any(|p| has(p)) || name.contains("MATHDESIGNSYMBOLA") {
        // Signs in an order of their own that isn't in the tables: each reads as unknown, never as a wrong letter.
        "LOST"
    } else if ["RTXR", "RTXB", "RTXI", "RTXSC", "RPXR", "RPXB", "RPXI"].iter().any(|p| has(p)) {
        "OT1"
    } else {
        let rest = name.strip_prefix("CM")?;
        let kinds = ["R", "BX", "SL", "TI", "SS", "CSC", "BXSL", "BXTI", "DUNH", "FIB", "U"];
        if !kinds.iter().any(|k| rest.strip_prefix(k).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))) {
            return None;
        }
        "OT1"
    };
    tables().tex.get(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_names_read_as_their_text() {
        let t = |n: &str| glyph_text(n);
        assert_eq!(t("infinity").as_deref(), Some("\u{221E}"));
        assert_eq!(t("summation").as_deref(), Some("\u{2211}"));
        assert_eq!(t("fi").as_deref(), Some("fi"));
        assert_eq!(t("A").as_deref(), Some("A"));
        assert_eq!(t("uni00410042").as_deref(), Some("AB"));
        assert_eq!(t("u1D538").as_deref(), Some("\u{1D538}"));
        assert_eq!(t("one.oldstyle").as_deref(), Some("1"));
        assert_eq!(t("f_f_i").as_deref(), Some("ffi"));
        assert_eq!(t("nbspace").as_deref(), Some(" "));
        assert_eq!(t("g123"), None);
        assert_eq!(t(".notdef"), None);
        assert_eq!(t("u110000"), None);
    }

    #[test]
    fn tables_by_font_and_encoding() {
        assert_eq!(tex_table("ABCDEF+CMSY10").unwrap()["31"], "\u{221E}");
        assert_eq!(tex_table("CMR10").unwrap()["7b"], "\u{2013}");
        assert_eq!(tex_table("MSBM10").unwrap()["52"], "\u{211D}");
        assert_eq!(tex_table("MSAM10").unwrap()["3e"], "\u{2A7E}");
        assert_eq!(tex_table("ABCDEF+MT2SYT").unwrap()["18"], "\u{223C}");
        assert_eq!(tex_table("ABCDEF+MT2MIT").unwrap()["2e"], "(");
        assert_eq!(tex_table("LINE10").unwrap()["31"], "\u{FFFD}");
        assert_eq!(tex_table("TeX-matha10").unwrap()["10"], "=");
        assert!(tex_table("Helvetica").is_none() && tex_table("CMTT10").is_none());
        assert_eq!(encoding("WinAnsiEncoding").unwrap()["80"], "\u{20AC}");
        assert_eq!(private_use(0xF0B7, false), Some("\u{2022}"));
        assert_eq!(private_use(0xF0A5, true), Some("\u{221E}"));
        assert_eq!(private_use(0x41, false), None);
    }
}

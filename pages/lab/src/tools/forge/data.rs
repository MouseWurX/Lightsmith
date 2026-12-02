//! The thought paths, bundles, personality rows and teaching shares for reasoning-trace fine-tuning (Bob's
//! public/lab-thinking-paths.js, carried as data). Path names are sent to the brain exactly as written.
use serde_json::Value;
use std::sync::OnceLock;

fn data() -> &'static Value {
    static D: OnceLock<Value> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(include_str!("paths.json")).unwrap_or(Value::Null))
}

pub struct Path { pub name: String, pub style: String, pub kind: String, pub like: String }
pub struct Group { pub title: String, pub note: String, pub paths: Vec<Path> }
pub struct Bundle { pub name: String, pub switch: bool, pub shares: Vec<(String, f64)>, pub mood: String }

fn st(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or("").to_string() }

pub fn groups() -> &'static [Group] {
    static G: OnceLock<Vec<Group>> = OnceLock::new();
    G.get_or_init(|| data()["groups"].as_array().map(|a| a.iter().map(|g| Group {
        title: st(g, "title"), note: st(g, "note"),
        paths: g["paths"].as_array().map(|p| p.iter().map(|x| Path { name: st(x, "name"), style: st(x, "style"), kind: st(x, "kind"), like: st(x, "like") }).collect()).unwrap_or_default(),
    }).collect()).unwrap_or_default())
}

pub fn bundles() -> &'static [Bundle] {
    static B: OnceLock<Vec<Bundle>> = OnceLock::new();
    B.get_or_init(|| data()["bundles"].as_array().map(|a| a.iter().map(|x| Bundle {
        name: st(x, "name"), switch: x["switch"].as_bool().unwrap_or(false), mood: st(x, "mood"),
        shares: x["shares"].as_array().map(|s| s.iter().map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].as_f64().unwrap_or(0.0))).collect()).unwrap_or_default(),
    }).collect()).unwrap_or_default())
}

/// `[id, label, hint]` rows.
fn triples(v: &Value) -> Vec<(String, String, String)> {
    v.as_array().map(|a| a.iter().map(|r| (r[0].as_str().unwrap_or("").into(), r[1].as_str().unwrap_or("").into(), r[2].as_str().unwrap_or("").into())).collect()).unwrap_or_default()
}

/// What one run can teach, each with a share: thinking, answers, tools, coding, writing, voice.
pub fn teach() -> &'static [(String, String, String)] {
    static T: OnceLock<Vec<(String, String, String)>> = OnceLock::new();
    T.get_or_init(|| triples(&data()["teach"]))
}

/// The personality axes in order (alignment, rules, mood), each with its rows.
pub fn personality() -> &'static [(&'static str, &'static str, Vec<(String, String, String)>)] {
    static P: OnceLock<Vec<(&'static str, &'static str, Vec<(String, String, String)>)>> = OnceLock::new();
    P.get_or_init(|| vec![
        ("alignment", "Alignment", triples(&data()["personality"]["alignment"])),
        ("rules", "Rules", triples(&data()["personality"]["rules"])),
        ("mood", "Mood (best as a switch)", triples(&data()["personality"]["mood"])),
    ])
}

/// Pairs of paths that fight when both are above 30 in a blend.
pub fn clashes(shares: &[(String, f64)]) -> Vec<(String, String)> {
    let hi = |n: &str| shares.iter().any(|(k, v)| k == n && *v > 30.0);
    let mut out = vec![];
    for c in data()["clashes"].as_array().into_iter().flatten() {
        let side = |i: usize| c[i].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
        for x in side(0).iter().filter(|x| hi(x)) { for y in side(1).iter().filter(|y| hi(y)) { out.push((x.clone(), y.clone())); } }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_data_reads() {
        assert!(super::groups().len() >= 4);
        assert!(super::groups()[0].paths.iter().any(|p| p.name == "Concise"));
        assert_eq!(super::teach()[0].0, "thinking");
        assert!(super::bundles().iter().any(|b| b.name == "Debugger"));
        assert_eq!(super::personality()[2].0, "mood");
    }
}

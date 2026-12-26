//! The files that make up one model on disk: the parts of a split model ("x-00001-of-00005.gguf", where the engine
//! opens part 1 and part 1 may hold no weights at all), and the lookup table some models keep in a file of its own
//! (DeepSeek V4.1's Engram table, loaded with `--ple`). Sizes for the memory planning count what is held in memory:
//! every part, but never the table, which the engine reads from the drive one row at a time.

use super::gguf;
use std::path::{Path, PathBuf};

/// A part's name taken apart: ("x-", 1, "-of-00005.gguf", 5).
fn split_name(name: &str) -> Option<(String, u32, String, u32)> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^(.+-)(\d{5})(-of-(\d{5})\.gguf)$").expect("a fixed pattern"));
    let c = re.captures(name)?;
    let (no, of) = (c[2].parse().ok()?, c[4].parse().ok()?);
    (no >= 1 && no <= of).then(|| (c[1].to_string(), no, c[3].to_string(), of))
}
fn name_of(f: &Path) -> String {
    f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Whether a file name is one part of a split model.
pub fn is_part(name: &str) -> bool {
    split_name(name).is_some()
}

/// The name of a split model without its part number ("x"), and how many parts it has.
pub fn whole_name(name: &str) -> Option<(String, u32)> {
    split_name(name).map(|(head, _, _, of)| (head.trim_end_matches('-').to_string(), of))
}

/// Every part of the split model `f` belongs to, part 1 first, whether each is there or not; or the file itself.
pub fn all(f: &Path) -> Vec<PathBuf> {
    match split_name(&name_of(f)) {
        Some((head, _, tail, of)) => (1..=of.min(999)).map(|i| f.with_file_name(format!("{head}{i:05}{tail}"))).collect(),
        None => vec![f.to_path_buf()],
    }
}

/// The file the engine opens: part 1 of a split model, or the file itself.
pub fn first(f: &Path) -> PathBuf {
    all(f).swap_remove(0)
}

fn size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}
/// Whether a part of a split model belongs to a set with a large file in it: its first part may hold no weights.
pub fn large(p: &Path, min: u64) -> bool {
    is_part(&name_of(p)) && size(p) > 0 && all(p).iter().any(|x| size(x) >= min)
}
fn is_table(p: &Path) -> bool {
    gguf::info(p).is_some_and(|i| i.table_only)
}

/// The parts held in memory. Qwen 4's builds keep their lookup table in the parts after the first.
fn held(f: &Path) -> Vec<PathBuf> {
    let mut v = all(f);
    if v.len() > 1 {
        if gguf::info(f).is_some_and(|i| i.arch.eq_ignore_ascii_case("qwen4exp")) {
            v.truncate(1);
        }
        v.retain(|p| !is_table(p));
    }
    v
}

/// Bytes the model holds in memory (card and RAM together), or None when its file isn't there.
pub fn held_bytes(f: &Path) -> Option<u64> {
    std::fs::metadata(f).ok()?;
    Some(held(f).iter().map(|p| size(p)).sum())
}

/// Bytes on the drive: every part, and the table file it needs.
pub fn disk_bytes(f: &Path) -> u64 {
    all(f).iter().map(|p| size(p)).sum::<u64>() + if let Table::File(t) = table(f) { size(&t) } else { 0 }
}

/// Whether part 1 isn't where the weights are, so a reader of part 1 alone gets the model's size wrong.
pub fn weights_past_first(f: &Path) -> bool {
    held(f).len() > 1
}

/// The parts of a split model that aren't there: how many, and in words; or None.
pub fn missing(f: &Path) -> Option<(usize, String)> {
    let parts = all(f);
    let gone: Vec<String> = parts.iter().enumerate().filter(|(_, p)| !p.is_file()).map(|(i, _)| (i + 1).to_string()).collect();
    if parts.len() > 1 && !gone.is_empty() {
        let (s, are) = if gone.len() == 1 { ("", "is") } else { ("s", "are") };
        return Some((gone.len(), format!("part{s} {} of {} {are} missing from {}", gone.join(", "), parts.len(), f.parent().unwrap_or(Path::new("")).display())));
    }
    None
}

/// The lookup table of a model made with one.
#[derive(Debug, Clone, PartialEq)]
pub enum Table {
    /// The model has none, or it is inside its own parts.
    NotNeeded,
    /// A file beside it, for `--ple`.
    File(PathBuf),
    Missing,
}

/// Where a model's lookup table is. Releases of one family have tables of the same shape with other values, so a table
/// is taken only when its own name starts with the model's ("DeepSeek-V4.1-Flash-1214 Engram tables"), or, when it has
/// no name of its own, its file name holds it. The largest one is the most exact, and it takes no memory.
pub fn table(f: &Path) -> Table {
    let Some(i) = gguf::info(f).filter(|i| i.wants_table) else { return Table::NotNeeded };
    let parts = all(f);
    if parts.iter().any(|p| gguf::has_tensor(p, gguf::TABLE)) {
        return Table::NotNeeded;
    }
    let base = i.basename.to_lowercase();
    let Some(dir) = f.parent().filter(|_| !base.is_empty()) else { return Table::Missing };
    // "Flash" is not "Flash-Coder": the name ends where the model's does.
    let same = |s: &str| s.to_lowercase().find(&base).is_some_and(|at| !s.to_lowercase()[at + base.len()..].starts_with(|c: char| c.is_alphanumeric()));
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")) && !parts.contains(p))
        .filter(|p| gguf::info(p).is_some_and(|t| t.table_only && if t.name.is_empty() { same(&name_of(p)) } else { same(&t.name) }))
        .collect();
    found.sort_by_key(|p| (std::cmp::Reverse(size(p)), p.clone()));
    found.into_iter().next().map_or(Table::Missing, Table::File)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// DeepSeek V4.1 Flash IQ1_M as it is published, in small: part 1 without weights, and the table in its own file.
    pub(crate) fn deepseek(dir: &Path) -> PathBuf {
        let n = |i: u32| dir.join(format!("DS-1214-IQ1_M-{i:05}-of-00003.gguf"));
        let kv = [
            ("general.architecture", json!("deepseek41")),
            ("general.name", json!("DS-1214 GSQ-RCO IQ1_M")),
            ("general.basename", json!("DS-1214")),
            ("general.size_label", json!("384x10B")),
            ("deepseek41.block_count", json!(40)),
            ("deepseek41.context_length", json!(1048576)),
            ("deepseek41.attention.head_count_kv", json!(1)),
            ("deepseek41.attention.key_length", json!(512)),
            ("deepseek41.expert_count", json!(384)),
            ("deepseek41.ple.ngram_size", json!(4)),
        ];
        let kv: Vec<(String, serde_json::Value)> = kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        gguf::write_fixture(&n(1), &kv, &[], 4096).unwrap();
        gguf::write_fixture(&n(2), &[], &["output.weight".into(), "blk.0.attn_q_a.weight".into()], 60_000_000_000).unwrap();
        gguf::write_fixture(&n(3), &[], &["blk.39.attn_q_a.weight".into()], 61_000_000_000).unwrap();
        n(1)
    }
    pub(crate) fn engram(dir: &Path, file: &str, name: &str, size: u64) -> PathBuf {
        let kv: Vec<(String, serde_json::Value)> = if name.is_empty() { vec![] } else { vec![("general.name".into(), json!(name))] };
        gguf::write_fixture(&dir.join(file), &kv, &[gguf::TABLE.into()], size).unwrap();
        dir.join(file)
    }
    pub(crate) fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-parts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_are_taken_apart() {
        assert_eq!(first(Path::new("/m/A-00003-of-00005.gguf")), Path::new("/m/A-00001-of-00005.gguf"));
        assert_eq!(all(Path::new("/m/A.gguf")), [PathBuf::from("/m/A.gguf")]);
        assert_eq!(whole_name("A-B-00001-of-00005.gguf"), Some(("A-B".into(), 5)));
        assert!(is_part("a-00002-OF-00002.GGUF") && !is_part("a-00003-of-00002.gguf") && !is_part("a-2-of-2.gguf"));
    }

    #[test]
    fn a_split_model_is_all_its_parts_and_its_table_is_not_held() {
        let d = temp("sizes");
        let f = deepseek(&d);
        assert_eq!(table(&f), Table::Missing);
        // Another release's table, a coder's, and a model beside it are not its table.
        engram(&d, "other.gguf", "DS-1017 Engram tables", 111_000_000_000);
        engram(&d, "coder.gguf", "DS-1214B Engram tables", 111_000_000_000);
        assert_eq!(table(&f), Table::Missing);
        let t = engram(&d, "DS-1214-Engram-IQ4_NL.gguf", "DS-1214 Engram tables", 110_000_000_000);
        assert_eq!(table(&f), Table::File(t));
        assert_eq!(held_bytes(&f), Some(121_000_004_096));
        assert_eq!(disk_bytes(&f), 231_000_004_096);
        assert!(weights_past_first(&f));
        assert_eq!(missing(&f), None);
        // A nameless table goes by its file's name; the larger one is taken.
        let q8 = engram(&d, "engram-DS-1214-Q8_0.gguf", "", 200_000_000_000);
        assert_eq!(table(&f), Table::File(q8));
        std::fs::remove_file(d.join("DS-1214-IQ1_M-00002-of-00003.gguf")).unwrap();
        assert!(missing(&f).unwrap().1.starts_with("part 2 of 3 is missing from"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_table_among_the_parts_needs_no_flag_and_takes_no_memory() {
        let d = temp("inside");
        let f = deepseek(&d);
        engram(&d, "DS-1214-IQ1_M-00003-of-00003.gguf", "", 110_000_000_000);
        assert_eq!(table(&f), Table::NotNeeded);
        assert_eq!(held_bytes(&f), Some(60_000_004_096));
        let _ = std::fs::remove_dir_all(&d);
    }
}

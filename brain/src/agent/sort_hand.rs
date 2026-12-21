// The Sort and rename Hand (Bob's sort-library.js and hands.js sort_files): puts a folder of music, videos or photos
// into the user's naming pattern for each kind of file (hands.rs fill_pattern, the rules in Settings, Hands), reading
// song tags and episode numbers (../media_tags.rs). A rule with its own folder sends its files there, so Downloads can
// feed a library. It only plans: the rows go on the usual Files card for the user to tick, and files_hand::apply moves
// them, never overwriting, with a journal entry so the whole job can be undone; folders a move left empty are removed.

use super::files_hand::{self, Fx, Plan, Row};
use super::Built;
use crate::{hands, js};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Rows on one card; the rest are planned next time (files already in place are skipped).
pub const MAX_SORT_ROWS: usize = 1000;
/// Entries looked at in one go.
const MAX_SEEN: usize = 50_000;
/// Windows' old limit, kept everywhere so a library can move between computers.
const MAX_PATH: usize = 250;
const PARTIAL: &str = r"\.(crdownload|part|partial|download|tmp|opdownload|!qb|aria2)$";
/// Files that follow their main file (subtitles and lyrics stay with their video or song).
const SIDECARS: &[&str] = &[".srt", ".sub", ".idx", ".ass", ".ssa", ".vtt", ".lrc", ".nfo"];

/// What a sort found besides its rows (sortSummary's parts).
#[derive(Debug, Default, Clone)]
pub struct Extra {
    pub more: usize,
    pub fine: usize,
    pub cut: bool,
}

/// localeCompare with { numeric: true }: case set aside, runs of digits by their value.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n1 = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n1.push(c);
                    x.next();
                }
                let mut n2 = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    n2.push(d);
                    y.next();
                }
                let (t1, t2) = (n1.trim_start_matches('0'), n2.trim_start_matches('0'));
                let o = t1.len().cmp(&t2.len()).then_with(|| t1.cmp(t2));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// All files under dir (and its subfolders when deep), names sorted so a {n} count is the same every time.
fn walk(fx: &Fx, dir: &Path, deep: bool, skip: &[PathBuf]) -> (Vec<PathBuf>, bool) {
    fn go(fx: &Fx, d: &Path, deep: bool, skip: &[PathBuf], files: &mut Vec<PathBuf>, seen: &mut usize) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut list: Vec<std::fs::DirEntry> = rd.flatten().collect();
        list.sort_by(|a, b| natural(&a.file_name().to_string_lossy(), &b.file_name().to_string_lossy()));
        for e in list {
            *seen += 1;
            if *seen > MAX_SEEN {
                return;
            }
            let p = d.join(e.file_name());
            let Ok(t) = e.file_type() else { continue };
            if e.file_name().to_string_lossy().starts_with('.') || t.is_symlink() || fx.sensitive(&p) || skip.iter().any(|s| js::resolve(s) == js::resolve(&p)) {
                continue;
            }
            if t.is_dir() {
                if deep {
                    go(fx, &p, deep, skip, files, seen);
                }
            } else if t.is_file() {
                files.push(p);
            }
        }
    }
    let (mut files, mut seen) = (Vec::new(), 0);
    go(fx, dir, deep, skip, &mut files, &mut seen);
    (files, seen > MAX_SEEN)
}

/// folderGuess: a missing album or artist named after the folders a song sits in (Artist/Album/song.mp3).
fn folder_guess(root: &Path, file: &Path) -> Vec<(&'static str, String)> {
    let rel: Vec<String> = file.parent().and_then(|p| p.strip_prefix(root).ok()).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    let mut out = Vec::new();
    if let Some(a) = rel.last() {
        out.push(("album", a.clone()));
    }
    if rel.len() >= 2 {
        out.push(("artist", rel[rel.len() - 2].clone()));
    }
    out
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
}

/// planSort: { folder, kinds?, subfolders? (default true) } to a plan files_hand::apply understands.
pub fn plan_sort(fx: &Fx, args: &Value) -> Result<(Plan, Extra), String> {
    let folder = args.get("folder").filter(|v| js::truthy(Some(v))).cloned().or_else(|| js::concat_list(args.get("paths")).first().cloned());
    let dir = files_hand::guard_path(fx, folder.as_ref(), true, "That folder")?;
    if !dir.is_dir() {
        return Err(format!("{} is not a folder.", js::ps(&dir)));
    }
    let want: Vec<String> = js::concat_list(args.get("kinds")).iter().map(|k| js::string(Some(k)).to_lowercase()).filter(|k| !k.is_empty()).collect();
    let all = hands::settings(fx.env_cfg())["sortRules"].as_array().cloned().unwrap_or_default();
    let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut rules: Vec<Value> = all.into_iter().filter(|r| r["on"] == true && !s(r, "pattern").is_empty()).collect();
    if !want.is_empty() {
        rules.retain(|r| want.contains(&s(r, "id")) || want.contains(&s(r, "label").to_lowercase()));
    }
    if rules.is_empty() {
        return Err(if want.is_empty() {
            "No naming rules are switched on. Set them in Settings, Hands, under Sort and rename.".to_string()
        } else {
            format!("No naming rule called {} is switched on. They are in Settings, Hands, under Sort and rename.", want.join(", "))
        });
    }
    // A rule's own folder must be one the Hand may use too; if not, its files are shown but blocked.
    let mut dest_why: HashMap<String, String> = HashMap::new();
    for r in &rules {
        let dest = s(r, "dest");
        if !dest.is_empty() {
            if let Err(e) = files_hand::guard_path(fx, Some(&json!(dest)), false, &dest) {
                dest_why.insert(s(r, "id"), format!("The {} folder ({dest}) isn't one I may use: {e}", s(r, "label")));
            }
        }
    }
    let exts: HashSet<String> = rules.iter().flat_map(|r| js::concat_list(r.get("exts")).iter().map(|e| js::string(Some(e))).collect::<Vec<_>>()).collect();
    // Don't sort a rule's destination again when it sits inside the folder being sorted (Downloads/Music).
    let skip: Vec<PathBuf> = rules.iter().map(|r| s(r, "dest")).filter(|d| !d.is_empty() && Path::new(d) != dir).map(PathBuf::from).collect();
    let (files, cut) = walk(fx, &dir, args.get("subfolders") != Some(&Value::Bool(false)), &skip);
    let mut by_dir: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for f in &files {
        by_dir.entry(f.parent().map(Path::to_path_buf).unwrap_or_default()).or_default().push(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let (mut more, mut fine) = (0, 0);
    let clash = |to: &str, from: &str, taken: &mut HashSet<String>| -> String {
        let key = to.to_lowercase();
        if taken.contains(&key) {
            return "Two files would get the same name.".into();
        }
        if Path::new(to).exists() && key != from.to_lowercase() {
            return "Something with that name is already there (nothing is overwritten).".into();
        }
        if js::len16(to) > MAX_PATH {
            return "That name would be too long for Windows.".into();
        }
        taken.insert(key);
        String::new()
    };
    let off = fx.env.machine.as_ref().map_or(0, |m| (m.local_offset)(fx.now));
    let recent = fx.now - 2 * 60_000;
    for file in &files {
        let ext = ext_of(file);
        let fs_ = js::ps(file);
        if !exts.contains(&ext.to_lowercase()) || super::jsre::test(PARTIAL, "i", &fs_) {
            continue;
        }
        let Ok(st) = std::fs::metadata(file) else { continue };
        let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        if mtime > recent {
            continue; // still downloading, or just made
        }
        let mut info = crate::media_tags::media_info(file, st.len(), mtime, off);
        let episode = info.get("isEpisode") == Some(&Value::Bool(true));
        let Some(rule) = hands::rule_for(&rules, &ext, episode) else { continue };
        let rid = s(&rule, "id");
        let tagged = info.get("tagged") == Some(&Value::Bool(true));
        let mut guessed = false;
        if crate::media_tags::media_kind(&ext.to_lowercase()) == "audio" && !tagged {
            for (k, v) in folder_guess(&dir, file) {
                if !js::truthy(info.get(k)) {
                    info.insert(k.into(), json!(v));
                    guessed = true;
                }
            }
        }
        let n = counts.entry(rid.clone()).or_insert(0);
        *n += 1;
        info.insert("n".into(), json!(n.to_string()));
        info.insert("folder".into(), json!(file.parent().and_then(Path::file_name).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()));
        let Some(parts) = hands::fill_pattern(&s(&rule, "pattern"), &info) else { continue };
        let dest = s(&rule, "dest");
        let mut to = if dest.is_empty() { dir.clone() } else { PathBuf::from(&dest) };
        for p in &parts {
            to.push(p);
        }
        let to = js::ps(&to) + &ext;
        if to == fs_ {
            fine += 1;
            continue;
        }
        if rows.len() >= MAX_SORT_ROWS {
            more += 1;
            continue;
        }
        let note = format!("{}{}", s(&rule, "label"), if tagged { "" } else if guessed { ", from its name and folders" } else { ", from its name" });
        let main_why = dest_why.get(&rid).cloned().unwrap_or_else(|| clash(&to, &fs_, &mut taken));
        rows.push(Row { id: (rows.len() + 1).to_string(), op: "move".into(), from: fs_.clone(), to: to.clone(), note, blocked: main_why.clone(), ..Default::default() });
        // Subtitles, lyrics and notes with the same name go with it ("Film.srt", "Film.en.srt").
        let base = file.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let here = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let to_dir = Path::new(&to).parent().map(Path::to_path_buf).unwrap_or_default();
        for sib in by_dir.get(&here).cloned().unwrap_or_default() {
            let sp = Path::new(&sib);
            let sx = ext_of(sp);
            if !SIDECARS.contains(&sx.to_lowercase().as_str()) {
                continue;
            }
            let stem = sp.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            if stem != base && !stem.starts_with(&format!("{base}.")) {
                continue;
            }
            let from = js::ps(&here.join(&sib));
            let sto = js::ps(&to_dir.join(format!("{}{}{sx}", parts[parts.len() - 1], &stem[base.len()..])));
            if sto == from || rows.len() >= MAX_SORT_ROWS {
                continue;
            }
            let blocked = if main_why.is_empty() { clash(&sto, &from, &mut taken) } else { "It stays with its main file.".to_string() };
            rows.push(Row { id: (rows.len() + 1).to_string(), op: "move".into(), from, to: sto, note: format!("goes with {}", file.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()), blocked, ..Default::default() });
        }
    }
    let mut where_: Vec<String> = Vec::new();
    for r in &rules {
        let d = s(r, "dest");
        if !d.is_empty() && !where_.contains(&d) {
            where_.push(d);
        }
    }
    let ds = js::ps(&dir);
    let label = format!("Sort and rename {} file{} in {ds}{}", rows.len(), if rows.len() == 1 { "" } else { "s" }, if where_.is_empty() { String::new() } else { format!(" (some go to {})", where_.join(", ")) });
    let mut prune = vec![ds];
    prune.extend(where_);
    Ok((Plan { action: "sort".into(), label, rows, prune }, Extra { more, fine, cut }))
}

/// sortSummary: what the model is told when the plan is empty, or after it ran.
pub fn summary(x: &Extra) -> String {
    let mut bits = Vec::new();
    if x.fine > 0 {
        bits.push(format!("{} already had the right name", x.fine));
    }
    if x.more > 0 {
        bits.push(format!("{} more to do: ask again after this card and they come next", x.more));
    }
    if x.cut {
        bits.push(format!("the folder is very big, so only the first {MAX_SEEN} entries were looked at"));
    }
    bits.join("; ")
}

/// sort_files' check: the plan (kept for the run) and its Files card, or why not.
pub fn check(fx: &Fx, args: &Value) -> Built<Result<(Plan, Extra, String, Value), String>> {
    if let Err(e) = files_hand::hand_off(fx.env, "sort") {
        return Ok(Err(e));
    }
    let (plan, x) = match plan_sort(fx, args) {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    if plan.rows.is_empty() {
        let s = summary(&x);
        return Ok(Err(format!("Nothing to rename there{}.", if x.fine > 0 { format!(": {s}") } else { " (no files match the naming rules that are on)".to_string() })));
    }
    let (mut text, extra) = files_hand::card(&plan);
    if x.more > 0 {
        text.push_str(&format!(" {} more after this; ask again for the next lot.", x.more));
    }
    Ok(Ok((plan, x, text, extra)))
}

/// sort_files' run: the plan done as approved (the rows ticked), and the lines the model reads.
pub fn run(fx: &Fx, plan: &Plan, x: &Extra, picked: Option<&[String]>, emit: &dyn Fn(Value)) -> Result<String, String> {
    files_hand::hand_off(fx.env, "sort")?;
    let res = files_hand::apply(fx, plan, picked);
    let job = res.job.as_ref().map_or(Value::Null, |j| json!({ "id": j["id"], "label": j["label"] }));
    let failed: Vec<Value> = res.failed.iter().map(|(r, why)| json!({ "from": r.from, "why": why })).collect();
    emit(json!({ "type": "files-done", "job": job, "done": res.done.len(), "failed": failed }));
    let mut lines = vec![format!("{}: {} done.", plan.label, res.done.len())];
    if !res.failed.is_empty() {
        let shown: Vec<String> = res.failed.iter().take(20).map(|(r, why)| format!("{} ({why})", r.from)).collect();
        let rest = if res.failed.len() > 20 { format!("; and {} more", res.failed.len() - 20) } else { String::new() };
        lines.push(format!("Not done: {}{rest}", shown.join("; ")));
    }
    let skipped = plan.rows.len() - res.done.len() - res.failed.len();
    if skipped > 0 {
        lines.push(format!("{skipped} left as they were (blocked or not ticked)."));
    }
    let extra = summary(x);
    if !extra.is_empty() {
        lines.push(format!("Also: {extra}."));
    }
    if let Some(j) = &res.job {
        lines.push(format!("Undo id: {} (the user can also press Undo).", js::string(j.get("id"))));
    }
    Ok(lines.join("\n"))
}

/// The Sort and rename part of the Hands line (hands.js handsPrompt).
pub fn prompt_part(env: &super::Env) -> Built<String> {
    if !hands::hand_on(&env.cfg, "sort", super::hands_run::os_key(env)) {
        return Ok(String::new());
    }
    let Some(m) = env.machine.as_ref() else { return super::unsupported("the Sort and rename Hand's line without the computer's details") };
    let roots = hands::hands_roots(&hands::Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() });
    let shown = if roots.is_empty() { "(no folders ticked yet)".to_string() } else { roots.join("; ") };
    let rules: Vec<String> = hands::settings(&env.cfg)["sortRules"].as_array().into_iter().flatten().filter(|r| r["on"] == true && js::truthy(r.get("pattern"))).map(|r| js::string(r.get("label"))).collect();
    Ok(format!(" Sort and rename: sort_files works in {shown} with {}'s rules from Settings ({}); only they change them.", super::who(&env.cfg), if rules.is_empty() { "none on".to_string() } else { rules.join(", ") }))
}

#[cfg(test)]
mod tests {
    use super::natural;
    use std::cmp::Ordering;

    #[test]
    fn numbers_in_names_sort_by_value() {
        assert_eq!(natural("track2", "track10"), Ordering::Less);
        assert_eq!(natural("B", "a"), Ordering::Greater);
    }
}

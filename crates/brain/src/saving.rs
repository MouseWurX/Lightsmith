// Writing Bob's files the way his Node brain writes them (saving.js saveFile, util.js writeJsonAtomic, the plain
// writeFileSync + rename some modules use), for the write routes that switch over at the cut-over.
//
// The text is what JSON.stringify gives: compact, or spaced with 1 or 2 spaces. Whole numbers carry no fraction, as
// JavaScript has one kind of number (js::normalize does that when Bob's files are read).

use serde_json::Value;
use std::path::Path;

/// JSON.stringify(v): no spaces.
pub fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// JSON.stringify(v, null, n).
pub fn spaced(v: &Value, n: usize) -> String {
    crate::agent::file_tools::json_spaced(v, n)
}

/// saving.js saveFile: the words go to a temp file beside the real one, then take its name in one step, so a crash
/// never leaves half a file. Node saves from one thread; here threads save at once (two routine runs ending
/// together), so each save has a temp file of its own (the process id and a count), never one shared by the process.
pub fn save_file(file: &Path, text: &str) -> std::io::Result<()> {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // A chat's files are kept scrambled while Lock my chats and memory is on, or for a person with a passcode.
    if let Some(r) = crate::vault::chats_bytes(file, text) {
        let bytes = r.map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string()))?;
        return crate::vault::save_bytes(file, &bytes);
    }
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_file_name(format!("{name}.{}-{n}-ls.bob-tmp", std::process::id()));
    // turn-changes.js watchSaves: every save inside a chat turn is one of the turn's changes, so Undo can take it back.
    crate::agent::turn_changes::before_change(file);
    std::fs::write(&tmp, text)?;
    // Windows may hold the old file a moment (a virus scanner, the search indexer): copy over it then.
    if let Err(e) = std::fs::rename(&tmp, file) {
        let copied = std::fs::copy(&tmp, file).map(|_| ());
        let _ = std::fs::remove_file(&tmp);
        copied.map_err(|_| e)?;
    }
    crate::agent::turn_changes::after_change(file);
    Ok(())
}

/// A JSON file written whole (writeJsonAtomic and the module writers alike).
pub fn save_json(file: &Path, v: &Value, spaces: usize) -> std::io::Result<()> {
    save_file(file, &if spaces == 0 { compact(v) } else { spaced(v, spaces) })
}

/// saving.js oneWriter: read, change and save a file as one step while another program on the same folder (Bob's
/// Node brain, another Lightsmith) waits its turn. The lock is `<file>.lock`, made only if it isn't there, holding
/// "<process id> <milliseconds>" as Node writes it. A lock older than 15 seconds, or whose program is gone, is taken
/// over; after 2 seconds of waiting, or where no lock can be made (a read-only folder), the work goes on without one.
/// Threads of this program take turns on the same lock as two programs do.
pub fn one_writer<T>(file: &Path, f: impl FnOnce() -> T) -> T {
    one_writer_waiting(file, 2000, f)
}

/// one_writer with its own longest wait (Bob's is 2 seconds; after it the write goes ahead without the lock).
fn one_writer_waiting<T>(file: &Path, wait_ms: i64, f: impl FnOnce() -> T) -> T {
    const STALE_MS: i64 = 15_000;
    let lock = {
        let mut s = file.as_os_str().to_owned();
        s.push(".lock");
        std::path::PathBuf::from(s)
    };
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let me = std::process::id();
    let start = crate::js::now_ms() as i64;
    let mut mine = false;
    loop {
        let now = crate::js::now_ms() as i64;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(mut h) => {
                use std::io::Write;
                // One write, so another reader never sees the program number without its time.
                let _ = h.write_all(format!("{me} {now}").as_bytes());
                mine = true;
                break;
            }
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => break,
            Err(_) => {}
        }
        let stale = match std::fs::read_to_string(&lock) {
            // Just made, its words not written yet: another program holds it.
            Ok(t) if t.trim().is_empty() => std::fs::metadata(&lock).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_millis() as i64 >= STALE_MS),
            Ok(t) => {
                let mut p = t.split(' ').map(|x| x.trim().parse::<i64>().ok());
                match (p.next().flatten(), p.next().flatten()) {
                    (Some(pid), Some(at)) => now - at >= STALE_MS || (pid > 0 && pid != i64::from(me) && !crate::forge_run::alive(pid as u32)),
                    // Half written: held, unless the file itself is old.
                    _ => std::fs::metadata(&lock).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_millis() as i64 >= STALE_MS),
                }
            }
            // Gone between the two looks: try to take it again, never remove what another just made.
            Err(_) if now - start < wait_ms => continue,
            Err(_) => break,
        };
        if stale {
            let _ = std::fs::remove_file(&lock);
            continue;
        }
        if now - start >= wait_ms {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let out = f();
    if mine {
        let _ = std::fs::remove_file(&lock);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_writer_takes_turns_and_takes_over_a_stale_lock() {
        let d = std::env::temp_dir().join(format!("ls-one-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("reminders.json");
        let lock = d.join("reminders.json.lock");
        // Held while the work runs, gone after.
        let seen = one_writer(&file, || std::fs::read_to_string(&lock).unwrap());
        assert!(seen.starts_with(&format!("{} ", std::process::id())));
        assert!(!lock.exists());
        // A lock left from long ago (a program that ended mid-save) is taken over at once.
        std::fs::write(&lock, format!("{} 1000", std::process::id())).unwrap();
        let t0 = std::time::Instant::now();
        one_writer(&file, || ());
        assert!(t0.elapsed() < std::time::Duration::from_secs(1));
        assert!(!lock.exists());
        // Four threads changing a count never lose a step.
        std::fs::write(&file, "0").unwrap();
        let hs: Vec<_> = (0..4)
            .map(|_| {
                let f = file.clone();
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        // A long wait, so a slow test machine never gives up on the lock: this checks the turns.
                        one_writer_waiting(&f, 60_000, || {
                            let n: u32 = std::fs::read_to_string(&f).unwrap().parse().unwrap();
                            std::fs::write(&f, (n + 1).to_string()).unwrap();
                        });
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "40");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn text_is_json_stringify() {
        let v = json!({ "a": [1, { "b": "x\ny" }], "c": {}, "d": [] });
        assert_eq!(compact(&v), r#"{"a":[1,{"b":"x\ny"}],"c":{},"d":[]}"#);
        assert_eq!(spaced(&v, 2), "{\n  \"a\": [\n    1,\n    {\n      \"b\": \"x\\ny\"\n    }\n  ],\n  \"c\": {},\n  \"d\": []\n}");
    }

    #[test]
    fn a_save_replaces_the_file_whole() {
        let d = std::env::temp_dir().join(format!("ls-saving-{}", std::process::id()));
        let f = d.join("x").join("a.json");
        save_json(&f, &json!({ "n": 1 }), 1).unwrap();
        save_json(&f, &json!({ "n": 2 }), 1).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n \"n\": 2\n}");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Threads of one brain saving the same file at once (two routine runs ending together) each use a temp file of
    /// their own, so a reader always finds one whole save and no save fails.
    #[test]
    fn saves_from_several_threads_never_mix() {
        let d = std::env::temp_dir().join(format!("ls-saving-race-{}", std::process::id()));
        let f = d.join("state.json");
        save_json(&f, &json!({ "n": 0, "pad": "x".repeat(4000) }), 1).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (f, stop) = (f.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut bad = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    if let Ok(t) = std::fs::read_to_string(&f) {
                        if serde_json::from_str::<Value>(&t).is_err() {
                            bad += 1;
                        }
                    }
                }
                bad
            })
        };
        let writers: Vec<_> = (0..8)
            .map(|i| {
                let f = f.clone();
                std::thread::spawn(move || (0..200).filter(|j| save_json(&f, &json!({ "n": i * 1000 + j, "pad": "x".repeat(4000) }), 1).is_err()).count())
            })
            .collect();
        let failed: usize = writers.into_iter().map(|w| w.join().unwrap()).sum();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let bad = reader.join().unwrap();
        assert_eq!((failed, bad), (0, 0), "saves failed, and reads found half a file");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
        let _ = std::fs::remove_dir_all(&d);
    }
}

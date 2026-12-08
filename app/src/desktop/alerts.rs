//! Notifications (Settings, General, Notifications; off unless turned on): a system notification when a reply
//! finishes or an approval waits while the window is in the background. Bob's Alerts switch, done by the window.
use serde_json::Value;

/// What to say for one brain event, if it deserves a notification: (title, text).
pub fn alert_for(ev: &Value) -> Option<(String, String)> {
    let s = |k: &str| ev.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    match s("type").as_str() {
        // A card brought back when a chat is opened again is not new.
        "approval" if ev.get("replay").and_then(|r| r.as_bool()) != Some(true) => {
            let text = ev.get("ask").and_then(|a| a.get("question")).and_then(|q| q.as_str()).map(str::to_string).unwrap_or_else(|| s("text"));
            Some(("An approval is waiting".into(), short(&text, "Open Lightsmith to answer it.")))
        }
        "final" => Some(("Reply ready".into(), short(&s("text"), "Open Lightsmith to read it."))),
        _ => None,
    }
}

/// The first line of `text`, at most 140 characters, or `empty` when there is none.
pub fn short(text: &str, empty: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() { return empty.into(); }
    let mut out: String = line.chars().take(140).collect();
    if line.chars().count() > 140 { out.push_str("..."); }
    out
}

/// Only while the switch is on and you are not looking at the window (in the background, minimized or hidden).
pub fn wanted(on: bool, window_active: bool) -> bool { on && !window_active }

/// Shows the notification on a worker, so a slow notification service never holds the window.
pub fn show(title: String, text: String) {
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.appname("Lightsmith").summary(&title).body(&text);
        if let Err(e) = n.show() { eprintln!("Lightsmith: couldn't show a notification: {}", e); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn approvals_and_finished_replies_alert_and_nothing_else_does() {
        let (t, x) = alert_for(&json!({ "type": "approval", "id": "a1", "text": "Run npm test" })).unwrap();
        assert_eq!((t.as_str(), x.as_str()), ("An approval is waiting", "Run npm test"));
        let (_, q) = alert_for(&json!({ "type": "approval", "text": "x", "ask": { "question": "Which colour?" } })).unwrap();
        assert_eq!(q, "Which colour?");
        assert!(alert_for(&json!({ "type": "approval", "text": "Run", "replay": true })).is_none());
        let (t, x) = alert_for(&json!({ "type": "final", "text": "\n  Sunny, 20 C.\nMore." })).unwrap();
        assert_eq!((t.as_str(), x.as_str()), ("Reply ready", "Sunny, 20 C."));
        assert_eq!(alert_for(&json!({ "type": "final", "text": " " })).unwrap().1, "Open Lightsmith to read it.");
        for t in ["token", "done", "status", "quick-lost"] { assert!(alert_for(&json!({ "type": t, "text": "x" })).is_none()); }
        assert_eq!(short(&"a".repeat(200), "").chars().count(), 143);
    }

    #[test]
    fn only_when_on_and_the_window_is_in_the_background() {
        assert!(wanted(true, false));
        assert!(!wanted(true, true));
        assert!(!wanted(false, false));
    }
}

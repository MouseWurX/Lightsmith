// The requests room (room-gate.js): what other people ask for in a public room (Discord) waits here for the owner's OK.
// Nothing runs until it is accepted, and it stays until it is answered, through restarts too. "Auto-accept" (off unless
// switched on) skips the wait.
//
// It is also the room's own chat: every request and reply, kept in rooms/<room>.json in the data folder, never in the
// chats folder, so the owner's chats, memory, notes and search never read it. It pops nothing up and sends nothing.

use crate::js;
use serde_json::{json, Value};
use std::path::PathBuf;

pub const MAX_WAITING: usize = 30;
pub const MAX_PER_PERSON: usize = 3;
/// Channel talk kept with "Show the whole channel" on.
pub const MAX_HEARD: usize = 300;
pub const MAX_LOG: usize = 400;
const MAX_TEXT: usize = 4000;

pub fn clean(s: &str, n: usize) -> String {
    js::slice(&s.chars().filter(|c| !(('\0'..='\u{8}').contains(c) || ('\u{b}'..='\u{1f}').contains(c))).collect::<String>(), n)
}

/// Why a request wasn't taken.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// The room has too many waiting.
    Full,
    /// This person has.
    Person,
}

/// Someone's request as it comes in.
pub struct Ask<'a> {
    pub who: &'a str,
    pub name: &'a str,
    pub place: &'a str,
    pub place_name: &'a str,
    pub text: &'a str,
    pub kind: &'a str,
    /// Where the answer goes; never shown.
    pub back: Value,
}

pub struct RoomGate {
    file: Option<PathBuf>,
    room: &'static str,
    pub lines: Vec<Value>,
    /// Why the last save failed, for the log.
    pub trouble: Option<String>,
}

fn waits(l: &Value) -> bool {
    l["kind"] == "ask" && l["state"] == "waiting"
}

impl RoomGate {
    pub fn open(room: &'static str, dir: Option<PathBuf>) -> RoomGate {
        let file = dir.map(|d| d.join("rooms").join(format!("{room}.json")));
        let lines = file.as_deref().and_then(js::read_json).and_then(|v| v["lines"].as_array().cloned()).unwrap_or_default().into_iter().filter(|l| l["id"].is_string()).collect();
        RoomGate { file, room, lines, trouble: None }
    }

    fn save(&mut self) {
        let Some(f) = &self.file else { return };
        let r = (|| {
            if let Some(d) = f.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = f.with_extension("json.tmp");
            std::fs::write(&tmp, json!({ "lines": self.lines }).to_string())?;
            std::fs::rename(&tmp, f)
        })();
        self.trouble = r.err().map(|e| format!("couldn't save the {} room: {}", self.room, e.kind()));
    }

    /// The oldest answered lines go first; a waiting request is never trimmed away.
    fn trim(&mut self) {
        while self.lines.len() > MAX_LOG {
            let Some(i) = self.lines.iter().position(|l| !waits(l)) else { break };
            self.lines.remove(i);
        }
    }

    fn push(&mut self, l: Value) -> Value {
        self.lines.push(l.clone());
        self.trim();
        self.save();
        l
    }

    pub fn waiting(&self) -> usize {
        self.lines.iter().filter(|l| waits(l)).count()
    }

    fn find(&mut self, id: &str) -> Option<&mut Value> {
        self.lines.iter_mut().find(|l| l["id"] == id && l["kind"] == "ask")
    }

    pub fn ask(&mut self, id: String, now: i64, a: Ask, auto: bool) -> Result<Value, Refused> {
        if !auto {
            if self.waiting() >= MAX_WAITING {
                return Err(Refused::Full);
            }
            if self.lines.iter().filter(|l| waits(l) && l["who"] == a.who).count() >= MAX_PER_PERSON {
                return Err(Refused::Person);
            }
        }
        let name = Some(clean(a.name, 40)).filter(|n| !n.is_empty()).unwrap_or_else(|| "someone".into());
        let mut l = json!({
            "id": id, "kind": "ask", "at": now, "who": clean(a.who, 40), "name": name, "where": clean(a.place, 80), "whereName": clean(a.place_name, 100),
            "text": clean(a.text, MAX_TEXT), "type": clean(a.kind, 20), "ref": a.back, "state": if auto { "accepted" } else { "waiting" }
        });
        if auto {
            l["auto"] = json!(true);
            l["answeredAt"] = json!(now);
        }
        Ok(self.push(l))
    }

    /// Accept or Decline: only a waiting request, once.
    pub fn answer(&mut self, id: &str, ok: bool, now: i64) -> Result<Value, String> {
        let Some(l) = self.find(id) else { return Err("not found".into()) };
        if l["state"] != "waiting" {
            return Err(format!("already {}", l["state"].as_str().unwrap_or("answered")));
        }
        l["state"] = json!(if ok { "accepted" } else { "declined" });
        l["answeredAt"] = json!(now);
        let l = l.clone();
        self.save();
        Ok(l)
    }

    pub fn started(&mut self, id: &str, job: &str) {
        if let Some(l) = self.find(id) {
            l["jobId"] = json!(job);
            l["state"] = json!("working");
            self.save();
        }
    }

    pub fn reply(&mut self, new_id: String, to: &str, text: &str, failed: bool, files: usize, now: i64) {
        if let Some(l) = self.find(to) {
            l["state"] = json!(if failed { "failed" } else { "done" });
            l["doneAt"] = json!(now);
        }
        let mut l = json!({ "id": new_id, "kind": "bob", "at": now, "to": to, "text": clean(text, MAX_TEXT), "files": files });
        if failed {
            l["failed"] = json!(true);
        }
        self.push(l);
    }

    /// Something the owner typed on a channel's page and the bot posted.
    pub fn said(&mut self, id: String, place: &str, place_name: &str, text: &str, now: i64) -> Value {
        self.push(json!({ "id": id, "kind": "me", "at": now, "where": clean(place, 80), "whereName": clean(place_name, 100), "text": clean(text, MAX_TEXT) }))
    }

    /// "Show the whole channel": a message that didn't call the bot, at most MAX_HEARD of them.
    pub fn heard(&mut self, id: String, who: &str, name: &str, place: &str, place_name: &str, text: &str, now: i64) {
        let name = Some(clean(name, 40)).filter(|n| !n.is_empty()).unwrap_or_else(|| "someone".into());
        self.lines.push(json!({ "id": id, "kind": "heard", "at": now, "who": clean(who, 40), "name": name, "where": clean(place, 80), "whereName": clean(place_name, 100), "text": clean(text, MAX_TEXT) }));
        let mut over = self.lines.iter().filter(|l| l["kind"] == "heard").count().saturating_sub(MAX_HEARD);
        self.lines.retain(|l| {
            let drop = over > 0 && l["kind"] == "heard";
            over -= usize::from(drop);
            !drop
        });
        self.trim();
        self.save();
    }

    pub fn forget_heard(&mut self) {
        let n = self.lines.len();
        self.lines.retain(|l| l["kind"] != "heard");
        if self.lines.len() != n {
            self.save();
        }
    }

    /// Empties the room; waiting requests stay.
    pub fn clear(&mut self) {
        self.lines.retain(waits);
        self.save();
    }

    pub fn view(&self) -> Value {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|l| {
                let mut l = l.clone();
                if let Some(o) = l.as_object_mut() {
                    o.shift_remove("ref");
                }
                l
            })
            .collect();
        json!({ "room": self.room, "waiting": self.waiting(), "lines": lines })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(who: &str) -> Ask<'_> {
        Ask { who, name: "Sam", place: "1", place_name: "general", text: "hi\u{1}", kind: "chat", back: json!({ "messageId": "9" }) }
    }

    #[test]
    fn a_request_waits_is_answered_once_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("ls-gate-{}", std::process::id()));
        let mut g = RoomGate::open("discord", Some(dir.clone()));
        let l = g.ask("a".into(), 5, ask("7"), false).unwrap();
        assert_eq!((l["state"].as_str(), l["text"].as_str()), (Some("waiting"), Some("hi")));
        let mut g = RoomGate::open("discord", Some(dir.clone()));
        assert_eq!(g.waiting(), 1);
        assert!(g.view()["lines"][0].get("ref").is_none(), "where the answer goes isn't shown");
        g.clear();
        assert_eq!(g.waiting(), 1, "Clear keeps what waits");
        assert_eq!(g.answer("a", true, 6).unwrap()["ref"]["messageId"], "9");
        assert_eq!(g.answer("a", false, 7).unwrap_err(), "already accepted");
        assert_eq!(g.answer("zz", true, 7).unwrap_err(), "not found");
        g.started("a", "job1");
        g.reply("b".into(), "a", "hello", false, 0, 8);
        assert_eq!((g.lines[0]["state"].as_str(), g.lines[1]["text"].as_str()), (Some("done"), Some("hello")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_room_says_so_and_channel_talk_never_pushes_requests_out() {
        let mut g = RoomGate::open("discord", None);
        for i in 0..MAX_PER_PERSON {
            g.ask(format!("p{i}"), 1, ask("7"), false).unwrap();
        }
        assert_eq!(g.ask("x".into(), 1, ask("7"), false).unwrap_err(), Refused::Person);
        for i in 0..MAX_WAITING - MAX_PER_PERSON {
            g.ask(format!("q{i}"), 1, ask(&format!("person{i}")), false).unwrap();
        }
        assert_eq!(g.ask("x".into(), 1, ask("new"), false).unwrap_err(), Refused::Full);
        for i in 0..MAX_HEARD + 200 {
            g.heard(format!("h{i}"), "8", "Al", "1", "general", "talk", 2);
        }
        assert_eq!((g.waiting(), g.lines.len()), (MAX_WAITING, MAX_WAITING + MAX_HEARD));
        assert!(g.lines.iter().any(|l| l["id"] == format!("h{}", MAX_HEARD + 199)));
        g.forget_heard();
        assert_eq!(g.lines.len(), MAX_WAITING);
    }
}

//! People on this computer (Bob's profiles.js and users-switch.js, on GET/POST /api/everyday/profiles and POST
//! /api/users/switch). Off unless "User profiles" is on (Settings, Data and privacy). Each person sees only their own
//! chats, memory and keys; Guest keeps nothing. Models, downloads and Gaming mode are shared.
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Person { pub id: String, pub name: String, pub passcode: bool }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct People {
    pub on: bool,
    /// "main" (the owner), "guest", or a person's id.
    pub current: String,
    pub owner: String,
    pub owner_locked: bool,
    pub list: Vec<Person>,
    pub max: usize,
    pub min_code: usize,
}

impl People {
    pub fn read(v: &Value) -> People {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        People {
            on: v.get("on").and_then(|x| x.as_bool()) == Some(true),
            current: if s("current").is_empty() { "main".into() } else { s("current") },
            owner: if s("ownerName").is_empty() { "Owner".into() } else { s("ownerName") },
            owner_locked: v.get("lockOn").and_then(|x| x.as_bool()) == Some(true),
            list: v.get("list").and_then(|l| l.as_array()).into_iter().flatten().map(|p| Person {
                id: p.get("id").and_then(|x| x.as_str()).unwrap_or("").into(),
                name: p.get("name").and_then(|x| x.as_str()).unwrap_or("").into(),
                passcode: p.get("passcode").and_then(|x| x.as_bool()) == Some(true),
            }).filter(|p| !p.id.is_empty()).collect(),
            max: v.get("max").and_then(|x| x.as_u64()).unwrap_or(8) as usize,
            min_code: v.get("minLength").and_then(|x| x.as_u64()).unwrap_or(4) as usize,
        }
    }

    /// The owner first, then each person, as cards.
    pub fn cards(&self) -> Vec<Person> {
        let mut out = vec![Person { id: "main".into(), name: self.owner.clone(), passcode: self.owner_locked }];
        out.extend(self.list.iter().cloned());
        out
    }

    pub fn current_name(&self) -> String {
        match self.current.as_str() {
            "main" => self.owner.clone(),
            "guest" => "Guest".into(),
            id => self.list.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| "Someone".into()),
        }
    }

    /// Only the owner adds, renames and removes people.
    pub fn owner_in(&self) -> bool { self.current == "main" }

    /// Whether switching to `id` needs their passcode typed here. Back to the owner with the lock on goes through
    /// the lock screen instead.
    pub fn needs_code(&self, id: &str) -> bool {
        id != self.current && id != "main" && self.list.iter().any(|p| p.id == id && p.passcode)
    }
}

pub fn switch_body(who: &str, code: &str) -> Value { json!({ "who": who, "code": code }) }
pub fn add_body(name: &str, code: &str) -> Value { if code.is_empty() { json!({ "add": name.trim() }) } else { json!({ "add": name.trim(), "passcode": code }) } }
pub fn rename_body(id: &str, name: &str) -> Value { json!({ "rename": id, "name": name.trim() }) }
pub fn remove_body(id: &str) -> Value { json!({ "remove": id }) }

/// What the switch's answer means: the lock screen comes next, or the new person is in.
pub fn switched(v: &Value) -> &'static str {
    if v.get("lock").and_then(|l| l.as_bool()) == Some(true) { "Locked. Type the owner's passcode on the lock screen." } else { "Switched." }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_people_and_who_is_in() {
        let p = People::read(&json!({ "on": true, "current": "p2", "ownerName": "Sam", "lockOn": true, "list": [
            { "id": "p1", "name": "Ana", "passcode": false }, { "id": "p2", "name": "Lee", "passcode": true }, { "name": "no id" } ], "max": 8, "minLength": 4 }));
        assert!(p.on);
        assert_eq!(p.current_name(), "Lee");
        assert_eq!(p.cards().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Sam", "Ana", "Lee"]);
        assert!(!p.owner_in());
        assert!(!p.needs_code("p1"));
        assert!(!p.needs_code("p2"), "already in");
        assert!(!p.needs_code("main"), "the owner goes through the lock screen");
        let q = People { current: "main".into(), ..p.clone() };
        assert!(q.needs_code("p2"));
        assert_eq!(People::read(&json!({})).current_name(), "Owner");
        assert_eq!(People::read(&json!({ "current": "guest" })).current_name(), "Guest");
    }

    #[test]
    fn bodies_match_bobs_routes() {
        assert_eq!(switch_body("p1", ""), json!({ "who": "p1", "code": "" }));
        assert_eq!(add_body(" Ana ", ""), json!({ "add": "Ana" }));
        assert_eq!(add_body("Ana", "1234"), json!({ "add": "Ana", "passcode": "1234" }));
        assert_eq!(rename_body("p1", "Anna"), json!({ "rename": "p1", "name": "Anna" }));
        assert_eq!(remove_body("p1"), json!({ "remove": "p1" }));
        assert_eq!(switched(&json!({ "lock": true })), "Locked. Type the owner's passcode on the lock screen.");
        assert_eq!(switched(&json!({ "ok": true })), "Switched.");
    }
}

// Pictures the user attached to a message (brain-turns.js look, brain-run-on.js runOn) and the plain-English picture
// edit (intent.js wantsPictureEdit, recentPicture, editHint).
//
// An attached picture is on the reference shelf (refs.rs) under "chat". Before the brain answers, the eyes brain
// (models.eyes), when one is set, describes it once; the description is kept on the shelf (seen) and goes into the
// message, so even a brain that can't see works with it. With no eyes brain, the picture itself goes to the chat brain
// as an image part (request.rs), which needs the brain's picture reader (mmproj, loaded by engine/args.rs).

use super::jsre;
use serde_json::Value;
use std::path::Path;

/// What the eyes brain is asked about each picture (brain-turns.js look).
pub const EYES_ASK: &str = "Describe this picture for an artist who has to draw it again: who or what is in it, their look (face, hair, build, clothes, colours), the setting, the lighting and the art style. Plain sentences, under 150 words.";

/// The pictures attached to a job: its ids found on the shelf, at most 4 (brain-turns.js startTurn).
pub fn pics_of(inn: &Path, refs: &[Value]) -> Vec<Value> {
    refs.iter().filter_map(|id| crate::refs::find(inn, &crate::js::string(Some(id)))).take(4).collect()
}

/// The line one attached picture adds to the message (brain-turns.js look). `seen` is what the eyes brain said.
pub fn pic_note(r: &Value, seen: &str) -> String {
    let name = crate::js::string(r.get("name"));
    let kind = crate::js::string(r.get("kind"));
    format!(
        "[Attached picture \"{name}\" ({kind}{}). It can be used as a reference by that name.{}]",
        if kind == "chat" { ", not on the shelf" } else { "" },
        if seen.is_empty() { String::new() } else { format!(" What it shows: {seen}") }
    )
}

const CHANGE: &str = r"\b(?:edit|change|alter|modify|tweak|adjust|fix|touch(?:\s|-)?(?:it |this |that |him |her )?up|retouch|re-?colou?r|restyle|redo|rework|replace|swap|remove|erase|delete|lose|ditch|get rid of|take (?:\w+ ){0,3}(?:out|away|off)|cut (?:\w+ ){0,3}out|clean (?:\w+ ){0,2}up|crop|brighten|darken|lighten|sharpen|blur|upscale|enhance|photoshop|colou?ri[sz]e|add|put|stick|give (?:him|her|them|it|this|that|the \w+)|make (?:it|him|her|them|me|us|this|that|his|her|their|its|the \w+)|turn (?:it|him|her|them|this|that|the \w+)|(?:look|looks|looking) (?:like|more|less)|(?:a|another) version|instead|but (?:with|at|in|as|without|make|change|add|lose|remove)|without the|(?:with|minus) (?:a|an|the|some) )";
const WISH: &str = r"\b(?:want|wish|should|could|would|can|try|instead|again|style of|in the style|more|less|bigger|smaller|larger|older|younger|taller|shorter|wider|zoom\w*|colou?r\w*|brighter|darker|warmer|cooler)\b";
const POINTS_BACK: &str = r"\b(?:it|its|this|that|these|those|him|his|her|hers|them|their|he|she|they|the (?:picture|image|photo|pic|one|painting|drawing|background|sky|colou?rs?|lighting|light|face|hair|hat|guy|girl|man|woman|cat|dog|tree|person|people)|last (?:one|picture|image|pic)|the (?!report|email|letter|file|doc\w*|song|code|list|message|text|story|essay|reply|answer|script|table|plan|bug|game|app|test\w*|server|folder)\w+)\b";
const NEW_PICTURE: &str = r"\b(?:new|another|fresh|separate|different|second)\s+(?:one|picture|image|pic|photo|painting|drawing|wallpaper)\b|\bfrom scratch\b|\b(?:draw|paint|sketch|doodle|create|generate|render|make)\s+(?:me\s+)?(?:a|an|some|two|three|\d+)\s+(?!version\b|copy\b|variant\b|edit\b)";
const ASKING: &str = r"^\s*(?:what|who|where|when|why|which|is|are|does|do|did|how (?:old|many|much|big)|can you (?:see|tell|describe|read|identify)|describe|tell me|explain|i (?:want|need|would like|'d like) to know|rate|thoughts)\b(?![^?]*\b(?:make|change|edit|turn|add|remove|put|give)\b)";
const OTHER_JOB: &str = r"\b(?:animate|animation|bring (?:it|this|that|her|him) to life|(?:make|have) (?:it|this|that|him|her) (?:move|dance|talk|walk)|video|clip|gif|movie|song|music|sound|location|gps|metadata|exif|hidden details|pdf|convert|rename|move (?:it|this|them) (?:to|into)|zip|send|email|post it|upload|remind\w*|reminders?|calendar|notes?|to-?do|lists?|remember|memory|shelf|save)\b";

/// intent.js wantsPictureEdit: the user wants a picture changed, one attached now (`pic`) or one from a moment ago
/// (`recent`). False when nothing points at a picture, so ordinary chat never turns into an edit.
pub fn wants_picture_edit(text: &str, pic: bool, recent: bool) -> bool {
    let t = crate::js::trim(text);
    if t.is_empty() || (!pic && !recent) {
        return false;
    }
    if jsre::test(OTHER_JOB, "i", t) || jsre::test(NEW_PICTURE, "i", t) || jsre::test(ASKING, "i", t) {
        return false;
    }
    if !pic && jsre::test(r"\b(?:report|email|letter|file|doc\w*|song|lyrics|code|message|text|story|essay|reply|answer|script|table|plan|poem|summary|list)\b", "i", t) {
        return false;
    }
    if jsre::test(r"^\s*(?:this|that|same)\b.*\bbut\b", "i", t) {
        return true;
    }
    if !jsre::test(CHANGE, "i", t) && !jsre::test(WISH, "i", t) {
        return false;
    }
    pic || jsre::test(POINTS_BACK, "i", t)
        || jsre::test(r"^\s*(?:now|ok(?:ay)?|good|nice|great|love it|perfect|cool|yes|yeah|hmm+|actually|try again|again|but)\b", "i", t)
        || (jsre::test(r"^\s*(?:add|remove|lose|put|give|swap|replace|change|make)\b", "i", t) && t.split_whitespace().count() <= 6)
}

/// intent.js recentPicture: the name of the newest picture in this chat from just before this message (one the user
/// attached, or one Bob made), looking back at most 8 messages. `find_ref` finds a shelf picture by id, `find_painted`
/// a made picture by name.
pub fn recent_picture(msgs: &[Value], find_ref: &dyn Fn(&str) -> Option<String>, find_painted: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    for m in msgs.iter().rev().take(8) {
        if m.is_null() || crate::js::truthy(m.get("hidden")) {
            continue;
        }
        if m["role"] == "assistant" {
            if let Some(media) = m.get("media").and_then(Value::as_array) {
                let img = media.iter().rev().find(|x| x["type"] == "image" && crate::js::truthy(x.get("name")));
                if let Some(p) = img.and_then(|x| find_painted(&crate::js::string(x.get("name")))) {
                    return Some(p);
                }
            }
        }
        if m["role"] == "user" {
            if let Some(last) = m.get("refs").and_then(Value::as_array).and_then(|r| r.last()) {
                if let Some(r) = find_ref(&crate::js::string(Some(last))) {
                    return Some(r);
                }
            }
        }
    }
    None
}

/// intent.js editHint: the plain hint the brain gets with the message when it's a picture edit.
pub fn edit_hint(names: &[String]) -> String {
    let list = names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    format!("[This is a picture edit. Call make_image with reference [{list}] and a short instruction saying only what to change (not a description of the whole picture). Don't paint a new picture.]")
}

/// brain-making.js findPicture for a name a made picture carries: a painted file in Bob's output folders, or a name on
/// the shelf. (A full path to a picture elsewhere, behind the pictureFromFile switch, is left to make_image.)
pub fn find_painted(env: &super::Env, name: &str) -> Option<String> {
    let n = crate::js::trim(name).trim_matches(|c| c == '"' || c == '\'').to_string();
    let base = n.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
    if jsre::test(r"\.(png|jpe?g|webp)$", "i", &base) {
        let file = match env.machine.as_ref() {
            Some(m) => crate::files::find_output(&env.cfg, m, &base),
            None => Path::new(env.cfg.get("painterDir").and_then(Value::as_str).unwrap_or("")).join(&base),
        };
        if file.exists() {
            return Some(base);
        }
    }
    crate::refs::find(&env.home.inn_dir, &n).map(|r| crate::js::string(r.get("name")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edits_are_told_apart_from_questions_and_new_pictures() {
        assert!(wants_picture_edit("make her hair red", true, false));
        assert!(wants_picture_edit("now make the sky purple", false, true));
        assert!(wants_picture_edit("this but at night", false, true));
        assert!(!wants_picture_edit("what is in this picture?", true, false));
        assert!(!wants_picture_edit("draw me a dragon", false, true));
        assert!(!wants_picture_edit("make the report shorter", false, true));
        assert!(!wants_picture_edit("make her hair red", false, false));
        assert!(!wants_picture_edit("animate it", true, false));
    }

    #[test]
    fn the_newest_picture_is_found_within_eight_messages() {
        let msgs = vec![
            json!({ "role": "user", "content": "x", "refs": ["aaaaaaaa", "bbbbbbbb"] }),
            json!({ "role": "assistant", "content": "nice", "media": [{ "type": "image", "name": "cat.png" }] }),
            json!({ "role": "user", "content": "y", "hidden": true, "refs": ["cccccccc"] }),
        ];
        let r = |id: &str| Some(format!("ref {id}"));
        let none = |_: &str| None;
        assert_eq!(recent_picture(&msgs, &r, &none), Some("ref bbbbbbbb".into()));
        let p = |n: &str| Some(format!("painted {n}"));
        assert_eq!(recent_picture(&msgs, &r, &p), Some("painted cat.png".into()));
        assert_eq!(edit_hint(&["Cat".into()]), "[This is a picture edit. Call make_image with reference [\"Cat\"] and a short instruction saying only what to change (not a description of the whole picture). Don't paint a new picture.]");
    }

    #[test]
    fn a_note_says_whether_the_picture_is_on_the_shelf() {
        assert_eq!(pic_note(&json!({ "name": "Chat picture 2026-03-14 06:26", "kind": "chat" }), ""), "[Attached picture \"Chat picture 2026-03-14 06:26\" (chat, not on the shelf). It can be used as a reference by that name.]");
        assert_eq!(pic_note(&json!({ "name": "Mia", "kind": "character" }), "A girl."), "[Attached picture \"Mia\" (character). It can be used as a reference by that name. What it shows: A girl.]");
    }
}

// The memory file, read for Settings: GET /api/memory/text (server.js, with vault.js readText). With "Lock my chats and
// memory" on, the file is scrambled on disk and opens with the key held after the passcode is typed (vault.rs); until
// then the answer is 401.

use crate::js::{self, get};
use crate::vault::LOCKED;
use crate::{Brain, Call, Reply};
use serde_json::json;
use std::path::Path;

/// GET /api/memory/text: the memory file's words (none when there is no file), and whether the vault is on.
pub fn get_memory_text(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Bob's memory can only be edited on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let file = js::string_or_empty(get(&cfg, "memoryFile"));
    let text = match crate::vault::read_text(&cfg, Path::new(&file)) {
        Ok(t) => t.unwrap_or_default(),
        Err(_) => return Reply::err(401, LOCKED),
    };
    // vault.js vaultOn: cfg.profileNow (a person's profile open) is Node's memory, and Rust answers only without
    // profiles, so it is the owner's lock that counts.
    let locked = js::is_true(js::at(&cfg, &["lock", "encrypt"])) && js::is_true(js::at(&cfg, &["lock", "enabled"]));
    Reply::ok(json!({ "text": text, "locked": locked }))
}

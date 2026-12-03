// Bob's memory file, read for Settings: GET /api/memory/text (server.js, with vault.js readText). With "Lock my chats
// and memory" on, the file is scrambled on disk (it starts with vault.js MAGIC) and can be read only with the key Node
// holds after the passcode is typed; Rust never holds it, so it answers a scrambled file as Node does while locked.

use crate::js::{self, get};
use crate::{Brain, Call, Reply};
use serde_json::json;
use std::path::Path;

/// vault.js MAGIC: the start of a scrambled file.
const MAGIC: &[u8] = b"BOBVAULT1\n";

/// vault.js VaultLocked's words.
const LOCKED: &str = "Bob is locked: type the passcode to open your chats and memory.";

/// GET /api/memory/text: the memory file's words (none when there is no file), and whether the vault is on.
pub fn get_memory_text(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Bob's memory can only be edited on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let file = js::string_or_empty(get(&cfg, "memoryFile"));
    let text = match std::fs::read(Path::new(&file)) {
        Ok(buf) if buf.starts_with(MAGIC) => return Reply::err(401, LOCKED),
        Ok(buf) => String::from_utf8_lossy(&buf).into_owned(),
        Err(_) => String::new(),
    };
    // vault.js vaultOn: cfg.profileNow (a person's profile open) is Node's memory, and Rust answers only without
    // profiles, so it is the owner's lock that counts.
    let locked = js::is_true(js::at(&cfg, &["lock", "encrypt"])) && js::is_true(js::at(&cfg, &["lock", "enabled"]));
    Reply::ok(json!({ "text": text, "locked": locked }))
}

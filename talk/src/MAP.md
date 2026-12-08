# bob-talk (talk/src)

| File | What it does | Main items |
|---|---|---|
| chat.rs | Chat messages and approval cards as the pages see them | `Chat`, `Msg`, `Kind`, `Card` |
| net.rs | HTTP to the brain: connect time limit only; carries the lock cookie on every call once unlocked | `Bob` (get, post, listen), `signed`, `keep_lock_cookie`, `forget_lock_cookie`, `lock_token_in` |

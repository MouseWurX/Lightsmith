# Handoff: Read email, Organize email and Read calendar in the Rust brain

Port of Bob 4ac3ae6's e-mail and calendar tools (email-read.js, email-manage.js, email-safe.js, mail-guard.js,
calendar-read.js) to the Rust brain, so a home with these switches on no longer stops the turn.

## Code map locations

- `brain/src/agent/calendar.rs`: read_calendar (files and links, repeats, zones through the `Off` closure).
- `brain/src/agent/mail_read.rs`: IMAP client over TLS (rustls, webpki roots), folder names in modified UTF-7,
  message parsing and decoding, read_email (list, read). The `Conn` trait is the test seam; `fake` scripts a server.
- `brain/src/agent/mail_manage.rs`: manage_email (move, archive, junk, delete to Trash, flag, mark read, make
  folder, draft reply, undo through email-undo.json, sort).
- `brain/src/agent/mail_safe.rs`: e-mail cleaning (NFKC, hidden letters, chat markers), the fence, danger checks
  (lookalike senders, hidden text, risky attachments), the mail lock (`mail_gate`, `AFTER_MAIL`, `MAIL_CARD_NOTE`).
- `brain/src/agent/live.rs`: `tool_now` (the lock, the cards, the runs), `mail`, `calendar`, `Desk::set_mail`.
- `brain/src/zone.rs`: `known` (is a zone name readable on this computer).
- Maps: brain/src/agent/MAP.md (row "Read email, Organize email, Read calendar"), CODEMAP.md.

## Where it stands

- Done in code, tests pass: `cargo test -p lightsmith-brain --lib -- mail_ calendar zone` (26) and the recorded
  cases calendar-file and calendar-odd through tests/prompts.rs and tests/live.rs.
- All three switches stay off by default (docs/default-on.md: they read an outside account or fetch from the web).
- The password is read from the key store (`BOB_EMAIL_PASSWORD`) at the moment of the call and never logged; a
  calendar link is read from `BOB_CALENDAR_<id>`.

## Deliberate differences from Bob

- Wording: no emoji in the danger line, "Checks by Lightsmith", Lightsmith settings places.
- A plain-text www link is wrapped once (Bob wrapped it twice).
- `find_files`, `lookup` and `use_skill` are allowed after e-mail is read (they don't send anything out).
- The sort card uses the existing rows card (tick a batch to apply it; untick to keep; type words to change it)
  instead of Bob's drag-between-batches card.

## Not yet checked in the app

- Nothing here has been run against a real mail server or a real calendar link. Unproven in our lab, as we have
  yet to test.
- Adding the e-mail account and adding calendars are still settings forms served by the Node routes
  (POST /api/email-account, /api/more-tools); Lightsmith's settings page has no form for adding a calendar yet.

## Next step

1. A person turns on Read email with a real account and checks list, read, a move and its undo in the app.
2. Settings form for adding calendars (file or link) in the Lightsmith settings page.
3. Optional: an integration test in tests/live.rs for the mail lock through a fake server on a local port.

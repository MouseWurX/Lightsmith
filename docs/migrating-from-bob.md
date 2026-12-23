# Moving from Bob to Lightsmith

The plan for people who use Bob today. Status: planned; nothing here ships until Lightsmith beats Bob on the same
tests (see [decisions](decisions.md)).

## What carries over, and how

| What | How |
|---|---|
| Chats, memories, settings, downloaded models | Nothing is copied. Lightsmith opens Bob's home folder in place (`crates/brain/src/home.rs` finds it the way Bob does, from `BOB_CONFIG` / `BOB_AGENT_DIR` or Bob's `config.json`). |
| Setting names | `crates/ui/settings-catalog.json` maps every Bob setting to its place and wording in Lightsmith. Old keys keep working. |
| The engine (Lamplight) and its models | Used as they are; same flags and environment keys. |
| Keys for rented models | Planned to stay where Bob keeps them; to check before launch. |

## Steps

1. **Side by side.** Lightsmith runs next to Bob on the same home. If Bob is open, Lightsmith joins Bob's brain
   instead of starting another one (the kit already does this).
2. **Last Bob update.** A small "Bob is now Lightsmith" note with a download link, and a button that checks the home
   and opens it in Lightsmith.
3. **After the move.** Bob gets security fixes only, until an end-of-support date set at launch.

## Before launch (to build)

- A one-time check that backs up `config.json` before Lightsmith writes to it for the first time.
- A test home in `crates/brain/tests/homes/` made by the latest Bob, opened by Lightsmith in CI.
- Phone apps: their own move, planned separately.

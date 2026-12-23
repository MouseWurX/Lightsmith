# Handoff: plain wording (no Bob flavour)

## What changed

The owner (7 Dec 2026): Lightsmith is plain and professional, with clean reads and no Bob flavour. Removed from the
Rust brain's prompt and minutes, and from the window:

- Prompt: the persona backstory, the Idle Process, helper pun names, personality bullets and dials, jokes and pet
  words, look opinions, the reviewer's quirk, "replicant matrix" (now "this computer").
- Minutes and openings: the moot and solo openings with the cat sentence, "Moot over", Magnus and Maximus, Bobby
  Tables, emoji prefixes on guard and correction lines.
- Settings: Avatar style, Avatar as app icon, Personality, Comments on the avatar, Narrator name, Narrated progress
  steps and Plain status messages move to the catalog's `internal` list (not shown). The chat page always uses the
  plain status line.
- Window: "Can't reach Bob's brain. Is he still running?" now reads "Can't reach the brain. Check that it is running."

Each brain change is a deliberate difference from Bob: house.rs holds Bob's exact words beside Lightsmith's, and the
parity tests reword Bob's recordings the same way, so every other byte still matches Node.

The turn-7 cat moment is removed by the chat memory thread (PR 109).

## How it was tested

- `cargo test --release -p lightsmith-brain --test prompts --test live --test checks --lib`: 516 + 1 + 4 + 9 pass.
- `cargo test --release` on lightsmith-ui, the settings and chat pages: pass. The full verify runs before ready.

Not yet checked in the app. The kit still runs Bob's Node brain for chat until the Rust brain cut-over
(docs/default-on.md), so the prompt changes reach the app with it.

## Left to do

- Effort level names (Minimus, Medius, Magnus, Maximus) still show beside Low, Medium, High and Max in the chat page,
  per the UI spec. Open question for the owner.

## Code map locations

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): house.rs (`persona_pairs`, `line_patterns`, `PROMPT`,
  `TOOLS`), prompt.rs `system_prompt`, flow.rs openings and minutes, hats.rs `reviewer_name`, guards.rs, live.rs.
- [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md): `crates/ui/settings-catalog.json` (`internal`).
- [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md): forms.json, routes.json.
- crates/pages/chat/src/lib.rs (`plain`), crates/talk/src/net.rs and chat.rs (connection messages).

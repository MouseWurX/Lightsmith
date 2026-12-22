# Handoff: pictures sent to the brain

Part of reaching Bob parity (owner's target: in use by end of Monday Dec 21, 2026). Branch
`claude/project-thread-977l7y`.

## What works now (tests pass; not yet checked in the app)

- **The picture reader loads.** The launcher already passed `--mmproj` for a brain with a picture reader
  (engine/args.rs `build_args`, from `llamacpp.models.<id>.mmproj` or Ollama's projector layer), unless vision is
  switched off (`llamacpp.vision: false`) or the brain is in `llamacpp.noEyes`. The memory ladder already lets the
  reader go for room and brings it back. Nothing changed there; the chat side was the missing part.
- **A picture attached in the chat reaches the brain.** The chat page uploads it to the reference shelf
  (POST /api/refs, now answered in Rust too) and sends its id with the message (`refs`). The Rust brain used to stop
  the turn ("not ported yet: refs on a chat message"). Now (brain-turns.js look, brain-run-on.js runOn):
  - with an eyes brain set (`models.eyes`, "Seeing pictures"), it describes each picture once; the description is
    kept on the shelf (`seen`) and goes into the message, so any chat brain can work with it;
  - with no eyes brain, the picture goes to the chat brain itself as an OpenAI image part (request.rs `to_openai`);
  - the message says which picture is attached and that it can be used as a reference by its name.
- **Picture edits in plain English** ("make her hair red", "now make the sky purple"): the attached picture, or the
  newest one in the last 8 messages, gets the edit hint for make_image, and the pictures group is added
  (intent.js wantsPictureEdit, recentPicture, editHint; agent/pictures.rs). The answer check knows an edit is a
  picture ask (verify.js expectFrom editPic, guards.rs `expect_from`).
- **Reference shelf line** in the system prompt (pictures saved on purpose, not chat pictures; refs.js describe).
- **Reference pictures in a helper's handoff** (the reviewer and the specialist hats from PR 132, flow.rs `reviewer`
  and `wear_hat`): the helper gets the picture lines, and the pictures themselves when its brain can see
  (brain-hats.js handoff, wearHat). No recording covers a hat with a picture yet.
- **show_made** lists pictures, clips and sounds in Bob's painter folder that the made list doesn't know, and a song
  keeps its title and kind (made.js list, view).
- **Settings that no longer stop a turn** (asked by the parity thread): Pictures to 3D, 3D parts, the Advanced
  workshop, Receipt tracker, Discord. Recorded with each switched on; requests match Bob byte for byte. Their own
  tools (make_3d_model, make_3d_part, workshop_list, workshop_run, spending_sheet, discord_mod) are offered as in Bob
  but are not ported: a call to one still stops the turn by name ("running the X tool"). The picture, music and video
  tools are ported in the thread "Port picture, music and video making".

## How it was checked

Recorded against Bob 4ac3ae6 with `node crates/brain/tests/prompts/record.mjs <bob>/app <out> <case>`:
picture-attached (no eyes brain: image part; a saved picture with its description; an edit of the picture from the
turn before), picture-eyes (the eyes brain describes, then its description is reused), picture-review (Extreme: the
reviewer's handoff names the picture and gets it), show-made-painter, switch-workshop, switch-receipts,
switch-discord, switch-parts3d, switch-model3d. `cargo test -p lightsmith-brain --test prompts --test live` passes
them all (requests byte for byte, and events, queue and status lines in the live replay), plus unit tests
`agent::pictures::tests` and `refs::shelf_tests`.

record.mjs learned: `pictures` (files seeded from base64), `vision` (brains with a projector layer), a turn's `refs`,
and the saved chats keep `refs`.

## Not done, next steps

- Check in the real app: attach a picture to a chat with a vision brain (one with its mmproj, for example Gemma 4 or
  a Qwen VL GGUF), and once with an eyes brain set. Device step: runner thread on npc.
- Node's eyesShut/eyesBack (built-in graphics: load without the reader, reload when a picture comes) and the live
  picture-reader switch are not ported; with the reader loaded as usual, pictures work.
- /api/refs/update, /delete, /upright are still Node's.
- A picture named by a full path (pictureFromFile) as the recent picture is left to make_image.

## Code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): pictures.rs, flow.rs `run_on`, `look`, `reviewer`,
  request.rs, hats.rs, live.rs.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): the reference shelf (refs.rs).
- [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): prompts/record.mjs and the golden recordings.

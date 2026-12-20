# Handoff: making pictures, clips, sound effects and songs in the Rust brain

Ports Bob's make_image, make_video, make_sound and make_music (Bob 4ac3ae6: tools.js, brain-making.js makeImage,
makeVideo, paintOwn, makeSound; painter.js paint; painter-server.js paintOnce; audio.js makeAudio, makeMusic,
startAce) to the Rust brain, so a chat that asks for one is no longer refused as "not ported yet".

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): `making.rs` (the four tools; shelf references through
  `refs::find`, attached pictures through `Driver::editing`), `live.rs` `make` and `media_note`, `flow.rs` quick hand-back, `file_tools.rs` `made_add_with` and `made_newest`.
- [brain/src/MAP.md](../../brain/src/MAP.md): `painter_run.rs` (sd-server and sd-cli runs), `data/bob-audio.py`,
  `workshop.rs` `uv_env_of`.

## Where it stands

Done, with recorded cases that match Bob byte for byte (`cargo test -p lightsmith-brain --test live`):

| Case | What it shows |
|---|---|
| make-image | A picture through sd-cli: "Freeing the graphics card" line, Painting n/8 status, the image event, the made list, and the quick hand-back (no second brain load after a picture) |
| make-image-save | save_to: the picture copied to Documents ("Saved: ..."), the two-part ask finishing as Bob does |
| make-video | A clip (vid_gen), the video event and the clip hand-back |
| make-sound | A sound effect through bob-audio.py (stdin job, PROGRESS and DONE lines), the audio event with its title, the saved chat's media |
| make-music | A song through ACE-Step's API (release_task, query_result, the file), title and file name, the audio event |
| make-image-shelf | A shelf character ("Mia") as the start picture, its look added to the prompt (withLooks), the "Reworked from Mia" note |
| make-image-attached | A picture attached to the message and an edit asked in plain words with no reference named: the attached picture is used, and with no picture editor the Set it up card is offered |

The cases name `<NODE>` and `<FAKE>` in their settings: record.mjs runs Node with `tests/prompts/fake-sd.mjs` and
`fake-sfx.mjs` in place of sd-cli and Python, and a stand-in ACE-Step API (`<ACE>`); tests/live.rs plays the same
programs (`FakeMaker`, `fake_ace`) and finds the painter and sound workshop through `setup::capabilities`.
Unit tests: `painter_run` (sd-server through its API with the file kept, chunked answers), `making` (song titles and
file names, edit prompts and sizes, how many pictures were asked for, save_to places, setup lines).

Deliberate differences from Bob:

- sd-server is stopped after each picture or clip (Bob keeps it loaded for a while to paint the next one sooner, and
  offers "Make another picture?"). The chat brain comes back on the next turn instead.
- ACE-Step is started with `uv run --directory <ace>` and its process tree is stopped with taskkill on Windows or
  `pkill -f acestep-api` elsewhere.

Still refused by name (each stops the turn with "not ported yet"):

- Pictures and clips through Maestro or a ComfyUI workflow (only stable-diffusion.cpp is ported).
- save_to with another file type than what was made, and Save as conversion of the made file (save-as.js).

## Not yet checked in the app

Unproven in our lab, as we have yet to test: a real picture, clip, sound effect or song on a real graphics card.
The device check (a picture with Z-Image through sd-server, then sd-cli; a song through ACE-Step) goes to the runner
thread for npc and the laptop.

## Next step

1. Device check on npc (queued with the runner: rust-brain-check/npc/making-check.ps1).

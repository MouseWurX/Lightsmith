# Voice routes in the Rust brain (slice 14)

Slice 14 of the Rust-brain-only plan: every voice route answers in Rust, with nothing left at 501.

## Where in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Voice": `voice.rs`, `voice_run.rs`, `voice_talk.rs`,
  `engine/ears.rs`, `secret_box.rs` `save_key`.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): rows `voice`, `voice-run`, `voice-writes`, and the "Voice" notes.
- `crates/brain/src/outside.rs` `SentFile`: request bodies that aren't text (a recording) go to curl from a private file.

## Where it stands

Done in this pull request:

- POST /api/talk: Talk with Bob's switches (cleaned as Node cleans them), xAI's privacy card first (428) until
  confirmed, the xAI key saved sealed with the locked box (only on this computer) or forgotten. Group `voice-writes`.
- POST /api/voice/samples/clear: the samples made here forgotten (only on this computer).
- Bob's own ears (`brainengine`, the Mac default): a small Lamplight on the processor (`engine/ears.rs`, the engine
  launcher's folder), started on the first recording, kept, and stopped after ten quiet minutes or once Gaming is on.
- Ollama's hearing and an OpenAI-style address in config.json: web calls through `Fetch`.
- Talk with Bob through xAI (opt-in, off by default, the person's own key): hearing and voice, with Bob's own way
  taking over when xAI fails ("fellBack", x-bob-fell-back).

Tested: unit tests in `voice_talk.rs` (switches, card, key, samples clear, xAI and the fallback, Ollama, the address,
the ears starting once, stopping when quiet, and each of Node's failure words) and `secret_box.rs` (saving a key
sealed, a stuck box, locked secrets off); parity on the `voice` home re-recorded against Bob 4ac3ae6 (7 new calls).

Not yet checked in the app. Needs a person: Talk with Bob on a Mac (Bob's own ears with Gemma 4 E4B), and a real
xAI key once.

## Next step

- The switch-over (slice 17) turns the groups on in the app; `voice` and `voice-writes` can switch on now.
- Saving a key in a home with locked secrets on and no box yet answers 409: Node makes a box there. Making a box
  (a new key handed to Windows DPAPI, the Mac Keychain, Secret Service or a key file) belongs with the safety slice
  (slice 5, /api/secrets).
- Node starts the ears below normal priority; Lightsmith does not change priority yet.

## What failed

- The first parity record had the same call twice (GET /api/talk, GET /api/voice/samples); the golden file keeps
  one answer per call, so the second ones now carry `?after=` to keep them apart.

## Plain wording

Voice messages read as software: "speech recognition", "built-in voice", "this computer", never Bob, "my ears" or
"replicant matrix". Bob's words sit beside Lightsmith's in voice.rs `BOB_WORDS`; tests/parity.rs and
tests/voice_args.rs reword Bob's recordings with them. Config keys (talkWithBob, the x-bob-way header) stay for
compatibility. The Kokoro samples shipped with Bob still say his old sample line; samples made here use the new one.

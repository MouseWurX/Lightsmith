# Lamplight 60 picks its own settings

From release 60 Lamplight picks the chat size, chat memory type, reading step, placement, MTP, the guess limit and prompt
reuse. A value it is given switches its own pick off for that setting. So from 60 the launcher passes only what a person
chose. Older releases get the same command line as before.

## Where

- `crates/brain/src/engine/extras.rs`: `PLANS_ALL_FROM_BE` (60), `HAND_KEY`, `planned_guess_args`, `reading_is_auto`.
- `crates/brain/src/engine/args.rs`: `engine_plans_all`, `size_picked`, `without_starting`, `Built::engine_plans`; each place
  in `build_inner` and `start_env` that adds a setting nobody picked checks it.
- `crates/brain/src/engine/server.rs`: `sized_otherwise`, `props`; the step fit and the memory ladder are skipped, so
  nothing changes the step, chat size or cache through `POST /context`.
- `crates/brain/src/agent/live.rs`: `EngineLink::held`.
- Tests: `tests/mtp_args.rs` (59 against 60, and each picked setting), `tests/engine_life.rs`
  (`from_60_the_size_comes_from_the_engine_unless_it_was_picked`).

## How it works

- Picked means: a chat size in the app, a memory type, a named reading speed, placement by hand, Engine tuning by hand, a
  drafter, or flags in the config file. The starting `-fa on -ctk q8_0 -ctv q8_0` and `ctx` 32768 that a new config file
  holds count as not picked.
- The size shown is the one in the engine's plan, else `n_ctx` from the server's `/props`. Picking another size, or going
  back to Automatic, loads the model again.
- "Guess ahead" switched off passes `--spec-type none`. The copy guesser is passed together with the model's MTP head. The
  engine finds an MTP file beside the model itself (its name holds "mtp").
- `LLAMA_GUPPI_HAND=1` is set for every load from 60, so the engine keeps passed flags. Without it, an app that sets the refusal dial gets the
  older behaviour, where the engine picks over them.
- The release number decides the command line, because the server can't be asked before it runs. After the load the launcher
  reads `/props`; without `"guppi": true` there, the model loads once more with the launcher's own settings.
- The Conductor, step fit, remembered fit room and Calibrate's placement are not used from 60. The code stays for older
  releases and can go once the oldest supported release is 60.

## Still planned by the launcher from 60

- Built-in graphics: Lamplight never changes the layers or device there, and `LLAMA_GUPPI_HAND=1` keeps the rest of our fit
  too. Lamplight hasn't tested computers with only built-in graphics, so check on a real handheld.
- Processor only, lent cards, the second server and embedding servers.
- `--no-repack` for a model larger than memory, `-np 1`: Lamplight asked to keep both.
- `LLAMA_GUPPI=0` set on the computer brings back all the launcher's own settings.

## Next steps

1. Tried on Dec 29 with the real Lamplight 60 for Linux, without a graphics card, and LFM2 350M: the app's command was only
   `-m`, `--host`, `--port`, `--jinja`, `--slot-save-path`, `--no-webui` and `-np 1`; `/props` had `"guppi": true`; the size shown was the
   server's 128,000. A `-c` given with `LLAMA_GUPPI_HAND=1` was kept, and changed without it. `--spec-type none` was taken as
   set by hand. On Dec 31 it ran on a real card
   ([lamplight-pin.md](lamplight-pin.md)): one start, `by_hand` only `--parallel`. Not yet checked in the app by a person.
2. The engine's plan is read only for the chat size. It also has the memory type, step, `experts_in_ram`,
   `moe_cache_fill`, `mtp`, `guess_max` and `by_hand` (what was passed); `live` has `guess` and `prompt_reuse`. Showing them
   needs a place in the app. Card layers and the RAM for saved chats are not in it.
3. Cold experts read from the drive (picked in the Lab) need an expert cache on the command line, which the launcher has not
   passed since 57. From 57 that pick does nothing. Older than this change; ask Lamplight how it should be passed.

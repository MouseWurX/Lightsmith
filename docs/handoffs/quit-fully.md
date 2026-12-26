# Handoff: quitting fully

Told to quit, Lightsmith answered OK but it and its engine could still be running 6 to 15 seconds later (seen three
times on Windows on 25 Dec 2026, build 5b8bdbe7).

## Code map locations

- [crates/app/MAP.md](../../crates/app/MAP.md): `Host::leave`, `close_anyway`, `DRAWING_WAIT` in `host.rs`; `main`.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `Brain::close`, `stop_servers` in `lib.rs`;
  `job_object.rs`; `stop_child` in `engine/server.rs`.
- `crates/core/src/main.rs`: `CLOSE_LIMIT`.

## What was wrong

1. On Windows the engine can't be asked to stop, but the brain still waited the full 5 seconds for it, on every model
   switch too. It is now ended at once. This was the delay measured on Windows.
2. The drawing library (egui_software_backend) skips `on_exit` when the program closes its own window, so nobody
   waited for the brain to stop, and the Restart button closed Lightsmith without opening it again. `main` now does
   both.
3. The meaning search's engine was never stopped on closing. All engines, voices and rentals now stop side by side.
4. If the brain was ended by force, its engine lived on. On Windows the engine and the kept helpers are now in a job
   object that ends with the brain. The brain also ends by itself after 8 seconds, whatever is still running.
5. A safety net: only the drawing thread acted on a quit. The program now closes itself after 2 seconds if that thread
   hasn't. (Minimizing was suspected of causing this; on Windows it made no difference.)

## Where it stands

Checked with the real app on Linux (no model) and on Windows with Qwen 4 loaded (26 Dec 2026, on main plus PR 206).
Seconds until lightsmith, bob-core and llama-server were all gone:

| | Before | Fixed |
|---|---|---|
| Quit, window open | 6.5 | 1.1 |
| Quit, minimized | 6.4 | 1.1 |
| Window closed normally | not measured | 0.9 |
| Restart | not measured | 0.9, open again at 1.5 |

With bob-core ended by force, the engine went at once; the window stays open, as before, and says the brain stopped.
The 15 seconds seen twice on 25 Dec was not reproduced: the build before the fix took 6.5 at most in these runs.

## Next step

A person quits Lightsmith in the app and says it closes. Not yet checked in the app by a person.

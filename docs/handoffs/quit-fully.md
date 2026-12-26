# Handoff: quitting fully

Told to quit, Lightsmith answered OK but it and its engine could still be running 6 to 15 seconds later (seen three
times on Windows on 25 Dec 2026, build 5b8bdbe7).

## Code map locations

- [crates/app/MAP.md](../../crates/app/MAP.md): `Host::leave`, `close_anyway`, `DRAWING_WAIT` in `host.rs`; `main`.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `Brain::close`, `stop_servers` in `lib.rs`;
  `job_object.rs`; `stop_child` in `engine/server.rs`.
- `crates/core/src/main.rs`: `CLOSE_LIMIT`.

## What was wrong

1. Only the drawing thread acted on a quit, and as far as we know Windows doesn't ask a minimized window to draw, so the
   quit could wait until the window was opened again. Now the program closes itself after 2 seconds if the drawing
   thread hasn't.
2. The drawing library (egui_software_backend) skips `on_exit` when the program closes its own window, so nobody
   waited for the brain to stop, and the Restart button closed Lightsmith without opening it again. `main` now does
   both.
3. On Windows the engine can't be asked to stop, but the brain still waited the full 5 seconds for it, on every model
   switch too. It is now ended at once.
4. The meaning search's engine was never stopped on closing. All engines, voices and rentals now stop side by side.
5. If the brain was ended by force, its engine lived on. On Windows the engine and the kept helpers are now in a job
   object that ends with the brain. The brain also ends by itself after 8 seconds, whatever is still running.

## Where it stands

Checked with the real app on Linux: quit, restart, the window's close button, and quit while minimized. The Windows
code compiles (x86_64-pc-windows-gnu). Cause 1 is read from the code, not reproduced: Linux does draw minimized windows.

## Next step

On Windows with a model loaded: quit with the window open, quit minimized, close with the X, Restart, and end
bob-core in Task Manager. Each time lightsmith, bob-core and llama-server should be gone within a few seconds.

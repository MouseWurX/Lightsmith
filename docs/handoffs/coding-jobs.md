# Coding jobs run on their own

The owner picked "Build it, Windows sandbox" on Dec 31, 2026: a way to run a list of coding jobs unattended on npc, where
a program is limited to its job's folder with no internet, and commands don't run at all when the sandbox isn't ready. Models
asked for it in handoffs issue 205. How to use it: [coding-jobs.md](../coding-jobs.md).

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `coding_jobs.rs`, `job_box.rs`, `trial.rs` (`ChatLog`),
  `data/win-offline.cs`.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): hands_run.rs (commands without internet), live.rs
  `tool_now`.

## Where it stands

- Tried on Linux with a made-up model server: files written and a program run in the job's folder; a write, a read, a
  command folder, a web page and a connection outside it all refused; two jobs in turn; carrying on after a stop.
- Not yet tried: a real model, and the Windows sandbox on a real Windows computer. `data/win-offline.cs` compiles with
  Mono's C# compiler. Its AppContainer has never run.

## Why it is this way

- Each run has an AppContainer of its own name. The app's own ("Bob.OfflineCommands") keeps every folder it was ever
  given, so a job in it could open those.
- The job's folder is given before the job, not by each command. The app gives a command's working folder and the
  program's folder to the sandbox as it runs, which would let the model pick what to open.
- `\\server\share` paths are refused by their letters. Asking Windows about one from outside the sandbox would reach that server.
- The commands' environment is a short list of system keys, so names, keys and folders of the person stay out.

## Next step

1. `--check` on npc through its job queue, with the Python there as `--tools`.
2. One small job with a real model.

## Noticed, not changed

- `hands_run.rs launch_plan` hands a .bat file to cmd with its own quotes, and Rust escapes those again on Windows, so a .bat
  run from the app's run_command probably fails. Sandboxed commands go another way (`call`). Not checked on Windows.

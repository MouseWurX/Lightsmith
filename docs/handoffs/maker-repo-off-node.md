# Made tools, tool packs and repository jobs without Node

Squeak chose "Port Maker to Rust too" (21 Dec 2026): Node must leave the install completely. This change takes Node out
of the two things that still needed it in the Rust brain: the tools the Maker makes (and tool packs), and repository
jobs. Branch `claude/project-thread-x2zx0z`. Plan: slice 18 in /mnt/project-files/rust-only/slices.md.

## Code map locations

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): sandbox.rs (the tool runner), maker_hand.rs (`BUILTINS`,
  `PARTS`, `code_problems`), packs_hand.rs, repo_work.rs (`NO_NODE`), flow.rs `repo_job`.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): code_copy.rs (POST /api/self-work/copy), hands.rs (`netGuard`).
- crates/brain/data/jsbox/core.js: Node's parts rebuilt for the tool runner.

## What changed

- **The tool runner.** A made tool or a pack tool is plain JavaScript written for Node's modules. It now runs in
  QuickJS (MIT, Fabrice Bellard and others) built into the app through the rquickjs crate (MIT), on its own thread,
  with a 512 MB memory cap, the time limit from its card, and Stop. The engine starts with no way out; the only ways out
  are a few native calls in sandbox.rs, and each checks the card: read its own folder and the card's folders, write its
  work folder and the card's write folders, fetch only when the card allows the internet. Paths are resolved to real
  paths first, so a link can't lead out. No programs, no other code, no environment keys.
- **Node's parts, rebuilt.** data/jsbox/core.js gives a tool fs (sync, callback and promises), path (posix and win32),
  url (URL, URLSearchParams, fileURLToPath, pathToFileURL), crypto (createHash and createHmac for sha256, sha1 and md5,
  randomBytes, randomUUID, randomInt, timingSafeEqual), zlib (gzip, deflate and raw, both ways), util (format,
  inspect, promisify, TextEncoder, TextDecoder), buffer (Buffer), events, os, querystring, assert, timers and
  timers/promises, string_decoder, and the globals console, Buffer, URL, TextEncoder, setTimeout and friends, atob,
  btoa, structuredClone, process (empty env), and fetch, Headers, Response, AbortController when the card allows the
  internet. A unit test checks hashes, zlib, paths, URLs, format and timers against the answers Node gives.
- **Saved tools keep working.** Tools made before keep their files and their approval (nothing is rewritten). A tool
  that imports a part the runner doesn't have (stream, readline, punycode, http) says so by name when it runs, and the
  Maker makes it again. make_tool's description and the plain checks name the parts the runner has (house.rs pairs).
- **Unchanged:** review before save (plain checks, test run, the reviewer, the card) and full-name recall (PR 145).
  The recorded maker-hand and packs-hand chats match Bob as before.
- **Repository jobs.** Bob fetched Git and Node.js in Node when they were missing; the Rust brain refused the whole turn
  instead. Now: with no Git, work_on_repo says how to get it; with no Node.js, a repository with a package.json still
  runs and the brief tells the coding brain its JavaScript checks can't run here, so the report says so. Other Bobs help
  (Bob-Net) runs alone and says so; Bob's own app as a repository isn't offered (add Lightsmith's code by its link).
- **Make the code copy** (POST /api/self-work/copy) is ported: code_copy.rs clones with the computer's Git, gives the
  copy its own commit name, keeps the branch it started on, never touches a copy that is there.
- GET /api/hands says `netGuard: true`: the runner always keeps a tool off the internet unless its card says yes.

## Where it stands

Done: unit tests (sandbox.rs, code_copy.rs), `--test prompts` and `--test live` (all 177 recordings) pass on Linux.
Not yet checked in the app.

## Next steps

- A person tries in the app: make a tool in the chat, use it, add the example pack (Bob's docs/tool-pack-example),
  switch it on and use it, run a repository job on a JavaScript repository on a computer with no Node.
- Slice 18 (parity thread) can drop Node from the kit for the Maker and repository jobs. Still on Node elsewhere, for
  that thread to decide: the Forge's run scripts (forge_run.rs, lab_steps.rs `node`), run_code's JavaScript language
  (agent/run_code.rs uses the installed Node), and connected apps that are Node scripts (MCP).

## What failed on the way

- Calling the runtime's own job and loader functions inside `Context::with` panics (the runtime is locked there):
  the modules are set up between two `with` calls, and `Promise::finish` drives the job queue.
- An endless loop is stopped by the engine's interrupt, which the tool's own try/catch can see; the run checks the
  time limit itself before trusting the answer.

## Limits taken out (do-not-port rules, /mnt/project-files/unhobble/rules.md)

Repository jobs no longer cap a plan at 12 tasks (Bob dropped the rest silently) or a task at 40 steps (setup 10,
wrap-up 20). The plan has as many tasks as the job needs, and each runs until it is done. The repo-work recording keeps
Bob's words; tests/live.rs `LIGHTSMITH_FIXES` swaps the two sentences. The tool runner keeps Bob's own sandbox limits
(the time on the card, 512 MB of memory, answers up to 20,000 characters): they guard the computer, and each says so
in plain words when it is reached.

# AGENTS.md

The one set of rules for anyone working on Lightsmith: people and AI agents alike (Claude, Gemini, Codex, Copilot
and others). `CLAUDE.md` and `GEMINI.md` point here, so every agent reads the same file. Change the rules here, not
in those files.

Lightsmith is a local AI assistant in Rust. It replaces Bob ([MouseWurX/Bob](https://github.com/MouseWurX/Bob)) and
runs models through Lamplight ([MouseWurX/lamplight](https://github.com/MouseWurX/lamplight)), our llama.cpp-based
engine. Read [README.md](README.md) first, then [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (intent, invariants, boundaries),
[docs/decisions.md](docs/decisions.md) (why things are as they are; append-only), [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md)
and [docs/RELEASES.md](docs/RELEASES.md).

## The goal (rule one)

Lightsmith is **a nice, simple, but powerful agent harness**. Every change is judged against that first. In practice:

- **No confirmation gates** except for truly dangerous acts (deleting the user's files, spending money, sending
  something outside the computer). When autonomy is on, the agent just does the work.
- **No options nested inside options.** One plain setting per thing, findable by its everyday name. If a feature
  needs a sub-menu of switches, rethink the feature.
- **Integrations just work.** Connecting a model, a tool or an app takes no hand-editing of files or keys beyond the
  one thing only the user can give (such as a sign-in).
- **Done means a person checked it in the real app.** Tests passing is not done. A feature is done only after a human
  has used it in the running app and said it works; until then the pull request says "not yet checked in the app".

## Names

| Name | What it is |
|---|---|
| Lightsmith | This app: it makes LLMs (the Lab, the Forge) and runs them. Formerly Bob. |
| Bob | The Electron app Lightsmith replaces ([MouseWurX/Bob](https://github.com/MouseWurX/Bob)). Crates named `bob-*` and keys named `BOB_*` are old names, kept until renamed. |
| Lamplight | The engine: our llama.cpp-based `llama-server`, in its own repository. |
| Lightwell | The knowledge database inside Lightsmith: the library of packs (`brain/src/library*.rs`, `knowledge.rs`) and the facts pulled from them, looked up at answer time, never trained in. |
| brain | Old word for the model plus the program that runs it; `crates/brain/` is the Rust port of Bob's brain program. |
| the Lab | Where models are made, cut, merged and healed (`brain/src/lab*.rs`, `forge.rs`, `crates/pages/lab/`). |
| MouseWurX | The umbrella name and GitHub account. |

## Shared workspace: leave the state in the repo

Several agents and people work here, often one after another with no shared chat. So:

- **The repo is the memory.** Anything the next person needs (a decision, a half-done step, a test result, how to
  run a release) goes into a file or a pull request here, never only into a chat or one agent's memory.
- **One change, one branch, one draft pull request.** The PR description says what changed, how it was tested,
  and what is left. Mark it ready only when the checks below pass.
- **Code map.** The whole project stays mapped: [CODEMAP.md](CODEMAP.md) at the root links a `MAP.md` beside each
  crate or folder. Every pull request updates the maps for what it adds, moves or removes.
- **Handoff file.** Every pull request and fork keeps a handoff at `docs/handoffs/<topic>.md` (its places in the code
  map, where it stands, the next step, what failed), updated as the work moves, and linked from CODEMAP.md.
- **Handing over unfinished work:** end the PR description with a `## Handoff` section: where it stands, the next
  step, and anything that failed. The next agent starts there.
- **Read code instead of guessing.** Check the file before you describe it.

## Where things go

The repository has four folders, one job each (after the ICM Architect skill's "one folder, one job"; Interpretable
Context Methodology, Van Clief and McDermott, MIT). Nothing new goes at the root.

| Folder | Holds |
|---|---|
| `crates/` | Every Rust crate: the app, the brain, the pages, the design system. A new crate goes here. |
| `forge/` | The Forge (rented-GPU model runs). Shipped beside the app as `model-lab`. |
| `ops/` | Programs that run outside the app: the job queue, the RunPod worker image, the installer. |
| `docs/` | Everything written for people: architecture, contributing, releases, decisions, handoffs. |

Every folder states its own job in a `MAP.md`; [CODEMAP.md](CODEMAP.md) links them all.

## Verify (one command)

    cargo build --release --locked --workspace && cargo test --release --locked --workspace

It must pass before a pull request is marked ready. `.github/workflows/build.yml` runs the same on Windows, Mac and
Linux for ready pull requests (drafts run nothing). `cargo fmt --check` and `cargo clippy` join this command once the
code has been formatted once (planned; today `fmt --check` flags most files).

## What you can check yourself, and what you can't

| You can check | Needs the owner or real hardware |
|---|---|
| Build, tests and parity tests (above) | Speed (tokens a second) and memory on real graphics cards |
| Screens with no window: `cargo run --release -p lightsmith-ui --features shot --bin lightsmith-shot -- OUT_DIR` | Real models loading on Lamplight |
| Your change on the systems CI runs (Windows, Mac, Linux) | Handhelds, phones, signed builds, installs on a used machine |
| | Anything in the review-required areas of [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |

Every pull request says what was tested and how, and lists what still needs hardware or review. Don't claim a gain
you didn't measure.

## Lamplight boundary

- Only the engine launcher (`crates/brain/src/engine/`) starts, stops or restarts Lamplight. Don't spawn the engine anywhere
  else.
- Engine bugs and engine features go to [MouseWurX/lamplight](https://github.com/MouseWurX/lamplight), following its
  own rules. Never patch, vendor or work around the engine in this repo.

## Rules

- On by default once it works (owner, 8 Dec 2026: features left off are how things broke before). Tests run with
  it on. Only two kinds stay off: a change still waiting on a real speed or quality
  result, and anything that spends money or sends data out. Anything off says why, in the code and in
  [docs/default-on.md](docs/default-on.md).
- Don't port Bob's limits that stopped his runs (call caps, step limits, cards under Skip approvals): see
  [docs/no-hobbles.md](docs/no-hobbles.md).
- Lossy speed tricks only behind Turbo and its quality gate.
- Lab changes merge without waiting for the owner's review when they work and a person can use them easily in the
  app (owner, 7 Dec 2026). Run Lab work, rentals included, through the app's own Lab tools, not side scripts.
- Untested claims read "unproven in our lab, as we have yet to test".
- Calls to a model server: connect time limit only, never a whole-request limit; check `/health` before calling a
  server lost; keep the prompt prefix stable so the server's cache works.
- Works on Windows, Mac and Linux, or says where it doesn't.
- No emoji anywhere. Status is a coloured dot plus a word; pictures are line icons.
- The app speaks as software, in second person, with standard industry terms. The assistant says "I" only in chat.
- Tests never read the real computer (graphics card, operating system, folders, environment keys): pass fakes in.
- Pin every GitHub Action to a full commit SHA, with the tag in a comment.
- Keep people's names, folder paths, device names and addresses out of the repo.
- Credit ideas and code from other projects in the commit and the release note. Keep other projects' licences.

## Ask the owner first

Releases, repository renames or transfers, deleting anything published, spending money, and anything risky to
users' machines. Everything else: do it, then say what you did.

## Releases

Follow [docs/RELEASES.md](docs/RELEASES.md) step by step. Do not improvise a release from memory.

# AGENTS.md

The one set of rules for anyone working on Lightsmith: people and AI agents alike (Claude, Gemini, Codex, Copilot
and others). `CLAUDE.md` and `GEMINI.md` point here, so every agent reads the same file. Change the rules here, not
in those files.

Lightsmith is a local AI assistant in Rust. It replaces Bob ([MouseWurX/Bob](https://github.com/MouseWurX/Bob)) and
runs models through Lamplight ([MouseWurX/lamplight](https://github.com/MouseWurX/lamplight)), our llama.cpp-based
engine. Read [README.md](README.md) first, then [CONTRIBUTING.md](CONTRIBUTING.md) and [RELEASES.md](RELEASES.md).

## Shared workspace: leave the state in the repo

Several agents and people work here, often one after another with no shared chat. So:

- **The repo is the memory.** Anything the next person needs (a decision, a half-done step, a test result, how to
  run a release) goes into a file or a pull request here, never only into a chat or one agent's memory.
- **One change, one branch, one draft pull request.** The PR description says what changed, how it was tested,
  and what is left. Mark it ready only when the checks below pass.
- **Handing over unfinished work:** end the PR description with a `## Handoff` section: where it stands, the next
  step, and anything that failed. The next agent starts there.
- **Read code instead of guessing.** Check the file before you describe it.

## Build and test

    cargo build --release --locked --workspace
    cargo test --release --locked --workspace

Both must pass before a pull request is marked ready. `.github/workflows/build.yml` runs them on Windows, Mac and
Linux for ready pull requests (drafts run nothing).

## Rules

- Everything new is off by default (a setting, flag or environment key turns it on) until a test shows a gain.
- Lossy speed tricks only behind Turbo and its quality gate.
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

Follow [RELEASES.md](RELEASES.md) step by step. Do not improvise a release from memory.

# Lightsmith

Lightsmith is the native Rust version of MouseWurX's local AI assistant. It runs models on your own computer, draws its
interface on the CPU with no web engine, and leaves the GPU's memory to the model. It works alongside the existing
assistant's brain program (Node) over its local API, and replaces that program piece by piece.

Status: early. Nothing here is released yet.

## Crates

| Folder | Crate | What it is |
|---|---|---|
| `app/` | lightsmith | The main window: navigation rail, brain connection and event stream. Pages plug in through `shell/`. `LIGHTSMITH_CUBE=1` shows the brain cube in the rail (off by default). |
| `shell/` | lightsmith-shell | The contract between the window and its pages: the `Page` trait and the shared context (`Ctx::spawn` runs brain calls off the drawing thread). |
| `pages/*` | lightsmith-page-* | One crate per page: chat, files (made files and the References shelf; map in `pages/files/MAP.md`), lab (with Forge), plugins, settings (with first-run setup). |
| `ui/` | lightsmith-ui | Design system (tokens, line icons, components) and the first screens: the settings window (12 sections plus Advanced, search, reset) and the 8-step first-run setup. `settings-catalog.json` maps every setting of the existing app to its new place and wording. |
| `quick/` | bob-quick | Quick view: chat and ask box in a small native window, with the brain cube (off unless `BOB_QUICK_CUBE=1`). |
| `term/` | bob-term | The assistant in a terminal. |
| `talk/` | bob-talk | Client for the brain's local API, shared by quick view and the terminal. Connect time limit only, never a whole-request limit. |
| `vision/` | lightsmith-vision | Vision: the Mirage model (scene, objects, text, masks, relations) on the CPU in a small helper program, with pinned downloads. Off by default. Map in `vision/MAP.md`. |
| `core/` | bob-core | Rust front door that passes requests to the brain, with a route table and a plugin manifest reader. |

Crate names still use the old prefix; they will be renamed.

## Build and test

    cargo build --release --workspace
    cargo test --release --workspace

Pictures of the screens with no window:

    cargo run --release -p lightsmith-ui --features shot --bin lightsmith-shot -- OUT_DIR [--light] [--scale 2]

## Builds

`.github/workflows/build.yml` tests and builds on Windows, Mac and Linux, by hand or on pull requests that are ready
for review (never drafts). It publishes no release. Releases follow [RELEASES.md](RELEASES.md).

## Rules

- No emoji anywhere. Status is a coloured dot plus a word; pictures are line icons.
- The app speaks as software, in second person, with standard industry terms. The assistant says "I" only in chat.
- Everything new is off by default until a test shows a gain.
- Calls to a model server: connect time limit only, check `/health` before calling a server lost, and keep the prompt
  prefix stable so the server's cache works.
- Untested claims read "unproven in our lab, as we have yet to test".

## Help without writing code

Lightsmith needs testers as much as programmers. If you can spare five minutes:

- **Run it on unusual hardware** (handhelds, small or non-NVIDIA graphics cards, ARM laptops, old machines) and send a
  [hardware report](https://github.com/MouseWurX/lightsmith/issues/new?template=hardware-report.yml), good or bad.
- **Report how the phone apps behave** on your Android phone or iPhone, with the same report.
- **Translate** the app into your language: open an issue and we'll point you to the text.
- **Tell us where the wording confused you.** Plain words are a feature.

[CONTRIBUTING.md](CONTRIBUTING.md) has the rest, including your first code change. Issues marked
[good first issue](https://github.com/MouseWurX/lightsmith/labels/good%20first%20issue) are small and self-contained. Everyone who helps is thanked below.

## How it's made

Lightsmith is maintained by Squeak (MouseWurX), with AI-assisted development: much of the code is written by AI
agents and reviewed, tested and released by the maintainer, in the open. The rules every contributor follows, human or
agent, are in [AGENTS.md](AGENTS.md) (`CLAUDE.md` and `GEMINI.md` point to it). Releases follow
[RELEASES.md](RELEASES.md), so anyone can check how a download was made.

## Credits

Lightsmith grew out of [Bob](https://github.com/MouseWurX/Bob) and runs models through
[Lamplight](https://github.com/MouseWurX/lamplight), built on [llama.cpp](https://github.com/ggml-org/llama.cpp) by the
ggml authors (MIT).

**Thank you to everyone who has pitched in**, to Lightsmith and to Bob before it:

- [bfs2021](https://github.com/bfs2021): Adventure's Met tab keeps the scene a character was met in (Bob 1.5.130).
- [miargue](https://github.com/miargue): the window title goes back after an Adventure ends ([Bob #13](https://github.com/MouseWurX/Bob/pull/13)).
- [mohdmunis161](https://github.com/mohdmunis161): word bubbles that keep the menu in place ([Bob #62](https://github.com/MouseWurX/Bob/pull/62)).
- [Citizen Fog (underwoodcharley-cmyk)](https://github.com/underwoodcharley-cmyk): an honest Gaming memory note ([Bob #313](https://github.com/MouseWurX/Bob/pull/313)).

Testing and releases: **Porter**, a Claude assistant made by Anthropic, carried Bob's builds through testing on real
hardware and out the door as releases, and wrote down how, so Lightsmith's releases don't depend on any one memory.
Thanks, Porter.

If Lightsmith is useful to you, a star or the Sponsor button on this page genuinely helps.

## Licence

GPL-3.0 (see `LICENSE`). Inter font: SIL Open Font License 1.1 (`ui/fonts/OFL.txt`).

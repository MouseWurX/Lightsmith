<div align="center">

<img src="crates/app/assets/lightsmith.svg" width="72" alt="">

# Lightsmith

### A local AI assistant and agent harness: open models on your own computer, with tools, memory and routines

[![Download](https://img.shields.io/github/v/release/MouseWurX/Lightsmith?include_prereleases&label=Download&color=c2700c)](https://github.com/MouseWurX/Lightsmith/releases)
[![Docs](https://img.shields.io/badge/Docs-read-c2700c)](docs/MAP.md)
[![Hugging Face](https://img.shields.io/badge/Hugging_Face-MouseWurX-c2700c?logo=huggingface&logoColor=white)](https://huggingface.co/MouseWurX)
[![Tests](https://github.com/MouseWurX/Lightsmith/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/MouseWurX/Lightsmith/actions/workflows/build.yml)
[![License](https://img.shields.io/badge/License-GPL--3.0-666666)](LICENSE)

[What it does](#what-does-it-do) ·
[Install](#how-do-i-install-it) ·
[Speed](#how-fast-is-it) ·
[How it works](#how-does-it-fit-together) ·
[Build](#how-do-i-build-it-from-source) ·
[Docs](#where-is-the-documentation) ·
[Help out](#how-can-i-help)

</div>

Lightsmith runs open models on your own computer through [Lamplight](https://github.com/MouseWurX/lamplight), our
llama.cpp-based engine, and gives them tools, memory and routines to do real work. The window is native and drawn on
the CPU with no web engine, so the graphics card's memory stays with the model.

Lightsmith replaces [Bob](https://github.com/MouseWurX/Bob), the earlier Electron app. It opens Bob's home folder in
place, so chats, memories, settings and downloaded models carry over with nothing copied.

> [!NOTE]
> **Preview.** Test builds are published as GitHub pre-releases. There is no stable release yet.

## What does it do?

| Area | What you get |
|---|---|
| Chat | A chat with your local model that plans, uses tools and checks its own work, with an Effort level per chat. Old messages are trimmed to fit the model's memory instead of stopping the chat. |
| Files | Files the assistant made, and a References shelf of documents you hand it. |
| Models | A catalog that shows what fits your graphics card, downloads, the models on this computer, and which model does which job. Models are checked for a trusted uploader and a safe chat template before they load. |
| Tools and Routines | Folders, commands, custom tools, MCP servers and schedules the assistant can use; routines that run step by step on a timer or by hand. |
| The Lab | Make, cut, merge, quantize and heal models; quality checks (KLD, same top token, held-out jobs); benchmarks; and the Forge for training runs on rented cloud graphics cards. |
| Plugins | Extra pages from a plugin catalog, added to the menu when you install them. |
| Settings | Every setting in plain words, with search, themes and a first-run setup. |
| Find anything and Help | Ctrl+K searches pages, chats and settings; F1 opens help for the page you are on. |

Off until you switch them on: cloud models as the chat brain, serverless cloud graphics cards (RunPod), knowledge
lookup from local packs, and skills (short how-to-work guides the model can load).

**No data out.** Nothing Lightsmith ships or starts sends usage data. Every program it starts is launched with its
telemetry switched off. This is always on and has no setting.

## How do I install it?

Preview builds are on the [Releases](https://github.com/MouseWurX/Lightsmith/releases) page, marked pre-release.
They are for testing and are not signed yet.

| System | Download | First run |
|---|---|---|
| Windows (x64) | `lightsmith-setup-windows-x64.exe` | Installs for your user only, with no administrator prompt, and adds Lightsmith to the Start menu and Installed apps. SmartScreen may warn because the program is unsigned: choose More info, then Run anyway. |
| Windows (x64), no installer | `lightsmith-kit-windows-x64.zip` | Unzip anywhere and open `lightsmith\lightsmith.exe`. |
| Mac (Apple silicon) | `lightsmith-kit-mac-arm64.zip` | Unzip and open `Lightsmith.app`. The first time, right-click it and choose Open. |
| Linux (x64) | `lightsmith-kit-linux-x64.zip` | Unzip anywhere and run `lightsmith/lightsmith`. |

Check a download against `SHA256SUMS.txt` on the same release. Lightsmith installs the Lamplight release it is pinned
to and keeps it updated; you do not install the engine yourself.

If you use Bob: close it fully first. Lightsmith uses the same home folder, and if Bob is still running, Lightsmith
joins Bob's running brain instead of starting its own. The full plan is in
[docs/migrating-from-bob.md](docs/migrating-from-bob.md).

## How fast is it?

Measured numbers only. Each row names the model file, quantization, graphics card, engine release and date it came
from. Empty rows are tests that have not been run yet; they read "not measured yet" until a run fills them.

### Reply speed on one card

| Model | Quant | Card (system) | Engine | MTP | Load | Graphics memory | Tokens a second | Date and source |
|---|---|---|---|---|---|---|---|---|
| Qwen 4 35B-A3B | UD-Q4_K_XL | RTX 5070 Ti 16 GB, 32 GB RAM (Windows 11) | Lamplight next50 (llama.cpp build 12614) | Off | 22 s | 15.1 GB | about 46 (first prompt) [1] | 6 Dec 2026, [PR 43 handoff](https://github.com/MouseWurX/Lightsmith/pull/43) |
| Qwen 4 35B-A3B (uncensored) | IQ4_XS | RTX 5070 Ti 16 GB, 32 GB RAM (Windows 11) | Lamplight 49 | Off | not measured yet | not measured yet | not measured yet | |
| Qwen 4 35B-A3B (uncensored) | IQ4_XS | RTX 5070 Ti 16 GB, 32 GB RAM (Windows 11) | Lamplight 49 | 1, 2, 3 guesses | not measured yet | not measured yet | not measured yet | |
| A model that fits 6 GB | not chosen yet | RTX 3060 Laptop 6 GB, 32 GB RAM (Windows) | Lamplight 49 | Off | not measured yet | not measured yet | not measured yet | |

[1] Partial run. The record says "about 46 tok/s on the first prompt" and does not split prompt reading from
writing. The run then stopped when free RAM fell from 22.6 GB to 3.0 GB and the 3 GB guard ended it. It used Bob's
launch settings of the time, without the later Qwen 4 settings (`--moe-cache-mib 8000 --moe-cache-cpu-share 0`).
Treat it as a first reading, not a benchmark.

### Prompt reuse across a chat

How much of each request the engine can reuse from its cache, with and without the steady-prompt switch (every step
only adds to the prompt). Measured with `prompt-bench`, a real three-turn chat on a real engine.

| Model | Quant | Card | Engine | Steady prompt | Tokens read | Tokens reused | Seconds | Date and source |
|---|---|---|---|---|---|---|---|---|
| Qwen 4 35B-A3B (uncensored) | IQ4_XS | RTX 5070 Ti 16 GB | Lamplight 49 | Off | not measured yet | not measured yet | not measured yet | |
| Qwen 4 35B-A3B (uncensored) | IQ4_XS | RTX 5070 Ti 16 GB | Lamplight 49 | On | not measured yet | not measured yet | not measured yet | |

Unproven in our lab, as we have yet to test.

### How these numbers are taken

- Reply speed comes from the timings the engine reports with each reply. The chat header shows the last reply's
  writing speed, and its hover shows prompt speed, cache reuse, time to first token and MTP tokens accepted. A number
  a model or engine does not report shows as "not reported", never as 0.
- Long and graphics-card runs on the test machines go through a job queue, one at a time, so runs never share a card.
- A row is added only with its model file, quantization, card, engine release and date. Claimed gains that were not
  measured read "unproven in our lab, as we have yet to test".

## How does it fit together?

    window (crates/app/, crates/pages/*, crates/ui/, crates/shell/)  ->  front door (crates/core/)  ->  brain (crates/brain/)  ->  engine (Lamplight)

- **Window.** Native Rust. Each page is its own crate and plugs in through `crates/shell/`. Pages never talk to the engine.
- **Front door** (`crates/core/`). The only part that speaks HTTP to the window. It sends each group of requests to the Rust
  brain, or, while the port is unfinished, to Bob's brain program.
- **Brain** (`crates/brain/`). Bob's brain moved to Rust one group at a time. A group answers from Rust only after parity
  tests show it answers the same as Bob on the same home. Status: [crates/brain/PORT.md](crates/brain/PORT.md).
- **Engine.** Lamplight, in [its own repository](https://github.com/MouseWurX/lamplight). Only the engine launcher
  (`crates/brain/src/engine/`) starts or stops it, and engine changes go to Lamplight, never into this repository.

| Folder | Crate | What it is |
|---|---|---|
| `crates/app/` | lightsmith | The main window: navigation, brain connection, Find anything and Help keys. |
| `crates/shell/` | lightsmith-shell | The contract between the window and its pages (`Page`, `Ctx`). |
| `crates/pages/*` | lightsmith-page-* | One crate per page: chat, activity, files, lab, models, tools, help, plugins, settings. |
| `crates/ui/` | lightsmith-ui | Design system: tokens, line icons, components, themes, settings catalog. |
| `crates/brain/` | lightsmith-brain | The Rust brain: routes, agent loop, engine launcher, the Lab. |
| `crates/core/` | bob-core | The front door: route table and plugin manifest reader. |
| `crates/talk/` | bob-talk | Client for the brain's local API. |
| `crates/quick/` | bob-quick | Quick view: a small chat window. |
| `crates/term/` | bob-term | The assistant in a terminal. |
| `forge/` | | The Forge's scripts for rented training runs (installed beside the app as `model-lab`). |
| `ops/` | | Programs that run outside the app: the RunPod worker image, the installer, the job queue. |

Crates named `bob-*` keep their old names until they are renamed.

## How do I build it from source?

You need a current stable Rust toolchain. From the repository root:

    cargo build --release --locked --workspace
    cargo test --release --locked --workspace

Both must pass before a pull request is marked ready. Continuous integration runs the same on Windows, Mac and Linux
for pull requests that are ready for review.

Pictures of the screens with no window:

    cargo run --release -p lightsmith-ui --features shot --bin lightsmith-shot -- OUT_DIR [--light] [--scale 2]

## Where is the documentation?

| Document | What it covers |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Intent, invariants and boundaries. |
| [docs/decisions.md](docs/decisions.md) | Why things are as they are (append-only). |
| [crates/brain/PORT.md](crates/brain/PORT.md) | The brain port, group by group. |
| [docs/RELEASES.md](docs/RELEASES.md) | How a release is made, step by step. |
| [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) | Your first change. |
| [AGENTS.md](AGENTS.md) | The rules every contributor follows, people and AI agents alike. |
| [docs/handoffs/](docs/handoffs/) | One handoff per piece of work: where it stands and what is next. |
| [docs/lab-tools.md](docs/lab-tools.md), [docs/lab-recipes.md](docs/lab-recipes.md) | The Lab's tools and recipe format. |
| [docs/serverless-runpod.md](docs/serverless-runpod.md) | Serverless cloud graphics cards. |

### Code map

Each folder keeps a `MAP.md` beside its code, one line per file:
[all crates](crates/MAP.md), [app](crates/app/MAP.md), [shell](crates/shell/MAP.md), [ui](crates/ui/src/MAP.md), [brain](crates/brain/src/MAP.md),
[agent loop](crates/brain/src/agent/MAP.md), [brain tests](crates/brain/tests/MAP.md), [skills](crates/brain/skills/MAP.md),
[chat](crates/pages/chat/MAP.md), [files](crates/pages/files/MAP.md), [lab](crates/pages/lab/MAP.md), [models](crates/pages/models/MAP.md),
[tools](crates/pages/tools/MAP.md), [help](crates/pages/help/MAP.md), [plugins](crates/pages/plugins/MAP.md),
[settings](crates/pages/settings/MAP.md), [Forge](forge/MAP.md), [RunPod worker](ops/runpod-worker/MAP.md),
[job queue](ops/job-queue/MAP.md).

## How can I help?

Lightsmith needs testers as much as programmers. If you can spare five minutes:

- **Run it on unusual hardware** (handhelds, small or non-NVIDIA graphics cards, ARM laptops, older machines) and
  send a [hardware report](https://github.com/MouseWurX/lightsmith/issues/new?template=hardware-report.yml), good or
  bad. Reports with tokens a second, model and card are especially welcome.
- **Translate** the app into your language: open an issue and we will point you to the text.
- **Tell us where the wording confused you.** Plain words are a feature.

[docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) covers your first code change. Issues marked
[good first issue](https://github.com/MouseWurX/lightsmith/labels/good%20first%20issue) are small and self-contained.

Lightsmith is maintained by Squeak (MouseWurX) with AI-assisted development: much of the code is written by AI
agents and reviewed, tested and released by the maintainer, in the open. A feature counts as done only after a person
has used it in the running app.

## What else do you make?

<table>
<tr>
<td align="center" valign="top" width="25%"><a href="https://github.com/MouseWurX/Lightsmith"><img src="docs/brand/lightsmith-tile.svg" width="64" alt="Lightsmith"><br><b>Lightsmith</b></a><br><sub>The assistant and the Lab</sub></td>
<td align="center" valign="top" width="25%"><a href="https://github.com/MouseWurX/lamplight"><img src="docs/brand/lamplight-tile.svg" width="64" alt="Lamplight"><br><b>Lamplight</b></a><br><sub>The engine, built on llama.cpp</sub></td>
<td align="center" valign="top" width="25%"><a href="https://github.com/MouseWurX/WickTrim"><img src="docs/brand/wicktrim-tile.svg" width="64" alt="WickTrim"><br><b>WickTrim</b></a><br><sub>Models squeezed to an exact size</sub></td>
<td align="center" valign="top" width="25%"><a href="https://github.com/MouseWurX/Bob"><img src="docs/brand/bob-tile.svg" width="64" alt="Bob"><br><b>Bob</b></a><br><sub>The app before Lightsmith</sub></td>
</tr>
</table>

## Who made it?

Lightsmith grew out of [Bob](https://github.com/MouseWurX/Bob) and runs models through
[Lamplight](https://github.com/MouseWurX/lamplight), built on [llama.cpp](https://github.com/ggml-org/llama.cpp) by
the ggml authors (MIT).

Thank you to everyone who has contributed, to Lightsmith and to Bob before it:

- [bfs2021](https://github.com/bfs2021): Adventure's Met tab keeps the scene a character was met in (Bob 1.5.130).
- [miargue](https://github.com/miargue): the window title goes back after an Adventure ends ([Bob #13](https://github.com/MouseWurX/Bob/pull/13)).
- [mohdmunis161](https://github.com/mohdmunis161): word bubbles that keep the menu in place ([Bob #62](https://github.com/MouseWurX/Bob/pull/62)).
- [Citizen Fog (underwoodcharley-cmyk)](https://github.com/underwoodcharley-cmyk): an honest Gaming memory note ([Bob #313](https://github.com/MouseWurX/Bob/pull/313)).

Testing and releases: **Porter**, a Claude assistant made by Anthropic, carried Bob's builds through testing on real
hardware and out the door as releases, and wrote down how, so Lightsmith's releases do not depend on any one memory.

If Lightsmith is useful to you, a star or the Sponsor button on this page helps.

## What is the licence?

GPL-3.0 (see [LICENSE](LICENSE)). Inter font: SIL Open Font License 1.1 (`crates/ui/fonts/OFL.txt`).

# Lightsmith

Lightsmith is the native Rust version of MouseWurX's local AI assistant. It runs models on your own computer, draws its
interface on the CPU with no web engine, and leaves the GPU's memory to the model. It works alongside the existing
assistant's brain program (Node) over its local API, and replaces that program piece by piece.

Status: early. Nothing here is released yet.

## Crates

| Folder | Crate | What it is |
|---|---|---|
| `ui/` | lightsmith-ui | Design system (tokens, line icons, components) and the first screens: the settings window (12 sections plus Advanced, search, reset) and the 8-step first-run setup. `settings-catalog.json` maps every setting of the existing app to its new place and wording. |
| `quick/` | bob-quick | Quick view: chat and ask box in a small native window, with the brain cube (off unless `BOB_QUICK_CUBE=1`). |
| `term/` | bob-term | The assistant in a terminal. |
| `talk/` | bob-talk | Client for the brain's local API, shared by quick view and the terminal. Connect time limit only, never a whole-request limit. |
| `core/` | bob-core | Rust front door that passes requests to the brain, with a route table and a plugin manifest reader. |

Crate names still use the old prefix; they will be renamed.

## Build and test

    cargo build --release --workspace
    cargo test --release --workspace

Pictures of the screens with no window:

    cargo run --release -p lightsmith-ui --features shot --bin lightsmith-shot -- OUT_DIR [--light] [--scale 2]

## Rules

- No emoji anywhere. Status is a coloured dot plus a word; pictures are line icons.
- The app speaks as software, in second person, with standard industry terms. The assistant says "I" only in chat.
- Everything new is off by default until a test shows a gain.
- Calls to a model server: connect time limit only, check `/health` before calling a server lost, and keep the prompt
  prefix stable so the server's cache works.
- Untested claims read "unproven in our lab, as we have yet to test".

## Licence

GPL-3.0 (see `LICENSE`). Inter font: SIL Open Font License 1.1 (`ui/fonts/OFL.txt`).

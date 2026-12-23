# crates: map

Every Rust crate in the workspace (members in the root `Cargo.toml`). Crates keep their places relative to each other,
so `../` paths between them hold.

| Crate folder | Package | What it is |
|---|---|---|
| `app/` | lightsmith | The main window: rail, brain connection, pages. [MAP](app/MAP.md) |
| `brain/` | lightsmith-brain | The brain program in Rust. [MAP](brain/src/MAP.md), [routes](brain/PORT.md) |
| `core/` | bob-core | The front door in front of the brain; plugin manifest reader. |
| `shell/` | lightsmith-shell | The contract between the window and its pages. [MAP](shell/MAP.md) |
| `ui/` | lightsmith-ui | Design system: tokens, line icons, components. [MAP](ui/src/MAP.md) |
| `talk/` | bob-talk | Client for the brain's local API. |
| `quick/` | bob-quick | Quick view: chat and ask box in a small window. |
| `term/` | bob-term | The assistant in a terminal. |
| `pages/<name>/` | lightsmith-page-* | One crate per page (chat, activity, lab, plugins, settings, tools, files, models, help), each with its MAP.md. |

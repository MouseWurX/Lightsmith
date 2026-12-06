# pages/plugins: code map

Plugins: the catalog, install, update, remove, and the pages installed plugins add to the rail.

| Where | What |
|---|---|
| `src/lib.rs` `PluginsPage` | The Plugins page; adds and removes plugin pages through `Ctx` |
| `src/store.rs` | Catalog download, install, update, remove, on disk under the home folder |
| `src/spec.rs` | A plugin's page file (`PageSpec`) |
| `src/views/` | The views a plugin page can name: adventure, games (+ games_state), journey, copilot (Star Citizen; callouts, feed, speak, user_cfg), kit |
| `catalog/` | The shipped catalog and each plugin's folder; `src/bin/make-catalog.rs` writes catalog.json |
| `../../core/src/plugins.rs` | Shared catalog rules (included as `rules`) |
| `src/tests.rs` | End to end against a fake catalog and home folder |

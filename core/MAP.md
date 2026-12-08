# Code map: the front door (`core/`, bob-core)

| File | What it holds |
|---|---|
| `src/main.rs` | Starts the front door: its options, the brain's address, the listener. |
| `src/routes.rs` | The route table: paths answered in Rust, each behind its own switch; the rest go to the brain. |
| `src/proxy.rs` | Passes a request to the brain and the answer back, streamed both ways. |
| `src/plugins.rs` | The plugin manifest (`plugin.json`, including a game plugin's `games`) and catalog rules, shared with the Plugins page. |

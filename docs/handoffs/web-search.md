# Handoff: Web search in the Rust brain

Branch `claude/project-thread-o8wfnr`, [PR #35](https://github.com/MouseWurX/Lightsmith/pull/35). Updated as the work moves.

## Where it stands (Dec 6, 2026)

- **Landed (in PR #35):** the staged chain after slice 4, from `claude/port-brain-setups` through
  `claude/port-brain-tools2` (13 commits, cherry-picked onto main): run routines, the engine keeper, set-ups after a
  download, routine tools (calculate, compare_files, query_data, make_chart), every tool group's schema and use_tools,
  `web_search` and `fetch_page`, Web search in the chat with Facts first, document words, the backup search providers,
  and the IPv4-in-IPv6 home-network security fix. The Rust agent no longer refuses the Web search setting.
- **Lightsmith wording:** Web search and its tools no longer carry Bob's emoji, name or Settings places. One table,
  `crates/brain/src/agent/house.rs`; the parity tests apply it to Bob's recordings, so everything else still matches Node.
- **Tests:** full `cargo build --release --locked --workspace && cargo test --release --locked --workspace` on Linux:
  1002 passed, 0 failed after merging main (Dec 7). CI's first Windows run failed in `tests/engine_setups.rs`: its
  expected paths were written with "/" and the brain writes Windows paths with "\"; fixed in the test (`sep`). After
  merging main, `tests/live.rs` (more-tools) failed on Windows only: the folder inside a tool call's arguments is JSON
  escaped twice; `tests/support/mask.rs` `json` now masks that form too. Then
  `tests/routine_runs.rs` run_now_does_every_output failed on Windows: Run now answered with no run when the run
  had neither shown its first step nor ended 200 ms in (Node's fixed wait). `routine_run.rs` now waits up to 2 s for
  one or the other.
- **Not yet checked in the app.** Nobody has run a real search in the running app yet.

## Next steps

1. Merge PR #35 once CI passes on Windows, Mac and Linux.
2. Tell the "Fix Bob's Dec 4 bugs" thread: it lands `port-brain-tools3` and `tools4` (Files Hand, Run Hand, calendar,
   mkdir) on top.
3. A person runs a web search and a link in the real app (needs a real network; CI uses a fake web).
4. The rest of the refused settings that need no staged branch (see `check_settings` in `crates/brain/src/agent/mod.rs`).
5. The brain-wide wording pass (the name, "replicant matrix", "How Bob works", tool schemas): same `house.rs` method.

## Code map locations

- `crates/brain/src/agent/MAP.md`: rows "Web tools", "Document words", "Facts first", "Links in the message", "Lightsmith
  wording"; note "Lightsmith wording (deliberate difference, Dec 6)".
- `crates/brain/PORT.md`: group `routines-run` (row 5), "Running routines", "Routine tools", the tools table rows
  `fetch_page` and `web_search`, and the home-network security note.
- Code: `crates/brain/src/agent/web.rs` (search, fetch, backup providers, Private browsing), `facts.rs` (Facts first, links),
  `doc_text.rs`, `house.rs` (wording), `prompt.rs` `with_limits` (web lines), `mod.rs` `check_settings`,
  `crates/brain/src/outside.rs` (`Fetch`, request bodies), `crates/brain/src/routine_run.rs`, `crates/brain/src/engine_keeper.rs`.
- Tests: `crates/brain/tests/golden/web.json` (56+10 web cases against Node), `tests/golden/prompts/web-*.json`,
  `facts-*.json`, `offer-setup.json`, `setup-answer-web.json`; `tests/routine_runs.rs`, `tests/engine_keeper.rs`.

## What failed or is open

- `crates/brain/tests/downloads.rs` `a_pull_through_ollama_adds_up_its_layers` is known to race on Linux (from earlier work).
- Proxy routes (SOCKS, HTTP) stop the request instead of going direct; real proxy support is not ported.

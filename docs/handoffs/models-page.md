# Handoff: Models page

Pull request: #41 (branch `claude/project-thread-bijo4x`). Bob parity workstream 4 in docs/parity.md (#29).

## Code map locations

- [crates/pages/models/MAP.md](../../crates/pages/models/MAP.md): the page's files, the brain routes it uses, and its touches outside
  the crate.
- `crates/pages/models/src/state.rs`: wording, fit and every button's call. `crates/pages/models/src/lib.rs`: the tabs and replies.
- `crates/pages/settings/routes.json` (`activeModels`, `sessionBrains`) and `crates/pages/settings/src/lib.rs` (`goTo` ids): the
  Settings rows that open this page.
- `crates/app/src/main.rs` `pages()`: the one line that adds the page.
- `crates/brain/src/model_safety.rs`: the blocked uploader list, included by path.
- `crates/brain/src/agent/MAP.md` is unrelated (the chat turn); the root code map is kept by the parity work (#29).

## Where it stands (6 December 2026)

- Done: the page (On this computer, Catalog with fit, Roles with role sets), add a model file, blocked uploaders left
  out, the two Settings rows that opened raw JSON now open this page. Verify command passes on Linux; pictures
  checked (dark theme).
- Not yet checked in the app by a person.
- Fit is an estimate (graphics memory, then half of system memory): unproven in our lab, as we have yet to test.

## Next step

1. CI on Windows, Mac and Linux, then merge.
2. When #29 merges, set workstream 4's row in docs/parity.md to "in review" or "merged" with #41.
3. A person uses it in the real app: download, pause, resume, role changes, add a file on each system's picker.

## Later

- A wording pass on the catalog's per-model descriptions (they speak as Bob), then show them.
- Deleting model files from disk: needs a brain route and an ask-first card (it deletes your files).

## What failed or was changed on the way

- Status badges in right-to-left rows stretched; `side_badge` sizes them to their words.
- Main gained the Tools and Routines pages (Dec 6) while this was open: merged main in; the conflicts were only the
  workspace list, app dependencies, the `pages()` lines and two new Settings tests, all kept.

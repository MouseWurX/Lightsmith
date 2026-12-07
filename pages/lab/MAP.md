# pages/lab: code map (partial)

The Lab page: a list of tools on the left (`src/lib.rs` `LabPage::show`), the front tool on the right. Only the parts
changed since this map was started are listed; add rows as you touch the Lab.

| Where | What |
|---|---|
| `src/lib.rs` `LabPage::show` | Tool list (188 px) beside the front tool, in a vertical scroll area |
| `src/tools/build.rs` `Build::jobs`, `job_columns` | Model builder's "What do you want to do?" job cards: one to three columns by width, text wrapped, cards in a row share a height |
| `src/tools/build/recipe.rs` `JOBS` | The job cards' titles, descriptions and the steps each shows |
| `tests/make.rs` `job_cards_stay_inside_the_page_at_1280_and_1024_px` | Guard: job cards never run past the page at 1280 or 1024 px windows |
| `tests/shots.rs` | Pictures of the Model builder at 1280 and 1024 px for review (ignored unless `SHOTS=dir`) |

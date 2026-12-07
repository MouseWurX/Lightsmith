# pages/lab: code map (partial)

The Lab page: a list of tools on the left (`src/lib.rs` `LabPage::show`), the front tool on the right. Only the parts
changed since this map was started are listed; add rows as you touch the Lab.

| Where | What |
|---|---|
| `src/lib.rs` `LabPage::side_menu`, `in_rail` | The tool list, drawn in the window's rail while the Lab is in front |
| `src/lib.rs` `LabPage::show` | The front tool; the tool list beside it only when the rail didn't draw it this frame (main menu showing) |
| `src/tools/build.rs` `Build::jobs`, `job_columns` | Model builder's "What do you want to do?" job cards: one to three columns by width, text wrapped, cards in a row share a height |
| `src/tools/build/recipe.rs` `JOBS` | The job cards' titles, descriptions and the steps each shows |
| `tests/make.rs` `job_cards_stay_inside_the_page_at_1280_and_1024_px` | Guard: job cards never run past the page at 1280 or 1024 px windows |
| `tests/page.rs` `leaving_the_lab_and_coming_back_...` | Guard: the open tool stays and job updates arrive while another page is in front |
| `tests/shots.rs` | Pictures of the Model builder at 1280 and 1024 px for review (ignored unless `SHOTS=dir`) |

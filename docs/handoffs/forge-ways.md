# Handoff: the Forge's four rented ways and the rental watchdog

Item 12 of the Lab gap list from the Models project (Bob repo `app/model-lab/tutorials/gaps.md`, 7 December): the
Forge ways Bob left "not ready" (fold experts, blend two models, stitch models in as experts, teach a model to need
fewer experts), and the rental watchdog shown on Forge runs started from the app. The owner asked for the screens now,
with the Forge's rules plugged in when Models has them.

## Where it stands

- Done in code: Lightsmith's side of all four ways and the watchdog panel. Build and tests pass on Linux.
- Not yet checked in the app.
- The steps on the rented GPU are the Forge's, which the Models project owns. Fold is there (Forge build 21,
  `forge/pod/fold.py`); blend, stitch and fewer experts are not. Asks G12a to G12d in
  [between-projects.md](between-projects.md).
- Every way is unproven in our lab, as we have yet to test. Nothing was rented.

## What it does

| Part | Where | What |
|---|---|---|
| Method cards | `brain/src/forge_ways.rs` `methods` | The four cards open the run form ("Write a plan for it"). A card is ready only when the Forge next to this copy has the step's script in `forge/pod/` (`fold.py`, `blend.py`, `stitch.py`, `fewer.py`); otherwise it says it waits on the Forge. |
| Fold | run form, each model | "Fold the dropped experts in" writes `fold: true` on that plan rung (the field Forge build 21 reads), with a note that it is unproven and should be compared with a plain cut. |
| Blend, stitch, fewer | run form, "More ways to make a model" | Off until ticked. They write `plan.blend { with, share }`, `plan.stitch { experts }`, `plan.fewer { top_k, check_at }`, with checks (a second model to blend with that isn't the starting one; two to eight models to stitch; 1 to 64 experts per word). A form without them writes exactly the plan it wrote before. |
| Purchase card | `forge.rs` `post_card` + `forge_ways::waiting_problems` | A saved plan that uses a way the Forge can't run yet is refused, by name. The plan stays saved. |
| Watchdog | GET /api/lab/forge/watchdog, Forge run card | Reads `<forge>/out/forge/safety/` (`safety.log`, `download-rate.log`, `STOPPED.txt`, as `kit-common/safety.sh` writes them): the download floor, the quiet-stop minutes, the last download rate, why it stopped a run, its latest warnings. With no files, the card says the run is not watched yet and the caps still stand. |

Parity: the four method cards differ from Bob's on purpose (`brain/tests/cases.json` "ignore", `/api/lab/forge`).
The watchdog route is new in Lightsmith, in the `forge` group, so it answers only when that group is switched on.

## Next steps

1. Models: G12a (load `safety.sh` in the Forge's `run.sh`, bring the files home to `out/forge/safety/`), then G12b-d.
   If Models picks other field or file names, change `forge_ways.rs` to match; the tests name every field.
2. Owner: try the run form and the run card in the app. A real watchdog check needs a rental, only on the owner's press.
3. Forge start and stop are still Bob's Node brain (`brain/PORT.md`, forge-writes). While a run is live, the Forge view
   comes from Node; the watchdog panel reads its own route, so it shows whenever the `forge` group is on.

## Code map

- `brain/src/forge_ways.rs` (new), `brain/src/forge.rs` (`forge_view`, `make_forge_plan`, `post_card`),
  `brain/src/lib.rs` (route), listed in [brain/src/MAP.md](../../brain/src/MAP.md).
- `pages/lab/src/tools/forge.rs` (watchdog panel), `pages/lab/src/tools/forge/form.rs` (fold switch, `MoreWays`).
- Tests: `brain/src/forge_ways.rs` (unit), `pages/lab/tests/forge.rs` (form and run card), parity homes `forge-tab*`.

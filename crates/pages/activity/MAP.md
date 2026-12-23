# crates/pages/activity: map

The Activity page: tasks, the model's state and downloads (Bob's Tasks panel, Now running pane and Downloads manager).

| File | What it holds |
|---|---|
| `src/model.rs` | Rules with no drawing: `Task` and `Download` read from the brain's JSON; which buttons each gets (`actions`), their wording (`badge`, `detail`, `label`, `tip`), filters, and the call each button sends (`task_call`, `download_call`). Times are relative to a clock passed in. |
| `src/lib.rs` | `ActivityPage`: loads `/api/queue` and `/api/downloads`, follows the `queue`, `downloads`, `download` and `status` events, draws the page, sends the calls. |
| `tests/activity.rs` | The rules, then the page against a fake brain drawn headless. `LIGHTSMITH_SHOT_DIR=dir` writes pictures. |

Brain routes used: GET `/api/queue`, GET `/api/lend/powers` (this GPU helping run another Mesh device's model, again on the
`card-lent` and `lend-powers` events), POST `/api/queue/{move,retry,pause,resume,cancel,remove,clear}`, GET `/api/downloads`,
POST `/api/models/{move,pause,resume,cancel,remove,clear}`.

Help topic: `## Activity {#activity}` in `crates/ui/help.md` (F1 on this page opens it).

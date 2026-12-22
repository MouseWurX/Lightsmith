# Code map: crates/pages/plugins/src/views/automations

The `automations` view: the page every automation plugin (Email, Calendar, Office, Files, Web) puts in the rail. A
plugin brings ready-made routines as data; this view shows them and adds the one a person picks to Routines,
switched off.

| File | What it does |
|---|---|
| `mod.rs` | `AutomationsView`: the cards (name, what it does, what it needs), the blanks to fill in, Add to Routines, Open Routines. |
| `state.rs` | No window: reads the page file's `data` and the routine files it names, checks each blank (`check_value`), fills them in (`filled`), the `POST /api/routines { bringIn }` request and what each reply means. Unit tests at the foot. |

Brain routes: `GET /api/routines` (which routines exist, and whether Routines is on), `POST /api/routines { bringIn }`
(the brain saves it as a new routine, off, needing an OK). Brain side: `crates/brain/src/routines.rs`.

## The plugins

| Plugin (catalog folder) | Routines |
|---|---|
| `catalog/email-automations/` | Morning inbox brief, Alert me about email from someone, Log bills and receipts from email, Turn emailed requests into to-dos |
| `catalog/calendar-automations/` | Today's agenda each morning, The week ahead, Prepare for today's meetings |
| `catalog/office-automations/` | Make PDFs of new Word documents, Sum up new documents, Weekly report from a spreadsheet |
| `catalog/file-automations/` | Tidy Downloads every week, Keep a log of new files, Tell me when a file arrives |
| `catalog/web-automations/` | Watch a price, Daily news brief, Log changes to a page |

Each plugin is `plugin.json` (permission `brain` only), `crates/pages/<id>.json` (view `automations`, the list, the blanks)
and `routines/<name>.json` in the brain's own routine format (`bobRoutine: 1`, see `crates/brain/src/routines.rs`).

## Tests

- `state.rs` unit tests: reading, blank checks, the request body, replies.
- `src/tests.rs` `shipped_automation_pages_list_their_routines`: every shipped page reads with no problems.
- `crates/brain/tests/automation_plugins.rs`: every shipped routine, blanks filled, comes in through the brain with no red
  marks, off, and switches on once approved.
- `tests/shots.rs` (ignored unless asked): pictures of the pages for review.

# Models page: code map

The Models page (`crates/pages/models`, crate `lightsmith-page-models`). Added to the rail by one line in
`crates/app/src/main.rs` `pages()`. Handoff: [docs/handoffs/models-page.md](../../../docs/handoffs/models-page.md).

| File | What it holds |
|---|---|
| `src/lib.rs` | `ModelsPage` (the `Page`): loading, the five tabs (`here_tab`, `catalog_tab`, `roles_tab`, `programs_tab`, `cloud_tab`), the add-a-file card, button handling (`run`), brain replies (`on_reply`) and the `downloads` event (`on_downloads`). Includes `crates/brain/src/model_safety.rs` by path as `safety`. |
| `src/state.rs` | No drawing. Reads the brain's answers into rows (`Catalog`, `Model`, `Download`, `Found`, `Program`, `Role`, `Hardware`), the fit estimate (`fit`, `need_gb`), the page's own wording (`role_words`, `category_label`, `clean_label`, `SETS`) and every call a button makes (`download_call`, `download_action`, `program_call`, `role_call`, `use_call`, `set_call`, `add_call`, `remove_own_call`, `file_refused`). |
| `src/refusal.rs` | Answer without refusing: the switch row, the question before the first set-up, progress, answers before and after (`Refusal`, `call`, `found`). |
| `src/tests.rs` | Page tests against `crates/brain/tests/golden/brains.json` and small fakes. |
| `src/bin/models-shot.rs` | Pictures of the tabs with no window (`--features shot`). |

## Brain routes it uses

| Route | For |
|---|---|
| GET `/api/models` | Catalog, models here, found files, downloads, roles in use |
| GET `/api/roles` | Roles and their choices |
| GET `/api/settings` | `sessionBrains` (role-set models) |
| GET `/api/hardware` | This computer, for fit |
| GET `/api/cloud-brains`, POST `/api/cloud-brains/use` | The Cloud tab (`cloud_tab`; `state::Cloud`, `cloud_use_call`) |
| POST `/api/models/download`, `/pause`, `/resume`, `/cancel` | Downloads |
| POST `/api/models/download` `engine:<id>` (`@newest`, `@missing`), `/api/engines/back`, `/api/engines/remove` | The Programs tab |
| POST `/api/models/find-on-drives`, `/api/models/scan` | Find on my drives, Rescan folders |
| POST `/api/models/role`, `/api/models/use` | Roles, Make default |
| POST `/api/settings` `{sessionBrains}` | Role-set models |
| POST `/api/own-models/inspect`, `/api/own-models`, `/api/own-models/remove` | Add or remove a model file |
| POST `/api/catalog/latest` | Check for new models |
| GET `/api/refusal`, POST `/api/refusal/switch`, `/setup`, `/stop`; events `lab`, `lab-done` | Answer without refusing |
| event `downloads` | Live download rows |
| event `settings-changed`, and coming back to the front (`on_front`) | Everything read again, so a key pasted or Cloud brains turned on in Settings shows at once |

## Touches outside the crate

- `crates/pages/settings/routes.json`: `activeModels` and `sessionBrains` rows open this page (`goTo: models`);
  `crates/pages/settings/src/lib.rs` knows the `models` page id.
- Shares `lightsmith_page_settings::setup::engines_for` with the first-run setup.

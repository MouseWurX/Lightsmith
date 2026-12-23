# Handoff: game switch, Blender link, Answer without refusing (gap group 9C)

Branch `claude/project-thread-t6gpqo`, from main `a4fbecd`. No pull request of its own: it lands in the parity stack.
Reference: Bob main `8fb590e`, read only.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `refusal.rs`, `place.rs` (context sizes), `data/blender/`, `data/pdf-glyphs.json`.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `game_switch.rs`, `blender.rs`, `pdf_glyphs.rs`.
- [crates/pages/models/MAP.md](../../crates/pages/models/MAP.md): `refusal.rs`. Tools page "3D in Blender"; Files page Smooth blend and Mesh filters; Settings `brainCtx` form (FORMS.md, `rowFrom`).
- `crates/core/src/quick_check.rs`: the install check.

## Where it stands (22 December 2026)

| Piece | State |
|---|---|
| Game switch | On by default. NVIDIA only; most games on Linux are not seen. Tested with a made-up card; not on a real one. |
| Blender | Add-on on port 9878 (Bob's is 9877, so both can run). Ran in a real Blender 5.3.1 with no window. The install button and a windowed Blender are untested. |
| Answer without refusing | Off until switched on. Tested end to end with a made-up engine, by file and by live dial. Never run on a real model: unproven in our lab, as we have yet to test. |
| 2M and 4M context | Offered for Qwen 4 only, with Extended context on and a size picked by hand. Unproven in our lab, as we have yet to test. |
| PDF glyph names | Same text as Bob main on 8 PDFs. Bob's layout mode is not ported. |
| Install quick check | `bob-core --quick-check` after copying the files; exit 0 or 1, a line for each check. |

Nothing here has been checked in the app by a person.

## How it differs from Bob

- Game switch: a job set aside waits whatever its size. Gaming isn't left while a game is on and the card is briefly idle.
- Refusal switch: the search's try files are removed however the job ends; a saved live result on an engine without the
  dial says so. A control vector set by hand in a model's flags wins.
- Bob's Normal session default of 64K (his commit 14b5e31) is not applied here.
- `/api/gaming-lock` has no button in the window yet.
- `lab-context` was recorded again from Bob main, where an own model of unknown length is offered up to 1M.

## Credits

Refusal direction by difference of means and its projection: Arditi and others, "Refusal in Language Models Is Mediated
by a Single Direction". The per-layer shapes and the search for few refusals at the least change follow Heretic
(p-e-w/heretic). Both reached us through Bob's refusal-switch.js.

## Next step

1. A person tries each piece in the real app: start a game, install the Blender add-on, set up Answer without refusing.
2. Time the refusal set-up on a real card and replace the "10 to 20 minutes" estimate.

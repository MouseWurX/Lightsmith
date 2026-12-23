# model-lab: the Forge

The Forge is part of Lightsmith: the PC-side runner (`forge/forge.mjs`) that rents one GPU, sends it the plan and the
lessons, watches the run and brings the models home, plus the scripts the rented GPU runs (`forge/pod/`), the Forge's
own plans (`forge/plans/`) and the shared rental safety code (`kit-common/`).

Brought over from Bob (`app/model-lab/`, MouseWurX/Bob at ca88d265a8448e106c6628bbaf7f508d497f2431, GPL-3.0 like
Lightsmith) on 7 December 2026, as it was. The owner's split: the Forge, its run scripts and the rental plumbing are
Lightsmith's; the model science (recipes such as how to heal, blend or cut) comes from the Models project.

Left out: `forge/aifeui-bundle.mjs` and `forge/fnri-remote.mjs`, which read Bob's own app code (`src/lab-watch.js`,
`lab-peek.js`), and the rest of Bob's model-lab scripts. `never-gate.mjs` and `lesson-ledger.mjs` came along because
`forge.mjs` needs them.

The Lab finds this folder as `model-lab` in Lightsmith's home or beside the program (`crates/brain/src/lab_pages.rs`
`forge_candidates`), or wherever `forgeDir` in config.json points. Nothing here runs without the owner's press on a
purchase card. Rules for rentals: Bob's `app/model-lab/AGENTS.md` section 3 still applies (dollar caps, the watchdog,
canary rentals for anything new). How-to: [forge/README.md](forge/README.md).

# Handoff: instant file search

Branch `claude/project-thread-gq8r94`: pull request #54 (merged 8 Dec 2026), then the Ctrl+K and Files page pull request. The owner asked whether Everything-style file search would
help, then said to build it in as a tool models can use when they run in Lightsmith, and to make it fuzzy. On 7 Dec
2026 the owner picked "Built-in index plus model tool" (Path 2, Tier A below, with find_files); Ctrl+K and the Files
page follow in a second PR. The rest of this file is the scope that pick was made from.

## Where it stands

- 7 Dec 2026: **built** (brain side). `crates/brain/src/file_index/` holds the index, fuzzy search, folder walk, saved copy,
  background thread, `GET /api/core/find-files` and the `find_files` tool. Off by default: Settings, Tools, "Instant
  file search" (config.json `fileSearch`, plus `fileSearchFolders` and `fileSearchSkip`). Help topic `#file-search`.
- Tested: the verify command (build and test the workspace) on Linux; 21 new tests on made-up file trees. On a
  made-up index of one million names a search takes 13 to 31 ms on a 4-core cloud machine (the timing test prints it).
- **Not yet checked in the app.** Needs a person on Windows: switch the setting on, wait for the first index, ask the
  assistant to find a file by a misspelled name. Also unmeasured: how long the first walk of a real home folder takes,
  and the index's memory on a real disk.
- 8 Dec 2026: **on by default** (owner's rule of 8 Dec: features are on once they work, and tests run with them on).
  `file_index::is_on` reads an unset `fileSearch` as on; the settings row defaults to on. The Node prompt parity test
  (`crates/brain/tests/prompts.rs`, `without_find_files`) checks find_files sits right after list_folder, then takes it out.
- 8 Dec 2026: **Ctrl+K and Files page results built** (second PR). Ctrl+K asks the route 150 ms after typing stops and
  shows 4 to 6 files under the pages and settings; Enter opens a file or folder. Files, "This computer" tab: search box,
  index status line, up to 100 matches, Open (viewing files and folders only; programs and scripts get Show in folder),
  Show in folder, Copy path. Tests: `crates/ui/src/find.rs` unit tests and `crates/pages/files/tests/fake_brain.rs`
  `this_computer_finds_files_by_name_as_you_type` (a fake brain; writes screenshots with `LIGHTSMITH_SHOT_DIR`).
  **Not yet checked in the app.**
- **Needs the front door on.** The route is answered by bob-core (the Rust brain's front door). While the app runs
  Node's brain alone (`crates/app/src/host.rs`, front door off), Ctrl+K shows no files and the Files tab says the index isn't
  answering. The parity thread's default-on change turns the front door on; nothing here works around that.
- The tool reaches models only where the Rust chat loop runs (the `agent` group, a cut-over group). While Node runs
  chats, the route works but Node's model has no find_files (Bob is never changed).

## Next steps

1. A person checks it in the running app (above).
2. Done (second PR): Ctrl+K file results and the Files page "This computer" tab. A person checks both in the app once
   the front door is on.
3. Point the "look first" nudge (`agent/guards.rs look_first`) at find_files when it is on (left alone for now: its
   words are Bob's and parity-tested).
4. Later, only if wanted: Everything as an extra backend on Windows (Path 1), and the whole-drive NTFS reader (Tier B).

## Code map

[crates/brain/src/file_index/MAP.md](../../crates/brain/src/file_index/MAP.md) (every file and where it plugs in),
[crates/brain/src/MAP.md](../../crates/brain/src/MAP.md) (section "Instant file search"),
[crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md) (tools, step 2), [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md)
(routes.json), [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md) (help.md, settings catalog, `find.rs` file results),
[crates/pages/files/MAP.md](../../crates/pages/files/MAP.md) ("This computer" tab, `find_tick`, `open_found_path`).

## What failed or was left out

- Nothing failing. No file-change watcher crate was added: after the first walk, every folder's change time is read
  every two minutes and only changed folders are listed again. A file edited in place keeps its folder's time, so its
  size and date in the index can be a round behind; every result is checked on disk before it is shown.
- The typo pass runs only when nothing matches with letters in order (one typo in a short word fits too many names).

## What it is

Find files and folders **by name**, in well under a second, across the user's drives. Not the text inside files: that
stays with `search_files` (content search, Bob's tool) and document lookup.

Three users of one index:

1. **The model** (main goal): a new read-only brain tool, `find_files`.
2. **Find anything (Ctrl+K)**: file results under the pages, settings and chats it lists today.
3. **The Files page**: a "Find on this computer" box beside Made files and References.

## Where it plugs in (as scoped)

| Place | What is there now | What changes |
|---|---|---|
| `crates/brain/src/agent/tools.rs`, `toolbox.json` (groups) | `list_folder` (one folder), `search_files` (text inside files, walks folders, capped at 60 hits) | Add `find_files` (own schema file) after list_folder when the setting is on. Read-only, so no approval card. Bob has no such tool, so it has no parity recording; it gets its own tests |
| `crates/brain/src/agent/file_tools.rs` | Runs the file tools | Runs `find_files` against the index |
| `crates/brain/src/agent/guards.rs` (`look_first`, `LOOKS`) | Tells the model to `list_folder` Documents, Desktop, Downloads before saying a file can't be found | Point it at `find_files` first when it is on |
| `crates/brain/src/` (new module, e.g. `file_index/`) | Nothing | The index, its backends and `GET /api/find-files?q=&limit=` |
| `crates/ui/src/find.rs`, `crates/app/src/main.rs` (`find_items`) | Ranks a fixed list collected when the dialog opens (`Page::finds`); no network | Add a live source: as you type (short delay), ask the brain's route and show file rows below the fixed results. Opening a row: Open or Show in folder (the Files page's `Shell` already does both) |
| `crates/pages/files/src/` (`lib.rs`, `view.rs`, `model.rs`) | Made files and References from the brain | A search box that calls the same route; rows use the existing Open, Show in folder, Copy path |
| `crates/ui/help.md` | Help topics | A topic for the setting and what is indexed |

Code map files for this work: [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md),
[crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md), [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md),
[crates/app/MAP.md](../../crates/app/MAP.md), [crates/pages/files/MAP.md](../../crates/pages/files/MAP.md). The build PR adds the new module to
`crates/brain/src/MAP.md` and the new route to `crates/pages/files/MAP.md`.

## The two ways to get the names

### Path 1: ask voidtools Everything, when it is installed

- **How**: Everything 1.5 answers over a named pipe (`\\.\PIPE\Everything IPC Session <id>`, SDK3); 1.4 answers over
  window messages (WM_COPYDATA, SDK2). Both can be called from Rust directly, no DLL needed (the community crate
  `everything-ipc` shows it can be done; its licence is not stated on docs.rs, so we would write our own small client
  rather than depend on it).
- **Licence**: the SDK3 repository (github.com/voidtools/everything_sdk3) is MIT. We would only talk to an Everything
  the user installed themselves; we would not bundle or install Everything.
- **Needs**: Windows, Everything running. Nothing to set up on our side.
- **Good**: small (about 1 to 2 days), instant, covers every drive, no admin prompt from us.
- **Limits**: only Windows, only for people who have Everything. Plenty of users won't.

### Path 2: our own index, built in (recommended as the main path)

Two tiers, so it works everywhere with no admin prompt, and gets faster on Windows only if the user agrees to it.

**Tier A, every system, no admin.** Walk the folders once in the background (parallel walk), keep the names in a
compact in-memory index (one string arena plus parent links, roughly 50 to 100 bytes a file: a few hundred MB for
very large disks, far less for a home folder), saved to the app's data folder so a restart doesn't re-walk.
Keep it fresh with the system's change watcher (ReadDirectoryChangesW on Windows, FSEvents on Mac, inotify on
Linux, through the `notify` crate). Matching is fuzzy (see "Fuzzy matching" below).

- First walk of a home folder: seconds to a few minutes, depending on the disk (unproven in our lab, as we have yet
  to test). Search after that: milliseconds.
- Linux limit: inotify has a per-user watch count limit; very large trees fall back to a slow rescan of the parts
  it can't watch, and say so on the setting's status line.
- Non-NTFS drives on Windows (USB sticks, exFAT) use this tier too.

**Tier B, Windows NTFS, faster and whole-drive, needs admin once.** This is Everything's own method: read the
drive's master file table (MFT) with `FSCTL_ENUM_USN_DATA`, then follow the change journal with
`FSCTL_READ_USN_JOURNAL`. A whole drive of millions of files indexes in seconds and stays current with almost no work.

- Opening a drive for this needs administrator rights. The clean way (Everything does the same) is a small Lightsmith
  helper service, installed once with one normal UAC prompt when the user turns the option on, that does only this
  and hands names to the app over a local pipe locked to that user. We never bypass UAC, never ask again after the
  one install, and the app runs fine without it (Tier A).
- The service sees every file name on the drive, including other accounts' files. It must only hand out names under
  folders the asking user can open.
- Installing a service is "risky to users' machines" under AGENTS.md, so Tier B needs the owner's go on its own, and
  real testing on Windows hardware before release.

**Mac and Linux extras (optional, later):** Spotlight (`mdfind`) on Mac and `plocate` on Linux already keep name
indexes; we could ask them when present, the same way Path 1 asks Everything. Tier A stays the base.

## Fuzzy matching (owner's ask)

The owner wants it fuzzy. "Fuzzy" covers two things, and we want both:

1. **Letters in order, gaps allowed**: `bdgt26` finds `budget_2026.xlsx`, `lsmapmd` finds `lightsmith/MAP.md`. This is
   what fzf, Helix and VS Code's file picker do (an alignment score with gap penalties, bonuses at word starts and
   after `/`, `_`, `-`, `.`, case changes).
2. **Typos**: `buget`, `budegt`. Gap matching alone doesn't fix these; a misspelled letter means no match.

Plan: one search, three stages, all in the brain's index.

- **Stage 1, candidates fast.** Keep a trigram index (every 3-letter piece of each lowercased name points to the names
  that hold it). A query's trigrams pick the candidates; names sharing most of the query's trigrams survive, which is
  what tolerates one or two typos. Very short queries (under 3 letters) skip this and scan names directly.
- **Stage 2, score.** Run a gap-aware matcher on the candidates. `nucleo-matcher` (the matcher behind the Helix
  editor; its own page reports about 6x faster than skim and filtering 3 million items with barely any delay) is the
  first choice; its licence (we believe MPL-2.0, to confirm before use) allows use as a dependency, with credit. If a
  candidate fails the in-order match, a cheap edit-distance check (one or two letters off) still lets it through with
  a lower score.
- **Stage 3, rank.** Score, then: whole-name or word-start hits above mid-word, file name above folder path, shorter
  paths and recently changed files a little higher, and files the user opened from Lightsmith before higher again. Keep
  only the top 50 with a small heap instead of sorting everything.

Speed on a full drive (estimates, unproven in our lab, as we have yet to test): a whole Windows drive is usually 1 to
5 million names. A plain parallel scan of 5 million names with a fast matcher takes tens of milliseconds on a modern
8-core CPU; the trigram stage cuts that to a few thousand candidates for most queries, so each keystroke should
answer in under 20 ms. The trigram index adds roughly 30 to 60% to the index's memory. The build PR measures this
on a fake 5-million-name index in a test (a timing printout, not a pass/fail limit) and on a real drive by a person.

Exact modes stay available for the model: quotes for an exact name, `*.ext` and `folder:` filters, so `find_files`
can be precise when it knows the name.

## What the model gets

`find_files` (read-only, no card):

- `name` (required): words or a pattern, like `budget 2026` or `*.blend`.
- `folder` (optional): only under this folder.
- `kind` (optional): file or folder.
- Returns up to 50 rows: full path, size, last changed, newest first among equal matches; says how many more there
  were and whether the index is still being built.

The tool list is set once per run and stays the same each step, so the prompt prefix (and the server's cache) stays
stable.

## Setting and privacy

- One setting, "Instant file search" (off by default, per AGENTS.md "everything new is off by default"), plus one
  list "Folders to leave out". When on, Tier A indexes the home folder and the drives the user ticks.
- Windows only: "Index whole drives faster (needs administrator once)" turns on Tier B. This is the one extra switch;
  if that reads as an option inside an option, Tier B can instead be offered once as a button on the setting's status
  line.
- The index never leaves the computer. Hidden and system folders (`$Recycle.Bin`, `Windows`, `node_modules` and
  the like) are left out by default.

## Effort (rough)

| Piece | Size |
|---|---|
| Tier A index (walk, store, watch, fuzzy match with trigrams) + `find_files` tool + route + tests with fake file trees | about 1 week |
| Ctrl+K live file results | 1 to 2 days |
| Files page search box | 1 day |
| Path 1, Everything client (pipe and window messages) as an extra backend on Windows | 1 to 2 days |
| Tier B: MFT + USN reader, helper service, install with one UAC prompt, access check | 1 to 2 weeks, plus owner review and real-machine tests |

## Risks

- **Memory and disk**: whole-drive indexes on big disks cost hundreds of MB. Tier A starts with the home folder only.
- **Fresh index after downtime**: Tier A misses changes made while the app was closed; it rescans changed folders by
  their modified time at start. Tier B doesn't have this problem (the journal remembers).
- **Service security** (Tier B): runs as SYSTEM, so it must be tiny, take no commands except "search", and check
  the caller's access. Needs a signed build to avoid SmartScreen trouble.
- **Linux watch limits**: see Tier A.
- **Tests**: AGENTS.md says tests never read the real computer. Every backend takes a fake source (a fake file tree,
  fake MFT records, a fake Everything pipe).

## Recommendation

Build Path 2 Tier A first, with `find_files` for the model, in one PR; then Ctrl+K and the Files page as one small
PR. Add Path 1 (Everything) as a cheap extra on Windows when it is running, because it gives whole-drive speed with no
admin prompt from us. Hold Tier B (MFT service) until Tier A has been used in the real app and whole-drive speed turns
out to matter.


## Sources

- voidtools Everything SDK: https://voidtools.com/support/everything/sdk
- Everything 1.5 SDK (SDK3, named pipe): https://voidtools.com/forum/viewtopic.php?p=75676
- SDK3 repository (MIT): https://github.com/voidtools/everything_sdk3
- nucleo-matcher (fuzzy matcher): https://docs.rs/crate/nucleo-matcher/latest
- everything-ipc crate (Rust client, shows the pipe and window-message calls): https://docs.rs/crate/everything-ipc/0.1.3

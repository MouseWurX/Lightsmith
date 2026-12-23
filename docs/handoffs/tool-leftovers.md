# Handoff: the last tool refusals in the Rust brain (slice 6)

Slice 6 of the Rust-brain-only plan: the tool paths that still answered "not ported yet" in making.rs, office_hand.rs,
files_hand.rs and calendar.rs, plus the two More tools switches that `check_settings` refused. Ported by recording
against Bob (4ac3ae6), as [rust-brain-tools.md](rust-brain-tools.md) describes.

## Where it lives (code map)

| Part | Bob | Rust |
|---|---|---|
| save_spreadsheet, and "Let the app save real Excel files" (realXlsx) | tools.js t.save_spreadsheet, sheetFile; tool-gaps.js csvRows, xlsxEntries; verify.js afterTool | crates/brain/src/agent/sheet.rs (new); file_tools.rs `check`, `approval_group`, `after_tool`, `read_only_roots`; run_tools.rs `run`, `summary` |
| Print (Files Hand gap fix, printFiles) | tool-gaps.js printCommand; hands-files.js planFiles, applyFiles | files_hand.rs `print_command`, `plan_action`, `apply` |
| Save as | save-as.js; brain-tool-runs.js autoSaveAs, savesInto; save-to.js keepAt | crates/brain/src/agent/save_as.rs (new); making.rs `auto_save_as`, `keep_at_with`, `saved_line`, `Made::DoneOffer`, `Painted.saved_as`; live.rs `save_as`, `made_note`; office_hand.rs `picture_job`, `media_job`, `Ox::ffmpeg_exe`, `Ox::os_key` (now crate-visible); file_tools.rs `made_last` |
| Maestro pictures and clips, ComfyUI pictures | maestro.js; brain-making.js viaMaestro, makeImage | crates/brain/src/agent/maestro_comfy.rs (new), through painter_run.rs `local` |
| Calendar edge cases | calendar-read.js loadCalendar, calendarTool, expand | calendar.rs `load_file`, `run`, the repeat walk |
| "Check done when nothing was found" (honestNothing) | tool-gaps.js saysNothing, goneWithoutStep, cardWithoutStep; honest.js checkRecord | guards.rs `says_nothing`, `gone_without_step`, `card_without_step`, `check_record(.., nothing)`; flow.rs `check_record` |
| The two rows lifted | | mod.rs `check_settings` |

Maps: crates/brain/src/agent/MAP.md (four new rows), CODEMAP.md (this file).

## Where it stands

All ported, no refusal left in these four files except "without the computer's details", which only the prompt test
(no machine) reaches.

Tests:
- Recorded against Bob: `sheet-csv`, `sheet-real-csv` (the write card, a quoted comma, the ledger), `files-print`
  (the plan card with a folder row blocked; answered No so nothing prints), `honest-nothing` (the card claim and the
  memory claim corrected), `save-as-named` (a type named, FFmpeg missing), `save-as-tool` (same type kept, save_to
  .jpg needing FFmpeg, nothing to keep as MP3). record.mjs takes `noFfmpeg` (PATH without FFmpeg, as the replay has).
- tests/checks.rs compares Bob's checkRecord with `nothing: true` on every sentence (gen-checks.mjs `recordNothing`,
  six new sentences).
- Unit tests: sheet.rs (CSV rows, cells, column names, safe names), files_hand.rs (print commands per system),
  calendar.rs (odd INTERVALs, odd settings), save_as.rs (FFmpeg need, kinds, own files only), maestro_comfy.rs
  (Maestro and ComfyUI against stand-in servers, workflow filling, this computer only).

Differences from Bob, on purpose:
- Bob's verify pattern never finds the file in a real .xlsx answer, so every .xlsx read as missing and was saved
  twice. Here the Excel answer is read, and a missing file is an error for that step, not a second try.
- The workbook's parts are dated 1 January 1980 (no save time inside the file).
- ComfyUI must be on this computer, as Maestro must (Bob sent the workflow to any address).
- A calendar file named without its whole path says so (Bob read it from his program folder); entries in the
  calendars list that aren't calendars are named as unreadable; an INTERVAL that isn't a whole number is rounded down,
  and an endless one shows the event once; a file that can't be read gives the system's reason.

Defaults: honestNothing and realXlsx are on the default-on audit's "turn on" list ([docs/default-on.md](../default-on.md));
the parity thread's first-run seeding switches them on. printFiles, Maestro and ComfyUI stay as the audit says (tool
access is the owner's call; ComfyUI is a workshop switch).

## Checked against the do-not-port list (/unhobble rules, Dec 21)

No call caps, step limits or whole-request time limits were added; the local servers (Maestro, ComfyUI) have a
connect limit only, and every new refusal is a plain tool error the model can work around (no `unsupported`). The
cards (save_spreadsheet outside the ledger, print) go through the same check path as write_file, so Skip approvals
shows none. One follow-up: save_spreadsheet keeps write_file's "only inside the read folders" rule as main has it
today. When the parity thread's "Skip approvals may save outside the ticked folders" (file_tools.rs `outside_ok`)
lands, sheet.rs `sheet_file` should use it too.

## Not yet checked in the app

Unproven in our lab, as we have yet to test: a real printer (lp, Start-Process -Verb Print), a real Maestro or
ComfyUI server, Save as with FFmpeg on Windows and Mac, a real .xlsx opened in Excel and LibreOffice.

## Next step

Merge, then a device check on npc through the runner: print a text file, save a spreadsheet as .xlsx and open it,
paint a picture "as a jpg" with FFmpeg set up.

# Handoff: no data out (Lightsmith sends no usage data)

The owner's rule of 7 December 2026: nothing Lightsmith ships or starts may send usage data. If a tool is good, its
phone-home part is stripped, and a tool we change ships bundled as our own version. Bob's work is reused, not redone:
his phone-home scan (Bob's `privacy/phone-home-scan-2026-12-07.md`) and Bob PR #469 (`src/quiet-tools.js`). Bob is a
reference only and is not changed here.

## Where it stands

- Done in code. The full verify command passes on Linux; the network recording passes on Linux (below).
- Not yet checked in the app. The Lab parts (`lab_run.rs`, `lab_challenge.rs`, `lab_survey.rs`) need the owner's review.

## What it does

- `crates/brain/src/no_data_out.rs` holds the switch list. `runner.rs command` (everything started through `Outside`),
  `lab_run.rs command` and `lab_challenge.rs run_tool_lines` set every switch last, so nothing earlier can turn one
  back on. `crates/app/src/host.rs` sets them on Bob's brain program (Node) and bob-core; Node passes its environment on to
  what it starts (npm, MCP servers, coding agents).
- LibreOffice: before each office job, Lightsmith writes update check, crash reports and usage collection off into
  its own office profile (`office-profile/user/registrymodifications.xcu`), keeping anything already there. That
  Bob's `office-uno.py` starts LibreOffice with that profile is unproven in our lab, as we have yet to test.
- Blender (item 2 of Bob's note): Lightsmith has no Blender modelling of its own, so "smooth blend by default with a
  Mesh choice" has nothing to apply to. The one Blender piece was the MCP preset that installs the third-party
  `blender-mcp` add-on; it is no longer offered (`hands.rs mcp_presets`). Servers a person already added are kept.
- Not touched: the engine launcher. Lamplight, whisper.cpp, sd.cpp, Piper, Kokoro, FFmpeg send nothing (the scan).

## Tests changed

- `crates/brain/tests/lab_survey.rs` (Lab): the "survey writes nothing" snapshot leaves out `office-profile`, LibreOffice's
  own working folder, where Lightsmith now writes its settings first.
- `crates/pages/tools/tests/tools.rs`: the preset step uses Unreal's preset; asking for the Blender one changes nothing.
- `crates/brain/tests/golden/hands.json`, `fresh.json`: the Blender preset taken out, with a parity ignore in `cases.json`.

## Network recording

`crates/brain/tests/no_data_out.rs real_tools_send_nothing` (run with `-- --ignored --nocapture`) points each real tool at a
recorder on this computer as its web proxy, refuses every connection, and runs each tool bare, then as Lightsmith
starts it. Result on Linux, Dec 7, 2026 (npm 10, huggingface_hub and Gradio from PyPI that day):

| Tool | On its own it tried | Started by Lightsmith |
|---|---|---|
| npm `--version` | nothing (its update check had already run that day) | nothing |
| Hugging Face `send_telemetry` | huggingface.co twice | nothing |
| Gradio launch | api.gradio.app, huggingface.co twice | nothing |

A tool that ignores proxy settings would get past the recorder; Bob's "Where Bob connected" log (Bob PR #394) watches
the whole computer instead. Not yet run on Windows or Mac.

## Next steps

1. uv has no switch (it puts the computer's details in every download's User-Agent). Bob built a trimmed uv
   (Bob PR #469: `installer/quiet-uv`, its own release workflow). Once that release exists, point Lightsmith's uv
   download (`engine_install.rs`, `workshop.rs uv_exe`) at it. Not done here: it waits on Bob's release.
2. Run the network recording on the desktop (Windows) and in the real app; then this is done.
3. When Bob's local-only Blender connection is ready, add it as a preset in place of the old one.
4. Codex, Gemini CLI and Qwen Code keep their switches in settings files or flags (`FILE_SWITCHES`); Lightsmith's own
   code starts none of them. If it ever does, apply them where it starts them.
5. The Ollama Windows app's update check has no switch; Lightsmith never starts Ollama, it only talks to one the user
   runs.

## Code map

- `crates/brain/src/MAP.md` "No data out"; `crates/app/MAP.md` `src/host.rs`; `crates/brain/tests/MAP.md` `no_data_out.rs`.

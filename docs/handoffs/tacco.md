# Handoff: TACCO (Star Citizen plugin)

Branch `claude/project-thread-kl6ktq`. Pull requests: #34 (live reader, merged), the speech and landing PR (open). Code map: [crates/pages/plugins/MAP.md](../../crates/pages/plugins/MAP.md).

## Code map locations

- [crates/pages/plugins/MAP.md](../../crates/pages/plugins/MAP.md), rows for `src/views/copilot.rs` and `src/views/copilot/` (feed,
  callouts, voice, user_cfg, keys, command, macros, listen, screen, target, `live/` discover, gamelog, client, pb, decode).
- Same map, "Data kept outside the plugin folder" (`<home>/plugin-data/<id>/`) and "Catalog".
- [crates/core/src/plugins.rs](../../crates/core/src/plugins.rs) for the manifest rules (where the GUPPI `games` key lands).

## Where it stands (2026-12-06)

- TACCO 0.3.0 (merged in #34, in the plugin catalog): reads the live game (Game.log discovery, gRPC stream, own
  protobuf decoder), reconnects across game restarts, records sessions for replay, user.cfg setting names corrected
  and applied to every channel folder.
- Tested: `cargo test --release -p lightsmith-page-plugins` on Linux, including a fake game server streaming over
  real HTTP/2; CI passed on Windows, Mac and Linux.
- **Not yet checked in the app.** Needs Star Citizen running with telemetry on (the layout comes from the
  sc-telemetry project's notes, tested by them on PTU 5.0.0 only).

## Speech and landing (2026-12-07, #59 merged)

- Callouts are spoken (Callouts switch, now saved in settings.json, off by default) in the voice set up in Settings,
  Voice, from the reading thread itself, so they are heard while the game has the screen. A short queue: urgent
  lines (priority 8 and 9) cut in, lines older than 6 seconds are dropped. A voice that fails shows why on the card.
- New readings from the stream: altitude (6), radar altitude (7), vertical speed (8), heading (10).
- New rules: gear still down after take-off (gear down, above 40 m, faster than 30 m/s; four lines in turn, again
  every 30 s), sink rate (below 200 m above ground, descending faster than 12 m/s), entering and leaving armistice,
  comms in and out of range (from Game.log, `live/gamelog.rs`).
- Rules can now give `say` as a list (taken in turn) and `repeat` (seconds) for reminders.
- Unproven in our lab, as we have yet to test: the sign of vertical speed (we assume negative is down), the
  thresholds, and the Game.log wording (from voidput/sc-telemetry's catalog, MIT, PTU 5.0).
- Tested: `cargo test --release -p lightsmith-page-plugins` with a fake voice and a written Game.log.

## Aviation alerts (2026-12-07, #61 merged)

Built-in rules in `callouts.rs` `DEFAULTS`: "Pull up" (descending faster than 40 m/s below 250 m), "Too low, terrain"
(below 40 m faster than 120 m/s, gear up), "Too low, gear" (below 30 m, slow, descending, gear up), "Retard" or "Gear
overspeed" (gear down faster than 100 m/s). Thresholds are first guesses; unproven in our lab, as we have yet to test.

## Voice commands (2026-12-07, #61 merged)

- Voice commands switch (off by default, saved): hold the push-to-talk button (default `mouse5`; "Push-to-talk button",
  Change, then press any key or mouse button 3 to 5; Escape cancels), speak, let go. Speech
  goes to the brain's `/api/transcribe`; `command.rs` turns the words into a command; the reply is spoken.
- Game actions (`live/action.rs`, `TriggerGameAction`): navigation, SCM, mining, salvage, scanning and quantum modes,
  engage quantum, gear up and down, lights on and off, flight ready, power on and off. Only that list is ever sent
  (no self-destruct, eject or emergency exit). Turning Voice commands on sets
  `server.game.telemetry.trigger.actions.enabled = 1` in each user.cfg that already has our block (0 when off).
- Keypresses (`macros.rs`, `keys.rs`, Windows `SendInput` scan codes): "set speed 150" taps the speed limiter keys
  (mouse wheel by default, editable) while watching the ship's speed and says "Increasing velocity" or "Decreasing
  velocity"; "limiter quarter/half/three quarters/full/N percent" goes to the bottom and counts notches up; macros
  ("phrase: steps", one per line); Wiggle and Auto-run switches (off by default, not saved, no warning text) plus
  "wiggle on", "auto run on", "auto walk on", "stop". Pressing back yourself stops auto-run.
- Unproven in our lab, as we have yet to test: action names and the trigger call (sc-telemetry notes, PTU 5.0), the
  limiter's 20 notches from bottom to top, whether the limiter follows mouse wheel notches one for one, push-to-talk
  with the game in front. "Set speed" needs the throttle forward, since the game doesn't report the limiter's value.
- Tested: `cargo test --release -p lightsmith-page-plugins` (121): command words, macros, hands with a fake keyboard
  and a pretend ship, the trigger call against a fake game server, push-to-talk with fake ears. The Windows key code
  was type-checked for x86_64-pc-windows-gnu; CI builds it on Windows.

## Next step

1. GUPPI's PR #31 adds the `games` key and bumps TACCO to 0.3.1; the plugins repo's PR #1 mirrors it after #31.
2. A person checks TACCO in the running app.

## Speech on another computer (2026-12-07)

"Speech on another computer" (callouts card): an address such as `laptop:3000` sends `/api/speak` and
`/api/transcribe` to that computer's Lightsmith instead of this one (`voice.rs` `Where`, `other_computer`). Only
addresses on your own network or Tailscale are taken (no-data-out). Telemetry, Game.log, callout rules, game actions
and keypresses stay on the gaming computer; TACCO runs no model of its own. Unproven in our lab, as we have yet to
test: the other Lightsmith must accept calls from this computer (remote access on). A passcode-locked Lightsmith
signs devices in through Node's remote access, which TACCO doesn't do yet.

## Owner's requirements for what comes next (2026-12-07, not built)

1. **Macros stay customizable.** Today they are typed lines ("phrase: steps"). Whatever comes next (a recorder, a
   list editor, Routines' node editor) must keep every macro editable by the player: its phrase, keys, holds and
   waits.
2. **Measure before planning.** Lightsmith asks the player to launch the game with Lightsmith running and go to a
   busy area such as ArcCorp, then measures what the game and TACCO use (graphics card, memory, processor), so GUPPI
   can plan which models and features fit alongside the game.
3. **Wait for the Mirage results** (owner's card) before gang recognition from reference armor photos (spoken
   confidence: 90 to 100 "I'm certain", 80 "I'm sure", 70 "I'm confident", 60 "I'm fairly confident", 50 "I think
   so", under 50 "I'm guessing"; players and NPCs look alike, so never claim which from looks). Mirage results came
   in (it can't tell armor apart or read small HUD text); the owner chose target cycling first, gang matching after,
   with a separate picture-matching model.
4. **Tag rules for the vision plan** (owner, 2026-12-07, plan only). In a hostile area, a person with no party tag over
   their name is hostile; a person with a tag is in your party. A red tag on a ship means hostile; a white tag means
   a neutral ship, called "possible hostile". Location from Game.log (zone, jurisdiction) narrows which gangs are
   likely before armor matching.

## Target cycling (2026-12-08)

Say "target the Cutlass Black" (or any ship name): TACCO presses Cycle hostiles (5) up to 12 times, then Cycle
friendlies (6) up to 12 times, reads the whole screen with Windows OCR after each press, and stops when that name
appears somewhere it wasn't before the press. It then says "Target cutlass black, one hundred forty meters". When the
distance next to the name isn't read, it reads that area again at twice the size. "Next hostile", "next friendly",
"next attacker" and "next target" press the key once. The three cycle keys are editable on the Voice commands card.
Code: `screen.rs`, `target.rs`, `macros.rs` (`Job::Target`, `Job::NextTarget`), `command.rs`.

Why Windows OCR: tested on the owner's HUD pictures (2026-12-08): Windows OCR read 4 of 4 target names and 4 of 5
distances (5 of 5 allowing one wrong letter) in 0.14 s a picture; PaddleOCR read 5 of 5 but took 34 s a picture on
the CPU. The one Windows OCR missed was the small "(0.14KM)" in the target box, hence the 2x second look. The whole
screen is read, never a fixed box, because the MFDs move with head or eye tracking and camera shake. Nothing leaves
the computer.

Unproven in our lab, as we have yet to test: the 250 ms wait after each press (`SETTLE_MS`), reading at 4K (cut
into overlapping tiles at Windows OCR's size limit), the game in exclusive fullscreen (GDI capture may come back black;
borderless works), and whether a ship's own marker text can stop the search early. Tests use a pretend screen; the
Windows code was type-checked for x86_64-pc-windows-gnu.

Next: gang matching (person finder plus a picture-matching model against reference armor photos), and the owner's
in-game check of target cycling.

## Mining scan numbers and StarStrings game text (2026-12-08, TACCO 0.4.1)

Asked for by the owner (thread "Build StarStrings customizer in TACCO"). Code map: `crates/pages/plugins/MAP.md` rows for
`copilot/mining.rs`, `copilot/strings.rs`, `copilot/zipread.rs`.

- **Mining scan numbers** (`mining.rs`): type the RS number a scan ping shows, or say "RS 6340" with Voice commands,
  and TACCO names the ore and rock count, rarest first: "6340: two Quantainium rocks, legendary." A ping is one ore's
  RS times its rocks (up to 12). With 4.10.3's numbers, every value for 1 to 6 rocks is one ore and count except
  19200 (6 Savrillium or 5 Aslarite). No exact fit: the closest within 1 percent, said as a maybe. Numbers ship in
  the page data (`data.mining`, 4.10.3 as StarStrings lists them, rarity as the game's mining guide groups ores) and
  are replaced by newer ones each time the customizer downloads StarStrings (from its "Ore (RS N)" names).
- **StarStrings game text** (`strings.rs`, `zipread.rs`): MrKraken's community text pack
  (github.com/MrKraken/StarStrings). One switch per area (contracts, component tags, missile tags, mining, illegal
  goods, everything else), all on. Install: reads the game's own global.ini out of `<channel>/Data.p4k`, downloads
  the StarStrings release zip plus its per-area lists (`src/For_Tool_Creators/*.ini`) and readme (for its build),
  lays the picked lines over the game's text, writes `<channel>/data/Localization/english/global.ini`, adds
  `g_language = english` to user.cfg (unless it already sets a language), and keeps a global.ini you had before as
  `global.ini.lightsmith-backup`. When StarStrings is for an older build than the game, a line it changed is used only
  if the game hasn't changed that line since (against `base.json`, saved when the two last matched); text the game
  added is always there, so nothing goes blank. On page start, a new game build (from `build_manifest.id`) builds
  again by itself. Restore takes the file and the language line out and puts your own file back.
- Licence: StarStrings has no licence file, so none of its text is in the plugin; it is downloaded from its releases
  each time and credited on the page. The ore RS numbers in page data are game facts as StarStrings lists them.
- Tested: `cargo test --release -p lightsmith-page-plugins copilot` (archives built like Data.p4k with zstd, a fake
  download, a pretend game folder: install, build again, game update noticed, restore). The reader was also run once
  on the real StarStrings LIVE release (11 MB, 91,358 lines, 26 ores with RS values read). Picture:
  `SHOTS=dir cargo test --release -p lightsmith-page-plugins --test shots tacco_picture -- --ignored`.
- Unproven in our lab, as we have yet to test: reading a real Data.p4k (layout from scdatatools and our Python
  reader's fixes; an encrypted global.ini would be refused with a message), the `build_manifest.id` field names
  (`Data.Branch`, `Data.RequestedP4ChangeNum`), and whether pings really are base RS times rock count for every ore.
- Next: the owner checks it in the game. Later, if wanted: RS numbers from the install's own DataCore (needs the
  DataCore reader in Rust), reading the ping off the screen, the blueprint lookup from the install checked against
  SCMDB, and asking MrKraken for a licence and a build file in each release (owner's go first).

## Star Citizen 5.0 update (Dec 20, 2026)

Asked for by the owner (thread "Update TACCO for Star Citizen 5.0"). Builds on the mining and StarStrings branch
(PR 119). Code map: `crates/pages/plugins/MAP.md` rows for `copilot/user_cfg.rs`, `copilot/live/client.rs`,
`copilot/live/decode.rs`, `tools/sc-install/`, `tools/sc-knowledge.py`; `crates/brain/src/knowledge.rs` (fact dates).

- **What 5.0 changed** (LIVE Dec 18, 5.0.0-LIVE.13459838): Cloud Imperium now documents the local telemetry service
  (Star Citizen SDK, github.com/cig-oss/starcitizen-sdk, tag sc-5.0.4, schema `sc.game.telemetry.v1`). Every call must
  carry `authorization: Bearer <passphrase>`; without it the game answers UNAUTHENTICATED, so TACCO 0.4.1 can't read
  5.0. The passphrase is `server.game.telemetry.passphrase` in user.cfg, or set in Options, Comms, FOIP, VR & Head
  Tracking. Every field number TACCO reads is unchanged (checked against types.proto and api.proto). 5.0 adds the
  armistice flag to the player's location. The patch notes say nothing about the Game.log HUD lines.
- **Fix**: "Turn on" now also writes a passphrase TACCO makes (32 letters and digits) unless your user.cfg already
  sets one; files TACCO changed before 5.0 get one added when you press Read the game (the page says to restart the
  game once). The page has a Passphrase field for one set in the game's Options, which wins. The reader and game
  actions send it; a refused passphrase is named in plain words. Armistice comes from telemetry, Game.log is the
  fallback (and still gives comms range).
- **Terms**: the SDK and the interface come with the "Star Citizen Developer Terms" (free tools only, Star Citizen
  only, a general-purpose product needs RSI's written permission for SDK materials, developer 18+ and accepts them,
  no automating gameplay, bots or prohibited macros, telemetry must never trigger an action, telemetry stays on the
  player's device, disclosure with a support and privacy contact, independence disclaimer). We use facts from the
  docs only and copy none of the SDK's code. Which TACCO features to keep is the owner's call (card in the thread).
- **Notices** (owner, Dec 20): the plugin description now has the independence line and links the data note,
  `docs/tacco-data.md` (what TACCO reads, keeps and sends, how to delete it, support and privacy via the repo's
  Issues). Description and credits are capped at 300 characters each by `crates/core/src/plugins.rs`, so the full note is
  a doc.
- **Game Macros split** (owner, Dec 20, "split out macros"): macros, wiggle and auto-run moved to their own plugin
  `game-macros` (`src/views/gamemacros.rs`, push-to-talk mouse 4), which never reads the game. TACCO's voice commands
  no longer hear them (`command::Scope`). TACCO keeps the speed limiter and target cycling. Macros typed into TACCO are
  kept in its settings and copied to Game Macros on its first start.
- **Passphrase from the profile** (Dec 21): the game keeps the passphrase set in Options in its profile,
  `<channel>\user\client\0\Profiles\default\attributes.xml` (fact from VerseGuide Desktop's README, PolyForm
  Noncommercial; no code used). TACCO reads it there first, then user.cfg, so nothing needs pasting. The attribute's
  exact name is unproven in our lab, as we have yet to test (we match any `Attr` whose name mentions a passphrase).
- **Speech on another computer** (owner, Dec 20): a local inference box on your own network counts as a connected local
  peripheral (the game itself offers an External telemetry option), so it keeps carrying callouts.
- **In-game check** (owner, Dec 20, `lightsmith-sc-peek`, 107,000 messages: hangar, inside a ship, pilot seat,
  turret, target; EVA and outside missed): the passphrase works once it matches the game's own (Options can
  regenerate it; keep Local Services Access on Local). Every TACCO reading decoded: ship, hull, shields, power,
  warnings, gear, speed, altitude, radar altitude, climb, heading, hydrogen, quantum, decoys, noise, health, oxygen,
  temperature, armistice (flipped during flight). Sent but unused: location names and jurisdiction, seat and crew
  role, locomotion (on foot, EVA, seated), tracked contract, turret night vision, events, game state and frame
  performance (field 9), aUEC balance. No target data. The result file stays in project files (it holds the
  balance), never in the repo.
- **Facts**: StarStrings' 5.0 update (build 13468618) lists the same RS numbers as 4.10.3 for all 26 ores, and adds
  Nyx I to several ores' locations. The wiki API still served 4.10.3 data on Dec 20. Every fact now carries `date`;
  `sc-knowledge.py --merge` checks wiki rows against the install's rows. A read-only device job
  (project files tacco/sc5/sc5-read.ps1) reads the install, the logs' telemetry and HUD lines, mining records and the
  wiki rows; it waits for the owner's go in the device thread.
- Tested: `cargo test --release -p lightsmith-page-plugins copilot` (fake game server checks the passphrase header and
  the refused-passphrase message), `cargo test --release -p lightsmith-brain knowledge`, the merge on made-up rows.
- Unproven in our lab, as we have yet to test: whether a passphrase written only to user.cfg is honoured (the first
  in-game try with one was refused; it worked after copying the game's own), callouts in the app against 5.0. Not
  yet checked in the app.
- **Install read, 5.0.0** (Dec 21, project files tacco/sc5/out/): ships.jsonl regenerated with `--merge` (242
  facts; crew, cargo, speeds and fuel from the game files, shields, hull, size and guns still the wiki's 4.10.3 and
  each fact says so; 18 ships new in the files, liveries folded into their base name). The game files confirm all 26
  ship-mining RS values; 5.0 adds 14 surface deposits with their own RS (1,600 to 2,142), shipped as knowledge facts
  only and kept out of the RS decoder until seen in play (two of one collide with ship rocks, 2 x 1,600 = 3,200).
  Game.log HUD lines in 5.0 end with ": " and still match.
- Next: GPS from the game files (owner's pick, Dec 21), using the knowledge thread's install probe
  (project files tacco/sc-install/probe-5.0.json). The owner checks TACCO and Game Macros in the app.

## Second-screen dashboard (Dec 22, 2026)

Owner's ask (Dec 21): TACCO shown on a second device such as the Legion Go, picked from the meshed devices when the
gaming computer has no second monitor. Ideas from Spooner Systems (all rights reserved: ideas only, no code, design
or data).

- Code: `crates/pages/plugins/src/views/copilot/dash.rs` (code map: crates/pages/plugins/MAP.md). The live loop updates a `Board`
  (`live::Run.board`), so the page moves while TACCO's page isn't drawn.
- One setting, "Dashboard screen" (settings key `dashboard_screen`): Off (default), This computer's second monitor
  (Edge `--app` window placed on the non-primary monitor, Windows only), each Tailscale device (from
  `tailscale status --json`), or Any device on my home network.
- Safety: listens on port 7841 (next nine if busy); refuses anything but loopback, the picked device's Tailscale
  address, or (home choice) private and Tailscale addresses. Other computers type a 6-digit code once (5 wrong codes
  pause pairing for a minute) and keep a random token cookie. Buttons send only the `command::ACTIONS` list through
  `TriggerGameAction`, only on a tap; a reading never sends one.
- Tested: 5 unit tests (access rules, board JSON, server routes and allowed actions, pairing pause, Tailscale parse);
  Windows cross-compile. Not yet checked in the app, on a second monitor or on a Legion Go.
- Next: owner tries it on the Legion Go; then plain HTTPS or a Mesh route if wanted (today plain HTTP, encrypted only
  over Tailscale).

## Possible follow-ups

- Events (downed), per-face shields once a ship with several faces is recorded, more ship names in page data.

## What failed along the way

- The first callout rule used priority 10; the engine caps priorities at 9.

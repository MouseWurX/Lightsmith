# GUPPI and Gaming mode

Code map: `brain/src/engine/MAP.md`. Handoff: `docs/handoffs/guppi-gaming.md`.

The owner's spec (Dec 6 2026), and where each part stands. Everything here is off by default until it has been tried
on real hardware; each part names its switch.

1. GUPPI (the conductor) sets every speed dial itself: chat size up to Qwen 4's native 1M (YaRN up to 4M), chat
   memory levels, expert cache, reading step, lock in RAM with live unlock. A hand-set value must never silently lock
   GUPPI out, and Turbo must never silently override the user's pick.
2. Gaming mode switches on by itself when a game launches, even mid-job: pause the reply, park the job, free the card
   and RAM, and resume 10 seconds after the game closes.
3. Game plugins (for example Star Citizen) get a setting that keeps a small brain running during play, overriding One
   brain. GUPPI places that small brain on each PC (CPU, locked RAM, or a slice of the card) based on what the game
   leaves free.

## 1. Speed dials: `guppiDials` (Settings, Performance, "Automatic speed settings")

Code: `brain/src/engine/guppi.rs`, used by `engine/args.rs` `build_args`. Tests: `brain/tests/guppi_args.rs` and the
module's own.

| Dial | With the switch on |
|---|---|
| Context size | Kept when set by hand (per-model size, else `llamacpp.ctx`), with a note. Otherwise GUPPI picks the largest size the model was made for (stretched with YaRN under Long memory) whose KV cache fits a quarter of RAM plus VRAM. The memory ladder still shrinks it live. |
| Batch size (reading step) | Set by hand: kept, and the Conductor still runs the other dials (it used to switch off without a word). A note says so. |
| KV cache type (chat memory level) | Fast mode keeps a type picked by hand for a model, with a note. GUPPI never picks a lossy type himself; that stays behind Fast mode. |
| Expert cache | As before: the Conductor's `--moe-cache-mib` for MoE models bigger than the card. |
| MTP (the model's own guesser) | On with the Conductor whatever this switch says (it used to be dropped whenever the Conductor ran). Off only for the CPU, "MTP for everyday models" off, an engine too old, a draft set by hand, or Qwen 4 until Lamplight runs its head (it crashes today), and then a note says which. |
| Lock in RAM | Unchanged (the owner's "Lock model memory" switch) until Lamplight can unlock live. See below. |

Always on (it only adds menu sizes): Qwen 4 offers its native 1M, and with Long memory 2M and 4M through YaRN
(`extras::stretch_plan`, `place::STRETCH_CHOICES`).

Notes reach the engine's note list (`Engine::take_notes`). Showing them in the chat is the same work as the other
engine notes (not wired yet).

### Lamplight request: live unlock

Locking a model in RAM (`--mlock`) is only safe beside games if it can be let go without a restart. Lightsmith needs
a `POST /context` key from Lamplight, for example `{ "mlock": false }` to `munlock` the weights and `{ "mlock": true }`
to lock them again, reported back in the answer. Once Lamplight has it, the memory ladder gets an "unlock" rung first
and GUPPI may lock on his own. Not worked around here (AGENTS.md, Lamplight boundary).

## 2. Gaming mode on its own: `gamingAuto` (Settings, Performance, "Gaming mode when a game starts")

Code: `brain/src/gaming.rs`; the desk's hold in `agent/live.rs` (`park_for_game`, `release_game_hold`, `game_over`).
Started with the chat desk (`Brain::desk`). Changes are logged to `<data>/conductor/gaming.jsonl`.

- Every 3 s while on, the running programs are listed (Windows: ToolHelp and QueryFullProcessImageName; Linux:
  /proc, with Proton's .exe; Mac: ps) and checked against game plugins' `games` and the game stores' install folders
  (Steam, Epic, GOG, Xbox, RSI, Riot, EA, Ubisoft), leaving out launchers, crash reporters and installers.
- A game seen: the running job is paused (it carries on from its last finished step), new jobs wait, and the engine
  stops. A note goes to the chat.
- The game gone 10 s: the paused jobs go back in line and the next one loads its model again.

## 3. Small model while playing: `keepModelWhilePlaying` (Plugins page, on a game plugin)

A plugin names its game in `plugin.json`: `"games": ["StarCitizen.exe"]` (core/src/plugins.rs). The Plugins page
shows "Keep a small model running while you play" on such a plugin; it saves the plugin's id in the list.

45 s after the game starts (it has loaded and taken its memory), GUPPI reads free VRAM (nvidia-smi) and free RAM, and
places the Gaming role's model (Settings, Model roles; kept even with Single model on) with a 32K context:

| Where | When |
|---|---|
| Wholly on the GPU | Free VRAM covers it plus 1.5 GB for the game, and "GPU use while gaming" isn't Never |
| CPU, locked in RAM | Free RAM leaves at least 4 GB (and an eighth of RAM) after it, where locking works |
| CPU | Free RAM leaves at least 2 GB after it |
| Nowhere | Chats wait for the game to close, and a note says why |

Chats then run on it; the paused job still waits for the game to close.

## Not checked yet

Unproven in our lab, as we have yet to test: none of this has run on npc, the laptop or the Legion Go. Needs a person
in the real app: the speed notes, the context sizes GUPPI picks on a 16 GB card, game detection with real launchers
(Star Citizen, Steam, Proton on Linux), the pause and carry-on, and the small model's speed beside a game.

# Handoff: the 14 missing chat tools

Fourteen tools were offered to the model but stopped the turn with "not ported yet". They now run in the Rust brain,
ported from Bob 4ac3ae6. (`watch_page` belongs to the Routines and n8n work, not here.)

## Where it is in the code map

[crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md) and [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md):

| Tool | File |
|---|---|
| make_password | agent/passwords.rs, data/passphrase-words.txt; the box in crates/pages/chat (`Conversation::secrets`, view.rs `secret`) |
| call_api | agent/api_call.rs; live.rs `call_api` |
| check_spelling | agent/spell.rs; more_tools.rs `getWordList`; Settings, Tools, Spelling word list |
| meeting_notes | agent/meeting.rs, agent/voices.rs |
| read_picture_text | agent/picture_text.rs, engine/reader.rs |
| code_map, git_look | agent/code_look.rs |
| pass_note, take_note | run_tools.rs `note_args` |
| tool_record | agent/tool_record.rs; live.rs `keep_record` |
| forget_topic | agent/forget_topic.rs, housekeeping.rs |
| make_diagram | agent/diagram.rs, shell/save.rs |
| run_in_sandbox | agent/sandbox_tool.rs |
| save_reference | refs.rs `save_reference`, `update` |

agent/brain_door.rs is how a tool reaches topics, speech recognition and the picture reader (`Desk::set_door`).

## Differences from Bob, on purpose

- Plain wording (house.rs `TOOLS`), and places named as Lightsmith's Settings names them.
- forget_topic asks with an ordinary card, so Skip approvals skips it. The old chats still go to the Recycle Bin.
- call_api has no short time limit; Stop ends it. Requests that send something always show a card, with "Allow all" for
  the job. It names itself Lightsmith.
- The picture reader's refusals (no reader, no memory, Gaming mode) come back as errors, and a read has no whole-request
  limit; /health is asked before the reader is called lost.
- Spelling no longer calls removed code "two spaces between words".

## Switches

Password generator, Spelling and grammar, Meeting notes and Text in images are on by default (agent/self_help.rs
`ON_HERE`, docs/default-on.md); a saved off stays off. Bob saves every More tools switch together, so a home moved over
from Bob where any of them was ever changed holds a saved off for these too. Without their downloads (the word list, FFmpeg
and a speech model, GLM-OCR) spelling checks grammar only, and the other two say what is missing. Call web APIs sends
data out, so it stays off. The tool call log is on.

## Tests

Recorded against Bob 4ac3ae6: code-tools, code-map, forget-topic, forget-topic-no, call-api, call-api-no, small-tools.
Unit tests with fakes in each new file. The table checks and the speaker guess were also compared with Bob's own code on
3,000 made-up tables, 4,000 made-up reader texts and 25 made-up recordings: no differences.

## Not done, and why

- **Not yet checked in the app**, any of them. Real GLM-OCR, whisper.cpp and git runs are untested; fakes only.
- The chat window doesn't draw Mermaid diagrams or charts yet, so make_diagram saves the file and says so.
- The reader's process doesn't run at below-normal priority as Bob's does; it uses half the threads.

## Next step

In the app: ask for a password (box, Copy, Dismiss), download the word list in Settings and check a text, read a table
from a photo with GLM-OCR, and turn a short recording into notes.

# Chat heads and cloud keys

Group 9B of the Dec 22 gap list. Branch `claude/project-thread-y31y9h`, built on `claude/project-thread-ci3mx9` (rented
GPUs), whose spend list it shares. It goes to main through the parity stack.

## Places in the code map

- `crates/brain/src/chat_heads.rs`; `crates/brain/src/agent/anthropic.rs`, `responses.rs`, `remote.rs`, `live.rs` (`head_send`,
  `ask_head`), `flow.rs`; `crates/brain/src/rent.rs` (the spend list).
- `crates/ui/src/panels.rs` `Heads` (Settings, Models, Chat heads); `crates/pages/chat` (heads above the chat list).
- Tests: `crates/brain/tests/chat_heads.rs` (stand-in services only), `crates/pages/chat/tests/fake_brain.rs`, `crates/ui/src/panels.rs`.

## How it works

1. Settings, Models, Chat heads: paste a key or choose a file that holds it. The privacy card shows once, then the head is on.
2. Each head has its own chat (`head-claude`, `head-openai`, `head-carbon`, `head-neon`, `head-hydrogen`). Its turns use
   the app's tools and memory, load no model on this computer and don't wait for Gaming mode.
3. Claude is asked through its Messages API, with its prompt cache; OpenAI through the Responses API, because its
   current models refuse function tools in Chat Completions while they think; Gemini through its OpenAI-style address.
4. Before each request the month's spending is read, the most it could cost is written down as held, and the reply's
   length is cut to what is left. The real cost replaces it when the reply ends. A list that can't be read stops every
   request. A reply that breaks off is counted by estimate.
5. Any chat may ask one head a question (`ask_head`). The question and answer are also kept in that head's chat. Guest
   chats and chats that hold e-mail can't.
6. A head never falls back to the model on this computer, or the other way round: a failure is said plainly.

## Differences from Bob, on purpose

- No cubes or avatars: heads are rows above the chat list, and a chat with a job says Working. Your own newest chats
  were heads in Bob; here they are the chat list itself, with the same Working mark.
- Bob's own chats showed a refusal in the "cat moment" at a chat's 7th, 27th and 47th message. It had come along in
  the port and stopped those messages in Lightsmith; it is gone.
- Keys show only as saved or not.

## Facts checked on the web, 22 Dec 2026

List prices per million tokens (in, cached, out) are in `chat_heads.rs` `price`; change them there when they change.
OpenAI: developers.openai.com/api/docs/pricing. Gemini: morphllm.com/gemini-api-pricing (not Google's own page, so
check it against Google's). Claude Opus 5.6 needs 30-day data retention at Anthropic.

## Where it stands

- Not yet checked in the app, and never run against a real service: unproven in our lab, as we have yet to test.
- The start of a head's prompt stays the same between requests so the services' caches can work. Real cache use is not measured.

## Next step

A person adds one key with a small limit (such as $1), sends two messages with a tool in one, and compares the amount
in Settings with the company's usage page.

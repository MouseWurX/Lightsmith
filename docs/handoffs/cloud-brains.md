# Handoff: cloud brains

Item 2 of the Dec 7 handoff from Bob: let Lightsmith use cloud models as the chat brain (DeepSeek, Qwen 4 Max,
Flash-Next, Hy4, Gemini Neon, Hydrogen and Carbon, MiniMax and others). Bob had only "cloud helpers" (one job handed to
a paid service as a sub-agent, `app/src/cloud.js`), so a cloud chat brain is new; Bob was read only.

## Where it stands

- Done in code, off by default. Brain tests and the Models page tests pass on Linux.
- Not yet checked in the app. No request has gone to any real service from our lab: every service's reply shape,
  thinking switch and tool calls are unproven in our lab, as we have yet to test (it needs the owner's keys).
- Next step: the owner adds one key (Settings, Keys), turns on Cloud brains, picks a brain in Models, Cloud, and
  chats, with a tool call (a web search) and Effort at Medium (one thinking step, then doing steps).

## How it works

- Setting `cloudBrains` (Settings, Models, "Cloud brains"), off by default. Turning it on shows a privacy card
  (`cloud_brains::privacy_card`, through `settings_write::privacy_gate`).
- Models, Cloud tab lists each brain with where the chat goes, Open model (licence; can also run privately) or Cloud
  only, and whether its key is there. "Use for chat" makes it the main brain (`models.bob = "cloud:<service>/<model>"`).
- The chat turn builds the same body as for Lamplight (`agent/request.rs`), then `agent/remote.rs` fits it to the
  service and streams the reply. Nothing loads in Lamplight. The first request of each turn shows "X is a cloud
  brain: this chat ... is sent to ...".
- Thinking: never at a service's maximum. Doing steps ask for none (Gemini and MiniMax: low, the lowest they take);
  planning and reviewing ask for low or medium. Qwen 4 Max also goes through the Qwen 4 rule in `request.rs` (its id
  names Qwen 4).
- No data out beyond the chat request: no app name, referrer or usage headers. Keys go to curl on its standard input,
  are never on a command line, never in an error (`remote::scrub`) and never in a Debug print.
- Failures (no key, switch off, a service error) end the turn with plain words, not "not ported".

## The brains (checked Dec 6-7 2026)

| Brain | Service, address | Open weights | Source |
|---|---|---|---|
| DeepSeek V4.1 Flash (`deepseek-flash`) | DeepSeek, api.deepseek.com (China) | Yes, MIT (Bob's Dec 6 research note) | api-docs.deepseek.com |
| DeepSeek V4 Pro (`deepseek-v4-pro`) | DeepSeek | Not checked | api-docs.deepseek.com |
| Qwen 4 Max (`qwen4-max`) | Alibaba Cloud Model Studio, dashscope-intl (Singapore) | No, cloud only | docs.modelstudio.console.alibabacloud.com/en/model-studio/qwen4-max-preview |
| Qwen 3.8 Flash (`qwen3.8-flash`, built on Flash-Next) | Alibaba Cloud Model Studio | Yes, Qwen Community 1.0 | huggingface.co/Qwen/Qwen3.8-Flash-Next; help.aliyun.com/en/model-studio/qwen3-8-flash |
| Gemini 4 Neon, Hydrogen, Carbon (`gemini-4-*`) | Google, generativelanguage.googleapis.com (OpenAI mode) | No, cloud only | aistudio.google.com/docs/models (Argon is retired Dec 15 2026, so it is left out) |
| MiniMax M3.1 Flash (`MiniMax-M3.1-Flash`) | MiniMax, api.minimax.io | Yes, MiniMax Community (may not allow commercial use) | platform.minimax.io/docs/api-reference/text-openai-api |
| MiniMax M4 (`MiniMax-M4`) | MiniMax | Not checked | same |
| Tencent Hy4 preview (`tencent/hy4-preview`) | OpenRouter (US), which passes it on to Tencent Cloud or SiliconFlow | Yes, Apache 2.0 (Bob's Dec 6 research note) | openrouter.ai/tencent/hy4-preview |

Notes: "MiniMax H4" doesn't exist (Bob's Dec 6 research); M3.1 Flash and M4 are MiniMax's current ones. Tencent's
own international chat address could not be confirmed, so Hy4 goes through OpenRouter. OpenCode's free DeepSeek works
only inside OpenCode and is not used. The model ids change; each row in `cloud_brains::BRAINS` has a `checked` date.

## Open questions and risks (unproven in our lab, as we have yet to test)

- Gemini 4 in OpenAI mode: whether `reasoning_effort: "none"` is accepted; Lightsmith sends "low" for doing steps.
- DeepSeek in thinking mode with tool calls may expect the earlier `reasoning_content` sent back within the turn;
  Lightsmith doesn't keep it yet. If DeepSeek refuses a second step, that is the cause.
- MiniMax M3.1 Flash and M4 always think; "low" is the least they do.
- The chat memory size still comes from the local engine (the meter and trimming); cloud brains have far more room.
- `outside.rs` `send_web` now passes curl `-N`, so a streamed reply comes as it is written; the backup web searches
  use the same call and are unchanged otherwise.

## Shared with the serverless thread

The RunPod serverless work (branch `claude/project-thread-bu3k2u`) reuses `agent/remote.rs` with `Style::Lamplight`
(the body as built, only the Bearer key added). Its endpoints are meant to come in through `cloud_brains::remote`
(the comment there marks the spot).

## Code map locations

- `crates/brain/src/MAP.md`, section "Cloud brains"
- `crates/brain/src/agent/MAP.md`, row "A cloud brain's reply"
- `crates/pages/models/MAP.md`, the Cloud tab
- Tests: `crates/brain/src/cloud_brains.rs`, `crates/brain/src/agent/remote.rs`, `crates/brain/src/settings_write.rs` (privacy card),
  `crates/pages/models/src/tests.rs`, `crates/brain/tests/cases.json` (`/api/settings` `/cloudBrains` is Lightsmith's own)
- Picture: `cargo run --release -p lightsmith-page-models --features shot --bin models-shot -- OUT_DIR` writes
  `models-cloud.png`

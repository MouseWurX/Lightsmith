# tools/prompt-check: code map

| File | What it does |
|---|---|
| `render_check.py` | Renders a list of saved /v1/chat/completions bodies through a chat template (jinja2) and prints, per request, how many characters are the same as the request before it and how many the engine reads again. |

Make the request lists with `STEADY_SAVE=<folder> cargo test --release -p lightsmith-brain --test live steady_prompt`
(one file per brain family, steady prompt off and on). Templates: Lamplight's `models/templates/` (for example
`Qwen4-35B-A3B.jinja`) or `brain/src/engine/qwen4-steady.jinja`. Handoff: [docs/handoffs/prompt-speed.md](../../docs/handoffs/prompt-speed.md).

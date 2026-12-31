# Qwen 4 with and without its earlier reasoning (Models handoff 202)

Each reply the chat loop gets keeps its reasoning (`reasoning_content`) for the rest of its job, and a Qwen 4 request
sends it back with the replies written since the person's last message (`crates/brain/src/agent/request.rs`
`thinking_kept`, `think_back`). Without it, Qwen 4's template writes an empty think block for every earlier reply, and
Unsloth reports that the model copies them: it skipped thinking on 42% of turns with old reasoning removed, against 16%
with it kept. Unproven in our lab, as we have yet to test.

What goes back:

- Qwen 4 on this computer's engine only. A cloud Qwen 4 and every other model get none.
- Only the current job (the replies after the person's last message). Earlier jobs go without, and a saved chat doesn't
  keep reasoning at all (`chats::drop_thinking`).
- At most one character for each token of chat memory loaded (about a quarter of it), 32,000 characters when that isn't
  known. The newest replies keep theirs first.
- `llamacpp.thinkBack: false` in the config sends none. It exists for this comparison.

## The comparison

Six multi-step jobs at High effort, in `crates/brain/examples/think-back/cases.jsonl`: sums over several calculator
steps, two pages to read and compare, dates in steps, two facts to look up, and two jobs asked in one chat so an earlier
job is there. Each has a check.

Start Lamplight's `llama-server` with the Qwen 4 model and `--jinja`, then run both arms:

    cargo run --release --locked -p lightsmith-brain --example lookup_trial -- http://127.0.0.1:8080 \
      crates/brain/examples/think-back/cases.jsonl on.jsonl --model qwen4-35b-a3b --effort high --saving off \
      --settings crates/brain/examples/think-back/on.json
    cargo run --release --locked -p lightsmith-brain --example lookup_trial -- http://127.0.0.1:8080 \
      crates/brain/examples/think-back/cases.jsonl off.jsonl --model qwen4-35b-a3b --effort high --saving off \
      --settings crates/brain/examples/think-back/off.json

Compare, arm against arm:

| Measure | Where in the results |
|---|---|
| Replies that wrote no reasoning | each turn's `thoughtless`, out of its `requests` |
| Tokens written | each case's `tokens` |
| Jobs passed | each case's `right` |
| Time | each turn's `seconds` (the kept reasoning should also let the engine reuse more of the prompt it already read) |

Replies are sampled, so runs differ. Six jobs is a small set: run each arm three times (results files on1, on2, ...), or add cases, before reading much into a gap of one job.

On npc this goes through the job queue, and only after the owner's go (the queue was paused on Dec 29).

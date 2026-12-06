# Bob's 4 December bugs: where each stands in Lightsmith

The owner's list from 4 December (handoff `lightsmith-2026-12-06`, section 4, item 1). Lightsmith must not carry these
over. Today the chat's agent loop is still Bob's Node brain (the kit builds it from Bob's `bob_ref`, see
`.github/workflows/kit.yml`); Lightsmith's own code is the window, the pages and the Rust brain groups that are switched
on. So each bug is either in Lightsmith's own code (fixed here) or in the Node brain. The owner's pick (6 Dec): brain-side fixes go in the Rust brain only, not in the Bob brain the
kit ships.

| Bug | Where it lives in Lightsmith | Status |
|---|---|---|
| Approval stop buttons stay red; the chat fills with them | Chat page (`pages/chat`) | Fixed here: a card still open when its job ends is closed ("Closed: the job ended"), and an answered card shrinks to one line. Test: `a_card_left_open_when_its_job_ends_is_closed`. |
| The report bubble doesn't get bigger when clicked | Chat page | Not present: the reasoning panel opens to its full height on click (`Act::Toggle`). Needs a person to confirm in the app. |
| The right pane still exists | App layout (`app/src/main.rs`, `pages/chat/src/view.rs`) | Not present: the window is the left rail, the chat list and the chat. Needs a person to confirm. |
| The status bar says the whole model is on the card when it isn't | App | Not present: Lightsmith has no such status bar. When one is added, it must read the engine's real offload (layers and experts on the card), not the model's size. |
| Much of the thinking shows outside the chat box | Node brain's token stream; chat page | To check in the app. The Rust brain drops `reasoning_content` (`brain/src/agent/stream.rs`); the page puts every token of a turn in its panel while "Show reasoning" is on. |
| With autonomy on, it still asks for nearly everything | Node brain (cards); Rust brain `brain/src/agent/live.rs` | Fixed in the Rust brain (the owner's pick, 6 Dec: Rust brain only): "Skip approvals" (`hands.free`) no longer needs Hands on, and while it is on no card is shown, even after outside text. A tool's own check still refuses what it must; the kill switch (`hands.held`) turns it off. Bob's brain in the kit keeps the bug until the Rust brain takes over. |
| Needless brain swaps in one-brain mode | Node brain; Rust brain `brain/src/agent/flow.rs`, `live.rs` | Fixed in the Rust brain (the owner's pick, 6 Dec: Rust brain only). The Rust brain used to refuse One brain; it now runs it. With One brain on, the main brain does every step at every Effort and is never loaded again only to change its chat memory size: a step asks for a size only when the brain isn't held yet (the chat brain's size), and the wake after a job keeps a held brain as it is. Test: `one_brain_loads_the_brain_once` (Medium, Low, Medium: one load, every request on the same size; with One brain off the same turns still load twice, Bob's way). Unproven on a real brain in our lab, as we have yet to test. Bob's brain in the kit keeps the bug until the Rust brain takes over. |
| Chat memory stops with "more than this brain can hold" | Node brain; settings | Bob #449. Decided: one Size setting next to the chat meter, default the biggest that fits, drop the oldest messages instead of stopping. |
| Qwen 4: "couldn't find mkdir" | Node brain (tools) | Bob #449: Windows built-ins need cmd.exe; parse Qwen 4's XML tool calls. Rust brain: same, in `run_tools.rs` and the tool-call parser. |
| "Add a brain from a file" picker is broken | Node brain or window | Being reproduced in Bob. |

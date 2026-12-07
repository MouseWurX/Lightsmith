# pages/lab: code map

The Lab page (egui). Each tool is one sub-item of the page; every brain call goes through `kit::Net`. Changes to the Lab
need the owner's review (AGENTS.md).

| File | What it holds |
|---|---|
| `src/lib.rs` | The Lab page: the sub-item list, opening tools, delivering replies |
| `src/kit.rs` | The tool contract (`Tool`), `Net` (calls to the brain), shared drawing pieces |
| `src/tools/overview.rs` | My Lab: what this Lab has made and measured, the jobs with Stop and Use, the step run records, and links to every tool. |
| `src/tools/queue.rs` | Job queue: benchmarks, quantization ladders and activation scans lined up to run one after another, with pause, reorder, remove and clear. |
| `src/tools/build.rs` | Model builder: Bob's "Make a brain" tab, with its goal recipes and estimate table, templates, the Compare table and saving results. |
| `src/tools/fullsize.rs` | Full-size import: Bob's "Bring in a full-size brain" box. |
| `src/tools/datasets.rs` | Datasets: the lesson-set parts of Bob's Make a brain, step 2. |
| `src/tools/filter.rs` | Dataset filter: scores every example of a dataset with the filter's checks and shows passed, failed and not-scored counts; a review queue to mark examples right or wrong by hand; and the guards: the never-train mark on a dataset, and examples that match a held-out test job. |
| `src/tools/finetune.rs` | Fine-tuning: Bob's Playground page "Teach it". |
| `src/tools/best.rs` | Best-of-N answers: rejection-sampling fine-tune and DPO with an LLM judge. |
| `src/tools/forge.rs` | Forge: every method of making a new model as a card with its best practice; the methods that run here for free; the Forge's past runs and the models it brought home; the New Forge run form that writes a plan; and starting a saved plan on a rented GPU, which always needs a press on its purchase card. |
| `src/tools/senses.rs` | Multimodal projectors: find a vision or audio projector that fits a model, attach and try it here for free, align it on a rented GPU, and measure before and after. |
| `src/tools/console.rs` | Forge console: one window, two sides, and three panels to put on either side: Server, Chat and Set up. |
| `src/tools/protocol.rs` | Training protocol: the order every Forge run follows, and its free steps here: clean a dataset into a new version, make preference pairs, and sweep a running model's live expert settings per target. |
| `src/tools/steps.rs` | Steps and pipelines: every Lab method as a step grouped by protocol stage, free steps run from their card, saved pipelines with their progress and scores, and the run records with a side-by-side comparison. |
| `src/tools/evals.rs` | Benchmarks: Bob's Challenges page with its Professional parts. |
| `src/tools/judge.rs` | Pairwise evaluation: Bob's Lab items 101 to 112. |
| `src/tools/ladder.rs` | Quantization ladder: Bob's Playground "Smaller" page. |
| `src/tools/context.rs` | Context length: Bob's Playground "Longer" page. |
| `src/tools/turbo.rs` | Speculative decoding: Bob's Playground "Faster" page. |
| `src/tools/peek.rs` | MoE router tracing. |
| `src/tools/watch.rs` | Activation monitor. |
| `src/tools/usage.rs` | Router statistics: expert activation counts. |
| `src/tools/learn.rs` | Experiments: three guided experiments on the model Bob has loaded right now: tokenization, next-token probabilities, and sampling temperature with min_p and top_p. |
| `src/tools/lessons.rs` | Lessons: a short course from tokens to pruning and healing a model. |
| `src/tools/diffusion.rs` | Diffusion language models: pick a diffusion model, prompt it, and watch the whole answer fill in over its denoising steps. |
| `src/tools/guard.rs` | Red-teaming sandbox: chat with the loaded model under a system prompt you can see and edit, with a turn counter, and save a slip as a training example into your own "Guard rails practice" dataset. |

Tests: `tests/` against a fake brain (`tests/support/mod.rs`); `tests/filter.rs` covers Dataset filter.

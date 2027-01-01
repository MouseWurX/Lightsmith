# crates/brain/tests: map

The brain's integration tests. Most compare Lightsmith with Bob's Node brain on the same input (parity); the rest run
against fakes on this computer, never the internet or the real machine.

| File | What it checks |
|---|---|
| `parity.rs` | Every API answer equals Bob's Node brain on the same home folder (`homes/`, `golden/`). The `hands-clicks` home covers the Hands page's clicks (settings, recipes, Stop, Undo, connected apps), downloads and More tools. |
| `prompts.rs` | Every request the agent sends to the model server, rebuilt from a recorded chat, byte for byte (`prompts/cases.json`, `golden/prompts/`). Also the chat memory tests: `a_chat_bigger_than_its_memory_leaves_old_exchanges_out_in_one_chunk`, `a_turn_too_big_for_its_memory_sets_old_results_aside`. Recorded tool results and saved chats get Lightsmith's wording (agent/house.rs) before replay. |
| `live.rs` | The live chat loop (`agent::live`) against the same recordings: requests, events, saved chats, the older file, Undo records. Deliberate differences from Node: `deliberate` (thinking on Max), `CHUNK_TRIM` (chat trimmed in chunks). |
| `checks.rs` | The loop's guards against Node's own answers (`golden/checks.json`). |
| `mesh_jobs.rs` | Whole jobs between two brains in one test, and with a scripted device: the reply, cards, files, Stop, a line that drops, a device that never starts or goes quiet, and what is refused. |
| `engine_args.rs`, `engine_life.rs`, `engine_installs.rs` | The engine's command line, its start, wait and stop with a fake server, and installs against a fake GitHub (`engine/`). |
| `mtp_args.rs` | MTP on the command line: Qwen 4's head is asked only of Lamplight 49 and later; older ones crash on it (`extras::QWEN4_MTP_FROM_BUILD`). Also what is passed to Lamplight 60, which plans the rest itself. |
| `memory_ladder_live.rs` | The memory ladder against a real llama-server; skipped unless `LIGHTSMITH_TEST_SERVER` and `LIGHTSMITH_TEST_BRAIN` are set. |
| `model_safety.rs` | Blocked uploaders and unsafe chat templates refused before the engine starts. |
| `downloads.rs` | The model shop's downloads against a fake Hugging Face. |
| `lab_provenance.rs` | Model provenance: a community quantization's GGUF keys, the safety check, and a Hugging Face look-up through a fake Fetch (no key sent, blocked uploaders never asked, unknown cards stay unknown). |
| `lab_gguf.rs` | The Lab's GGUF reader against Bob's (`lab/`). |
| `lab_run.rs` | The Lab's jobs with fake engines (its own program copied in as each one). Fit a big model: `a_big_model_is_fitted_healed_and_its_adapter_used_in_chat`, `a_stopped_fit_resumes_at_the_step_it_was_on`. Heal and WickTrim: `heal_and_wicktrim_wait_for_their_recipes`, `a_heal_after_a_cut_and_a_wicktrim_job`, `a_heal_stopped_and_one_that_fails`, with the fake recipe program `lab-recipe`. Quality dials: `quality_dials_fill_drift_jobs_sweep`, `quality_dials_cut_and_checks` (the drift text is put in place, never fetched). Write, build and teach: `a_lesson_set_written_by_a_teacher`, `lessons_from_my_mistakes`, `lessons_built_from_my_files`, `a_brain_taught_here`, `teach_plans_and_the_trainer_pack`, with the fake trainer (`python`, `llama-export-lora`) and a fake Hugging Face hub. |
| `lab_maps.rs` | Before and after maps on small made-up GGUF files: uneven cuts with and without a keep list, padded layers, layers without experts, files in parts, lists that do not belong, the pictures and the routes. Ignored: `sample_pictures`, `full_size_time` |
| `lab_council.rs` | Teach with parents from Start to the pairs, against a stand-in web (`World`): nothing real is asked or rented; limits, flags, a child that stops answering, Stop |
| `lab_rent.rs` | Rented jobs from Check to the deleted GPU, against stand-ins for RunPod, Hugging Face and the GPU (`World`): nothing real is rented; limits, a lost answer, a restart, a broken download, a delete that fails, no key in any file |
| `painter_args.rs`, `voice_args.rs` | Picture and voice programs and requests against Bob's (`painter/`, `voice/`). |
| `chat_heads.rs` | Claude, OpenAI and Gemini heads against stand-in services (`Cloud`): each request's shape, tools, the cost written down, limits, a list that can't be read, ask_head, keys, key files, the privacy card, heads for own chats. Nothing paid is called. |
| `rentals.rs` | Jobs on rented GPUs from the message to the last bill, against stand-in services (`Cloud`): the card, limits, machines started, shared, stopped, left running, a lost create answer, Stop, falling back here, no key on the disk. |
| `routines.rs` | Routines where parity can't compare (random ids, bringing one in). |
| `n8n_import.rs`, `n8n/record.mjs` | The n8n import against Bob's answers on 107 made-up workflows (`golden/n8n-import.json`, made by the recorder), the cases where Lightsmith differs on purpose, and tangled or huge files. |
| `no_data_out.rs` | Every program the brain starts gets the no-data-out switches. With `--ignored`: network recording, real npm, Hugging Face and Gradio pointed at a recorder must try nothing. |

Folders: `golden/` (Node's answers and recordings), `homes/` (test home folders), `prompts/` (the recorder and its
cases; a case can seed `pictures` from base64, give brains a picture reader with `vision`, and attach shelf pictures to
a turn with `refs`; `fake-sd.mjs` and `fake-sfx.mjs` stand in for sd-cli and the sound helper, and the recorder serves a stand-in
ACE-Step API, for the make-image, make-video, make-sound and make-music cases; live.rs `FakeMaker` and `fake_ace` play
the same), `support/` (shared helpers), and one folder of inputs per area (`engine/`, `lab/`, `painter/`, `voice/`).

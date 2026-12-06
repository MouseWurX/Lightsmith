# vision: code map

Lightsmith's eyes (`lightsmith-vision`): Cactus Compute's Mirage vision model, run on the CPU in a small helper
program. One pass over a picture gives a scene description, objects with boxes and masks, the text in it, relations
between objects and answers to small questions. Off by default: nothing here runs or downloads until a caller asks.

| What | Where |
|---|---|
| Crate overview, credits (Mirage and the Cactus engine, Apache-2.0) | src/lib.rs |
| A picture: packed RGB, from RGBA or BGRA screen grabs, box-average shrink | src/frame.rs `Frame` |
| What to ask for in one pass (sections, fields, conf, mask format, form, language, keywords) | src/options.rs `Options` |
| The model behind one interface, and the stand-in tests use | src/engine.rs `Engine`, `StandIn` |
| Cactus's engine library opened at run time (helper process only) | src/cactus.rs `Cactus` |
| The helper's pipe: one JSON line per request, raw RGB after `describe` | src/protocol.rs |
| The helper's serve loop | src/server.rs `serve` |
| The brain's side: start the helper, look, set threads, restart once if it dies, stop on drop | src/client.rs `Helper`, `HelperSpec`, `Seen` |
| Reading a record: description, text regions with boxes, text as lines | src/look.rs |
| CPU threads, with a small share while a game runs | src/threads.rs `threads_for` |
| Keeping the helper to N cores at lower priority (the engine ignores its own thread setting on Windows) | src/cpu.rs `limit`, `mask` |
| Pinned downloads (engine wheel from the release manifest, Mirage weights), sha256-checked, written whole | src/fetch.rs `install`, `installed`, `PINNED`, `platform_tag` |
| One member out of a wheel (stored or deflated) | src/zip.rs `member` |
| The helper program: `serve`, `install DIR`, `look PICTURE.png --dir DIR` (timing and the record) | src/bin/lightsmith-vision.rs |
| End-to-end tests: start, look, threads, engine error, kill and restart, stop on drop, load failure | tests/helper.rs |

Not here yet (see [docs/handoffs/mirage-vision.md](../docs/handoffs/mirage-vision.md)): screen capture, the brain
route and chat tool, the setting that turns vision on, TACCO's HUD reader, GUPPI setting the thread count in Gaming
mode.

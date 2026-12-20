# Digest into knowledge (Lightwell)

How to turn a folder of files into facts Lightwell can look up, from the app or from another program (an agent
working while nobody is at the keyboard). It runs on this computer only; nothing is sent anywhere.

What happens to each passage inside (quality checks, the fidelity gate, scope): [knowledge-pipeline.md](knowledge-pipeline.md).

## In the app

Library, section "Digest into knowledge":

1. **Folder:** the full path of a folder of PDF, EPUB, text, Markdown or HTML files.
2. **Pack name:** blank uses the folder's name. The same name again resumes that pack.
3. **Read with:** the brain that reads. Your main brain is first. In the first trial the 35B found about twice the
   facts of a 4B, with far fewer mistakes, so use the biggest brain the card holds.
4. **Start digesting.** The pack's line shows "passage N of M". **Stop** stops after the passages being read;
   **Resume** (or Start again with the same name) carries on from there. Closing the app or a restart loses at most
   the passages being read at that moment.

It holds the graphics card while it runs (one server, 4 passages at a time). Don't load another big model meanwhile.

## From another program

The app listens on `http://127.0.0.1:7777`. Every POST needs the header `x-bob: 1`.

| Do | Request |
|---|---|
| Start or resume | `POST /api/knowledge/digest` with `{"path": "<folder>", "name": "<pack name>", "model": "<brain id, or blank for the main brain>"}` |
| Stop | `POST /api/knowledge/packs/facts/stop` with `{"id": "<pack id>"}` (the id is the name in lower case with dashes, as the start answer says) |
| Progress | `GET /api/knowledge/packs`: the pack's `job.state` is `busy`, `stopped`, `done` or `failed`, and `job.says` the passage count or the reason |
| Brains on this computer | `GET /api/knowledge/packs`: `brains` lists `{id, name}`, main brain first |
| What Lightwell holds | `GET /api/knowledge/lightwell`: packs, facts, links, the topic tree |

One digest at a time per graphics card. Work through folders one after another: start one, wait for `done`, then
start the next. If `failed`, read `job.says`; "Your brain didn't load" usually means the card is busy with another
model. Stop that, then Start again: it resumes.

## Where things are kept

- The pack: `<library>/<id>/`; its facts: `<library>/<id>-facts/facts.jsonl` (one fact per line, any program can read
  it) and `conflicts.jsonl` (where sources disagree).
- Progress of an unfinished run: `<library>/<id>-facts.progress.jsonl`. Deleting it starts that pack over.
- Lightwell's database: `<library>/lightwell.db`, rebuilt from the facts files, so it is safe to delete.

## Sort into knowledge (Lab)

Lab > Build > Sort into knowledge files facts that aren't sorted yet into Lightwell's topic tree. Pick a facts pack
(from Digest into knowledge here or in Bob) or a folder of loose facts, name the sorted pack, pick the brain, Start.
Pause, Resume and Stop as above; Start again with the same input and name resumes. From another program:
`POST /api/lab/sort` with `{"pack": "<id>-facts"}` or `{"folder": "<path>"}`, plus `name` and `model`;
`POST /api/lab/sort/control` with `{"do": "pause" | "resume" | "stop"}`; `GET /api/lab/sort` for progress and the report.

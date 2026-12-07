// Runs Bob's own Lab cutters on test GGUF files, for tests/lab_run.rs.
//
//   node node-cut.mjs <bob app folder> <jobs.json> <out.json>
//
// jobs.json lists [{ name, kind, src, dst, keep, counts, drop }] (written by lab_run.rs, the fixtures already made).
// kind "cut" runs lab-gguf.js writeGguf with a keep list, "fold" lab-fold.js foldGguf, "reader" writeGguf taking out
// sight or hearing as the Lab's reader step does, "counts" lab-gguf.js readCounts and busiest. For each job the
// written file's SHA-256 (or the error's words) is kept, as JSON.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { pathToFileURL } from 'node:url';

const [app, jobsFile, outFile] = process.argv.slice(2);
const jobs = JSON.parse(fs.readFileSync(jobsFile, 'utf8'));
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const { writeGguf, readCounts, busiest, isSightTensor, isHearingTensor } = await load('src/lab-gguf.js');
const { foldGguf } = await load('src/lab-fold.js');

const sha = (f) => crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex');
const out = {};
for (const j of jobs) {
  try {
    let r;
    if (j.kind === 'cut') r = await writeGguf(j.src, j.dst, { keep: j.keep });
    else if (j.kind === 'fold') r = await foldGguf(j.src, j.dst, { keep: j.keep, counts: j.counts });
    else if (j.kind === 'reader') r = await writeGguf(j.src, j.dst, { drop: (t) => (j.drop === 'sight' ? isSightTensor(t.name) : isHearingTensor(t.name)), set: j.drop === 'sight' ? { 'clip.has_vision_encoder': false } : { 'clip.has_audio_encoder': false } });
    else if (j.kind === 'counts') { out[j.name] = { busiest: busiest(readCounts(j.src), j.keep).map((x) => x ?? null) }; continue; }
    out[j.name] = { sha256: sha(j.dst), folded: r?.folded ?? null, kept: r?.kept ?? null };
  } catch (e) {
    out[j.name] = { error: e.message };
  }
}
fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
process.exit(0);

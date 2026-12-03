// Runs Bob's own home ways on test GGUF files, for tests/lab_run.rs.
//
//   node node-merge.mjs <bob app folder> <jobs.json> <out.json>
//
// jobs.json lists [{ name, kind, ... }] (written by lab_run.rs, the fixtures already made). kind "mix" runs
// lab-merge.js mixGguf, "stack" stackGguf, "refusals" lab-refusals.js removeRefusals with the directions read by
// readDirections and the layers pickLayers picks. For each job the written file's SHA-256 (or the error's words) is
// kept, with the layers picked and the tables edited, as JSON.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { pathToFileURL } from 'node:url';

const [app, jobsFile, outFile] = process.argv.slice(2);
const jobs = JSON.parse(fs.readFileSync(jobsFile, 'utf8'));
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const { mixGguf, stackGguf } = await load('src/lab-merge.js');
const { readDirections, pickLayers, removeRefusals } = await load('src/lab-refusals.js');

const sha = (f) => crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex');
const out = {};
for (const j of jobs) {
  let blocks = null;
  try {
    let r = {};
    if (j.kind === 'mix') await mixGguf({ a: j.a, b: j.b, parent: j.parent || '', how: j.how, lean: j.lean, name: j.label, out: j.out });
    else if (j.kind === 'stack') await stackGguf({ a: j.a, b: j.b || '', ranges: j.ranges, name: j.label, out: j.out });
    else if (j.kind === 'refusals') {
      const dirs = readDirections(j.dirs);
      blocks = pickLayers(dirs, j.choice, j.layers);
      r = await removeRefusals({ src: j.a, out: j.out, dirs, blocks, strength: j.strength, name: j.label });
    }
    out[j.name] = { sha256: sha(j.out), blocks, edited: r.edited ?? null, layers: r.layers ?? null };
  } catch (e) {
    out[j.name] = { error: e.message, blocks };
  }
}
fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
process.exit(0);

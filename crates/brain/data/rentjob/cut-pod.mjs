// The expert cut on a rented GPU, with Bob's cutter (his src/lab-gguf.js at 8fb590e; brain/src/lab_gguf.rs is the same
// cutter for this computer). Run by quants-pod.sh when the job is a cut:
//   node cut-pod.mjs <full.gguf> <cut.gguf> <experts to keep> <counts.gguf | keep.json> <report.json>
// counts.gguf: llama-imatrix's per-expert counts; the busiest experts in each layer are kept.
// keep.json: { layers: [[ids], ...] } from the PC (a keep file from Peek inside or a cut on this computer).
import fs from 'node:fs';
import { readGguf, readCounts, busiest, writeGguf, brainFacts, checkKeep } from './lab-gguf.js';

const [full, out, kText, from, report] = process.argv.slice(2);
const g = readGguf(full), f = brainFacts(g);
if (!f.experts) { console.error(`${f.arch} has no experts to cut`); process.exit(2); }
let keep;
if (/\.json$/.test(from)) keep = JSON.parse(fs.readFileSync(from, 'utf8')).layers;
else {
  const k = Number(kText);
  if (!(k >= 1 && k < f.experts)) { console.error(`keep must be 1 to ${f.experts - 1}, got ${kText}`); process.exit(2); }
  const counts = readCounts(from);
  if (!counts.filter(Boolean).length) { console.error('llama-imatrix gave no per-expert counts'); process.exit(3); }
  keep = busiest(counts, k);
}
const why = checkKeep(g, keep); if (why) { console.error(why); process.exit(2); }
const n = keep.find(Array.isArray).length;
console.log(`cutting ${f.arch}: keeping ${n} of ${f.experts} experts in each layer`);
let last = -1;
await writeGguf(full, out, { keep, onProgress: (x) => { const p = Math.floor(x * 20); if (p !== last) { last = p; console.log(`cut ${p * 5}%`); } } });
fs.writeFileSync(report, JSON.stringify({ arch: f.arch, experts: f.experts, kept: n, layers: keep }, null, 1));
console.log(`cut done: ${fs.statSync(out).size} bytes`);

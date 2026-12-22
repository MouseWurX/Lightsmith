// Reads test GGUF files with Bob's own Lab reader, for tests/lab_gguf.rs.
//
//   node node-gguf.mjs <bob app folder> <files.json> <out.json>
//
// files.json lists [{ name, gguf, mmproj }] (written by lab_gguf.rs, the fixtures already made). For each file this
// runs lab-gguf.js readGguf, brainFacts and readerFacts, and lab-measure.js inspect, cutSizes and fitWords, and writes
// what they give (or the error's words) as JSON.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const [app, filesFile, outFile] = process.argv.slice(2);
const files = JSON.parse(fs.readFileSync(filesFile, 'utf8').replace(/^﻿/, ''));
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const { readGguf, brainFacts, readerFacts } = await load('src/lab-gguf.js');
const { inspect, cutSizes, fitWords } = await load('src/lab-measure.js');

const tryIt = (f) => { try { return { ok: f() }; } catch (e) { return { error: e.message }; } };
const out = {};
for (const { name, gguf, mmproj } of files) {
  const read = tryIt(() => readGguf(gguf));
  const r = { read };
  if (read.ok) { r.facts = tryIt(() => brainFacts(read.ok)); r.reader = tryIt(() => readerFacts(read.ok)); }
  const ins = tryIt(() => inspect({ gguf, mmproj: mmproj || null }));
  r.inspect = ins;
  if (ins.ok) r.cuts = cutSizes(ins.ok).map((c) => ({ ...c, fit: [0, 8, 24].map((card) => fitWords(c.gb, card)) }));
  out[name] = r;
}
fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
process.exit(0);

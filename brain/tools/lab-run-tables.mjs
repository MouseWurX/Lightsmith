// Writes brain/data/lab-run-tables.json: the fixed questions and tool lists the Lab's running jobs ask (the Lab test,
// the Challenges packs and the entry test's real tool descriptions), read from a Bob checkout so the Rust port asks
// exactly the same words. A pattern check is kept as its JavaScript source and flags (agent/jsre.rs runs it as
// JavaScript reads it); a check written as a function is null here and ported by hand in lab_quiz.rs, by its place in
// the list. Run it again whenever Bob changes them:
//   node brain/tools/lab-run-tables.mjs <bob>/app
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const app = path.resolve(process.argv[2] || process.env.BOB_APP || '');
if (!fs.existsSync(path.join(app, 'src', 'server.js'))) { console.error('usage: node brain/tools/lab-run-tables.mjs <bob>/app'); process.exit(1); }
const out = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'data');
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);

const test = await load('src/lab-test.js');
const entry = await load('src/lab-entry.js');
const chall = await load('src/lab-challenges.js');
const gen = await load('src/lab-gen.js');

// A check: a pattern as { source, flags }, a function as null, anything else as it is (a letter, a number, a name).
const check = (x) => (x instanceof RegExp ? { source: x.source, flags: x.flags } : typeof x === 'function' ? null : x);

const tables = {
  quiz: {
    general: test.QUIZ.general.map(([q, want]) => ({ q, want: check(want) })),
    tools: test.QUIZ.tools.map(([q, need]) => ({ q, need })),
    coding: test.QUIZ.coding.map(([q, want, run]) => ({ q, want: check(want), run: run ? { fn: run[0], cases: run[1] } : null })),
    following: test.QUIZ.following.map(([q]) => ({ q }))
  },
  parts: test.PARTS,
  pickTools: test.TOOLS,
  entry: { tools: await entry.entryTools(), system: entry.SYSTEM, maxSteps: entry.MAX_STEPS, names: entry.ENTRY_TOOLS },
  challenges: {
    reasoning: chall.REASONING.map(([q, want]) => ({ q, want })),
    sums: chall.SUMS.map(([q, want]) => ({ q, want })),
    rules: chall.RULES.map(([q]) => ({ q })),
    tools: chall.PICK_TOOL.map(([q, want]) => ({ q, want })),
    code: chall.CODE,
    packs: chall.PACKS
  },
  gen: { defaults: { ...gen.GEN_DEFAULT }, ctxChoices: gen.CTX_CHOICES, maxRepeats: gen.MAX_REPEATS }
};
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'lab-run-tables.json'), JSON.stringify(tables, null, 1) + '\n');
console.log(`wrote ${path.join(out, 'lab-run-tables.json')}`);
process.exit(0);

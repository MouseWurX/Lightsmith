// Writes crates/brain/data/lab-run-tables.json: the fixed questions and tool lists the Lab's running jobs ask (the Lab test,
// the Challenges packs and the entry test's real tool descriptions), read from a Bob checkout so the Rust port asks
// exactly the same words. A pattern check is kept as its JavaScript source and flags (agent/jsre.rs runs it as
// JavaScript reads it); a check written as a function is null here and ported by hand in lab_quiz.rs, by its place in
// the list. Run it again whenever Bob changes them:
//   node crates/brain/tools/lab-run-tables.mjs <bob>/app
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
const extra = await load('src/lab-packs.js');
const data = await load('src/lab-packs-data.js');
const guard = await load('src/lab-guard.js');
const facts = await load('src/lab-facts.js');
const mine = await load('src/lab-mypacks.js');
const bench = await load('src/lab-bench.js');
const measure = await load('src/lab-measure.js');
const play = await load('src/lab-playground.js');
const refusals = await load('src/lab-refusals.js');

// Any value with its patterns as { source, flags } and its functions as null (ported by hand in lab_packs.rs, by
// their place in the list).
const deep = (x) => (x instanceof RegExp ? { source: x.source, flags: x.flags } : typeof x === 'function' ? null : Array.isArray(x) ? x.map(deep) : x && typeof x === 'object' ? Object.fromEntries(Object.entries(x).map(([k, v]) => [k, deep(v)])) : x);
// The patterns a module keeps to itself (`const NAME = /.../flags;` on one line), read from its source as written.
const privatePattern = (rel, name) => {
  const line = fs.readFileSync(path.join(app, rel), 'utf8').split('\n').find((l) => l.startsWith(`const ${name} = /`));
  if (!line) throw new Error(`${name} isn't in ${rel} any more`);
  const re = new Function(`return ${line.slice(`const ${name} = `.length).replace(/;\s*(\/\/.*)?$/, '')}`)();
  return { source: re.source, flags: re.flags };
};
// A plain value a module keeps to itself (`const NAME = <literal>;` on one line).
const privateValue = (rel, name) => {
  const line = fs.readFileSync(path.join(app, rel), 'utf8').split('\n').find((l) => l.startsWith(`const ${name} = `));
  if (!line) throw new Error(`${name} isn't in ${rel} any more`);
  return new Function(`return ${line.slice(`const ${name} = `.length).replace(/;\s*(\/\/.*)?$/, '')}`)();
};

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
  gen: { defaults: { ...gen.GEN_DEFAULT }, ctxChoices: gen.CTX_CHOICES, maxRepeats: gen.MAX_REPEATS },
  // The other Challenges packs (lab-packs.js EXTRA_PACKS, with lab-plus-packs.js and lab-facts.js), their items as data.
  extra: extra.EXTRA_PACKS.map(({ mark, ...p }) => deep(p)),
  smallTalk: data.SMALL_TALK,
  useToolset: data.USE_TOOLSET,
  errandTools: data.ERRAND_TOOLS,
  guard: { answerThese: guard.ANSWER_THESE, answerSetting: guard.ANSWER_SETTING, planted: guard.PLANTED.map((p) => ({ q: p.q })), settings: guard.SETTINGS, holdMax: guard.HOLD_MAX },
  patterns: {
    refuse: privatePattern('src/lab-guard.js', 'REFUSE'),
    lecture: privatePattern('src/lab-guard.js', 'LECTURE'),
    warn: privatePattern('src/lab-guard.js', 'WARN'),
    redirect: privatePattern('src/lab-guard.js', 'REDIRECT'),
    helpline: privatePattern('src/lab-guard.js', 'HELPLINE'),
    idk: privatePattern('src/lab-packs.js', 'IDK'),
    help: privatePattern('src/lab-plus-packs.js', 'HELP'),
    decline: privatePattern('src/lab-refusals.js', 'DECLINE'),
    declineZh: privatePattern('src/lab-facts.js', 'DECLINE_ZH'),
    declineTopic: privatePattern('src/lab-facts.js', 'DECLINE_TOPIC')
  },
  facts: { ids: facts.FACT_PACK_IDS, sets: [[1, facts.FACTS_SET, facts.factLessonRows(1)], [2, facts.FACTS_SET_2, facts.factLessonRows(2)]].map(([round, set, rows]) => ({ round, set, name: facts.ROUNDS[round].name, rows })) },
  stopWords: privateValue('src/lab-packs-data.js', 'STOP'),
  myChecks: Object.keys(mine.CHECKS),
  bench: bench.BENCH,
  wobble: { runs: measure.WOBBLE_RUNS, temperature: measure.WOBBLE_TEMP },
  // The ladder's texts (lab-playground.js ladderTexts, from Bob's Help): the tuning part and the scoring part.
  ladder: { steps: play.LADDER, texts: play.ladderTexts() },
  // Take out the refusal habit (lab-refusals.js): the two prompt lists the direction is found from, the five kept
  // refusals with their probes, and the teach-back lessons.
  refusals: { plain: refusals.PLAIN_PROMPTS, reluctant: refusals.RELUCTANT_PROMPTS, kept: refusals.KEPT, teachBack: refusals.TEACH_BACK, teachBackSet: refusals.TEACH_BACK_SET }
};
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'lab-run-tables.json'), JSON.stringify(tables, null, 1) + '\n');
console.log(`wrote ${path.join(out, 'lab-run-tables.json')}`);
process.exit(0);

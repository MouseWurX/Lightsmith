// Writes crates/brain/src/agent/words.rs: Bob's fixed words for the brain, taken from his Node source so the Rust port sends
// them byte for byte. Run it again after Bob changes any of them:
//   node crates/brain/tests/prompts/gen-words.mjs <bob app folder> > crates/brain/src/agent/words.rs
// Words that take a value are written with a marker ({{WHO}} for the user's name, {{PC}} for computerWord) that
// prompt.rs fills in.
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const app = process.argv[2];
if (!app) { console.error('usage: gen-words.mjs <bob app folder>'); process.exit(2); }
process.env.BOB_PLATFORM = 'linux';
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const persona = await load('src/persona.js');
const look = await load('src/look.js');
const moot = await load('src/moot.js');
const solo = await load('src/solo-effort.js');
const web = await load('src/web.js');
const words = await load('src/brain-words.js');
const loopHelp = await load('src/loop-help.js');
const hands = await load('src/hands.js');
const toolbox = await load('src/toolbox.js');
const handsSettings = await load('src/hands-settings.js');
const facts = await load('src/facts-first.js');

const WHO = '{{WHO}}';
const pc = (s) => s.replaceAll('Linux computer', '{{PC}}');
const out = {
  DEFAULT_BACKSTORY: persona.DEFAULT_BACKSTORY,
  CORE: persona.CORE,
  FRONT_DESK: persona.FRONT_DESK,
  HAT_REVIEWER: persona.HATS.reviewer.prompt,
  HAT_TINKER: persona.HATS.tinker.prompt,
  HAT_LEDGER: persona.HATS.ledger.prompt,
  HAT_SCOUT: persona.HATS.scout.prompt,
  HAT_PAINTER: persona.HATS.painter.prompt,
  DEFAULT_CAT: persona.DEFAULT_CAT,
  LOOK_DEFAULT: look.lookPrompt({}),
  NOW_IN_NOTE: words.NOW_IN_NOTE,
  REAL_PC_HANDS_OFF: pc(words.realPcPrompt({ userName: WHO })),
  REAL_PC_HANDS_OFF_NO_NAME: pc(words.realPcPrompt({})),
  HANDS_REAL_LINE_HAT: pc(hands.handsPrompt({ userName: WHO }, { hat: 'reviewer' })),
  WEB_OFF_DESK: web.webPrompt({ userName: WHO }),
  WEB_OFF_HAT: web.webPrompt({ userName: WHO }, { hat: 'reviewer' }),
  CHECK_TASK: moot.CHECK_TASK,
  BETTER: solo.BETTER,
  WORDS_ONLY: solo.WORDS_ONLY,
  PLAN_NOTE: solo.PLAN_NOTE,
  PLAN_AGAIN: solo.PLAN_AGAIN,
  DIRECT_NOTE: solo.DIRECT_NOTE,
  ANSWER_NOTE: solo.ANSWER_NOTE,
  ANSWER_AGAIN: solo.ANSWER_AGAIN,
  LAST_ROUND_NOTE: loopHelp.LAST_ROUND_NOTE(WHO),
  LINK_PROMPT: web.LINK_PROMPT,
  LINK_NUDGE: words.LINK_NUDGE,
  FACTS_RECALL_NOTE: facts.RECALL_NOTE(WHO),
  FACTS_CHECK_NOTE: facts.CHECK_NOTE('{{MEMORY}}', WHO),
  FACTS_SEARCH_NUDGE: facts.SEARCH_FIRST_NUDGE(WHO),
  FACTS_UNCHECKED: facts.UNCHECKED_CORRECTION
};

// The toolbox groups a fresh home has (toolbox.js groupsFor), with the words that add each one to a turn. JS regex
// syntax is written in the regex crate's: word edges, \w and \d stay ASCII as in JS (no u flag).
const rx = (r) => {
  const s = r.source.replaceAll('\\b', '(?-u:\\b)').replaceAll('\\w', '[0-9A-Za-z_]').replaceAll('\\d', '[0-9]').replaceAll('\\/', '/');
  if (/\(\?[=!<]/.test(s)) throw new Error(`a lookaround the regex crate can't run: ${r.source.slice(0, 60)}`);
  return `${r.flags.includes('i') ? '(?i)' : ''}${s}`;
};
const groups = toolbox.groupsFor({ cfg: {}, usable: () => true, notSetUp: () => false });
for (const id of ['pictures', 'diagrams', 'documents', 'memory', 'calc']) out[`WORDS_${id.toUpperCase()}`] = rx(groups[id].words);
for (const id of ['diagrams', 'documents', 'memory', 'calc']) out[`WHAT_${id.toUpperCase()}`] = groups[id].what;
out.HAND_TOOLS = Object.values(handsSettings.HANDS).flatMap((h) => h.tools).join(' ');

const raw = (s) => {
  let h = '#';
  while (s.includes(`"${h}`)) h += '#';
  return `r${h}"${s}"${h}`;
};
const lines = [
  '// Bob\'s fixed words for the brain, generated from his Node source (app/src) by brain/tests/prompts/gen-words.mjs.',
  '// Do not edit by hand: run the generator again so they stay byte for byte what Node sends. {{WHO}} is the user\'s',
  '// name and {{PC}} the computer word (prompt.rs fills them in); {{USER}}, {{BACKSTORY}}, {{ABOUT}} and {{CAT}} are Bob\'s',
  '// own markers, filled in as persona.js does.',
  ''
];
for (const [k, v] of Object.entries(out)) lines.push(`pub const ${k}: &str = ${raw(v)};`);
console.log(lines.join('\n'));

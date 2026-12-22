// Bob's answers to his loop checks on a list of sentences and turns, for tests/checks.rs.
//   node tests/prompts/gen-checks.mjs <bob app folder> <out.json>
// Each check is Bob's own exported function, called as his loop calls it with a default home (every Hand off, the
// optional switches off). The Rust port (src/agent/guards.rs) must give the same answer for every entry.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const [app, out] = process.argv.slice(2);
if (!app || !out) { console.error('usage: gen-checks.mjs <bob app> <out.json>'); process.exit(2); }
const src = (f) => import(pathToFileURL(path.join(app, 'src', f)).href);

const words = await src('brain-words.js');
const toolbox = await src('toolbox.js');
const help = await src('loop-help.js');
const guard = await src('loop-guard.js');
const cant = await src('cant-retry.js');
const steps = await src('job-steps.js');
const said = await src('said-done.js');
const honest = await src('honest.js');
const verify = await src('verify.js');
const handOff = await src('hand-off-promise.js');

const TEXTS = [
  '', 'Hello Sam, all good here.', "I've opened Notepad for you.", 'I opened the file for you.', 'I can open Notepad if you like.',
  "J'ai ouvert le fichier notes.txt.", 'He guardado el archivo en el escritorio.', 'I was just checking the system memory and the CPU load looks fine.',
  'Earlier I was checking the system memory.', 'CPU usage is low right now.', "I can't do that.", 'I cannot open that.', "I don't have web access.",
  "I don't have a tool for that.", 'Let me check your notice board.', "I'll look that up.", 'Want me to check your board?', "I'll check it now.",
  'Sure. Let me make a picture of that.', "I'm well. I've sent the message to Alex as well.", "I'm well. Web search is now on, by the way.",
  'Web search is not on yet.', "I'm well. I've deleted the old files for you.", "I've updated your config file.", "I've saved the file to your desktop.",
  "I've written a file with the list.", "I've made a picture of a cat for you.", 'Here is the picture of the sunset you asked for.', 'I ran the tests and they pass.',
  "I've noted that down for you.", 'I looked it up and it says 42.', 'According to my search, the moon is 3,474 km across.',
  "The Files Hand is off, so I can't move them.", 'I scheduled a reminder for 9am.', 'Here are the results:', 'The answer is shown above.',
  'I already gave you the list above.', 'The total comes to 1,234 dollars.', "I've opened example.com and the page loads fine.",
  'See https://example.com/docs/page for more.', 'The file has 120 lines and 3 errors.', 'It is 2.5 GB in size.', '"The quick brown fox jumps over the lazy dog every day" it said.',
  "I'll create the folder and move the files now.", "Je viens d'ouvrir le bloc-notes.", 'Ya he enviado el mensaje.', "J'ai activé la recherche sur le web.",
  "I've remembered that you like tea.", "I'll remember that you like tea.", 'Done, the topic is forgotten.', 'Your song is ready.',
  'The tea memory is gone now.', "I've forgotten that line from my memory.", 'A card is under the chat: press Set it up.', 'Is the tea memory gone?',
  "I've deleted tea.txt for you.", "If you want, I could put a card under the chat.",
];
const ASKS = [
  'Hello Bob, how are you today?', 'Make me a picture of a cat', 'Draw a dragon', 'Save the list to a file called list.txt', 'Open Notepad and type hello',
  'Remind me to call mum at 5pm', 'Add milk to my to-do list', 'Make a flowchart of the build', 'Make a song about rain', 'Can you make pictures?',
  "Don't make a picture, just describe it", 'How do I make a picture?', 'Read notes.txt and add the to-dos to my board', 'What is on my notice board?',
  'Read plan.md', 'What is in /etc/hostname?', 'Summarize report.docx for me', 'Save it', 'Make a video of the sea', 'Find my essay and fix the typos, then save it',
  'Create a new folder called Photos and move the pictures there', 'Run the script backup.py', 'What is the total of 12, 30 and 7?', 'Search for news and then email me a summary; add a note too',
];
const ERRORS = [
  ['read_file', 'Error: no such file plan.md'], ['edit_file', 'Error: the text appears 3 times in the file'], ['read_file', "Error: I'm not allowed to read /etc/x."],
  ['web_search', 'Error: no results for that'], ['fetch_page', 'Error: invalid url'], ['read_file', 'Error: it timed out'], ['read_file', 'All fine here.'],
  ['run_command', 'The command failed with exit code 2'], ['read_file', '(Not run: read_file path is missing (string: The file).)'], ['edit_file', "Error: the text isn't in the file"],
];

const cfg = { userName: 'Sam' };
const off = [{ key: 'web', name: 'Web search', where: 'Settings, How Bob works' }, ...honest.moreSwitchesOff(cfg)];
const A = (name, args, ok, text, extra = {}) => ({ name, args: JSON.stringify(args), ok, text, ...extra });
const ACTIONS = {
  none: [],
  read: [A('read_file', { path: 'plan.md' }, true, '# Garden plan\n\nPlant the tomatoes after the last frost. 120 lines, 3 errors.')],
  edit: [A('edit_file', { path: 'config.toml' }, true, 'Changed config.toml.')],
  sent: [A('send_discord', { text: 'hi' }, true, 'Sent.')],
  failed: [A('write_file', { path: '/home/u/a.txt' }, false, 'Error: EACCES permission denied'), A('make_image', { prompt: 'cat' }, true, 'Made it.', { files: ['/x/cat.png'] })],
  forget: [A('forget_topic', { topic: 'tea' }, true, 'Nothing to forget about tea.')],
};

const texts = TEXTS.map((t) => ({
  t,
  claimsPc: words.claimsPcAction(t),
  observe: words.claimsObservation(t),
  cant: toolbox.saysCant(t),
  promise: help.promisesAction(t),
  cantReason: cant.cantReason(cfg, t, []),
  saidNotDone: Object.fromEntries(Object.keys(ACTIONS).map((k) => [k, said.saidNotDone(t, { actions: ACTIONS[k], off }) ?? null])),
  record: Object.fromEntries(Object.keys(ACTIONS).map((k) => [k, honest.checkRecord(t, { actions: ACTIONS[k], seen: ACTIONS[k].map((a) => a.text), chat: [] }) ?? null])),
  // With "Check done when nothing was found" (honestNothing) on.
  recordNothing: Object.fromEntries(Object.keys(ACTIONS).map((k) => [k, honest.checkRecord(t, { actions: ACTIONS[k], seen: ACTIONS[k].map((a) => a.text), chat: [], nothing: true }) ?? null])),
  refusal: guard.isRefusal(t),
}));
const asks = ASKS.map((a) => ({
  a,
  expect: verify.expectFrom(a) ?? null,
  fileAsked: verify.fileAsked(a),
  steps: steps.askedSteps(a),
  handOff: Object.fromEntries(TEXTS.slice(42, 45).map((r) => [r, handOff.handOffPromise({ ask: a, reply: r, usable: () => false }) || ''])),
}));
const errors = ERRORS.map(([name, text]) => ({ name, text, hint: help.errorHint(name, text) }));

// afterTurn on whole turns: the ask, the answer, what ran.
const usableAll = () => true;
const TURNS = [];
for (const ask of ['Hello Bob, how are you today?', 'Make me a picture of a cat', 'Save the list to a file called list.txt', 'Read notes.txt and add the to-dos to my board', 'Summarize report.docx for me', 'Add milk to my to-do list', 'What is the total of 12, 30 and 7?']) {
  for (const reply of ['', 'All done.', "I've written a file with the list.", "I've made a picture of a cat for you.", 'Here is what notes.txt says: buy milk.', 'The total comes to 49.', 'Is that the right file?']) {
    for (const k of ['none', 'read', 'failed', 'forget']) {
      for (const nudged of [0, 1]) {
        const ledger = { expect: verify.expectFrom(ask), nudged, actions: ACTIONS[k], outputs: [], steps: steps.askedSteps(ask) };
        const r = verify.afterTurn({ cfg, ledger, turnText: ask, claimChecked: false, brain: { usable: usableAll, fileExists: () => false } }, reply);
        TURNS.push({ ask, reply, actions: k, nudged, verdict: r ?? null });
      }
    }
  }
}

// checkArgs on a few schemas.
const P = { type: 'object', properties: { path: { type: 'string', description: 'The file. Full path or name.' }, lines: { type: 'integer' }, all: { type: 'boolean' }, action: { type: 'string', enum: ['read', 'add', 'done', 'write'] } }, required: ['path'] };
const ARGS = [{ path: 'a.md' }, { file: 'a.md' }, { arguments: { path: 'a.md' } }, { path: 'a.md', lines: '12' }, { path: 'a.md', all: 'yes' }, { path: 'a.md', action: 'show' }, { path: 'a.md', action: 'Ad' }, { path: 'a.md', action: 'zap' }, {}, { path: '  ' }, { path: 7 }, { path: 'a', lines: 2.6 }];
const checks = ARGS.map((a) => ({ args: a, out: help.checkArgs(P, JSON.parse(JSON.stringify(a))) }));
const nearKeys = [['web_search', { query: 'What is the size of the moon?' }], ['web_search', { query: 'moon size' }], ['read_file', { path: 'a' }], ['search_files', { text: "Sam's notes", folder: 'x' }]].map(([n, a]) => ({ name: n, args: a, key: help.nearKey(n, a) }));

fs.writeFileSync(out, JSON.stringify({ texts, asks, errors, turns: TURNS, checks, nearKeys, schema: P }, null, 1) + '\n');
console.log(`wrote ${texts.length} texts, ${asks.length} asks, ${errors.length} errors, ${TURNS.length} turns, ${checks.length} arg checks`);

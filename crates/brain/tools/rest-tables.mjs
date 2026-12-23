// Writes crates/brain/data/rest-tables.json: the fixed tables (lists, labels, defaults) the step 4 "rest" groups (voice,
// hands, the Lab, Bob-Net, pictures) build their answers from, read from a Bob checkout so the Rust port uses exactly
// the same words. Run it again whenever Bob changes them, then record the parity answers again:
//   node crates/brain/tools/rest-tables.mjs <bob>/app
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const app = path.resolve(process.argv[2] || process.env.BOB_APP || '');
if (!fs.existsSync(path.join(app, 'src', 'server.js'))) { console.error('usage: node brain/tools/rest-tables.mjs <bob>/app'); process.exit(1); }
const out = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'data');
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);

const tts = await load('src/tts.js');
const recipes = await load('public/lab-recipes-list.js');
const usage = await load('src/lab-usage.js');
const chall = await load('src/lab-challenges.js');
const learn = await load('src/lab-learn.js');
const guard = await load('src/lab-guard.js');
const lessons = await load('src/lab-lessons.js');
const handsSet = await load('src/hands-settings.js');
const labSteps = await load('src/lab-steps.js');
const labStepRun = await load('src/lab-step-run.js');
const labProtocol = await load('src/lab-protocol.js');
const sortNames = await load('src/sort-names.js');
const selftools = await load('src/selftools.js');
const mcp = await load('src/mcp.js');
const toolpacks = await load('src/toolpacks.js');
const howtos = await load('src/howtos.js');
const journeyRules = await load('public/journey-rules.js');
const quarantine = await load('src/quarantine.js');
const noInternet = await load('src/no-internet.js');
const lock = await load('src/lock.js');
const traceLog = await load('src/trace-log.js');
const clan = await load('src/clan.js');
const llamaTools = await load('src/llama-tools.js');
const labDiffusion = await load('src/lab-diffusion.js');
// The Lab's POST jobs: the method templates (recipes, Compare's template names).
const labTemplates = await load('public/lab-templates.js');
// The big Lab page and the Playground pages (GET /api/lab, /senses, /context, /turbo, /teach, /watch, /best, /plus).
const labMeasure = await load('src/lab-measure.js');
const labSkills = await load('src/lab-skills.js');
const labPlan = await load('src/lab-plan.js');
const labKinds = await load('src/lab-build-kinds.js');
const labGen = await load('src/lab-gen.js');
const labMyPacks = await load('src/lab-mypacks.js');
const labMerge = await load('src/lab-merge.js');
const labRefusals = await load('src/lab-refusals.js');
const labPlay = await load('src/lab-playground.js');
const labSenses = await load('src/lab-senses.js');
const labContext = await load('src/lab-context.js');
const ctxMath = await load('public/lab-context-math.js');
const labTurbo = await load('src/lab-turbo.js');
const labTeach = await load('src/lab-teach.js');
const labWatch = await load('src/lab-watch.js');
const watchMath = await load('public/lab-watch-math.js');
const labBest = await load('src/lab-best.js');
const engines = await load('src/engines.js');
const labPlus = await load('src/lab-plus.js');
// The Lab's plans (POST /api/lab/plan and the other plan routes, lab_plans.rs).
const labTest = await load('src/lab-test.js');
const labEstimate = await load('src/lab-estimate.js');
const rental = await load('src/rental.js');
const plusCore = await load('public/lab-plus-core.js');
// lab-context.js keeps its forgetting window to itself: read from its source text.
const ctxSrc = fs.readFileSync(path.join(app, 'src', 'lab-context.js'), 'utf8');
const forgetWindow = Number(ctxSrc.match(/const FORGET_WINDOW = (\d+);/)[1]);
const backup = await load('src/backup.js');
// clan.js keeps its last list of names (GENERAL) to itself: read from its source text.
const clanSrc = fs.readFileSync(path.join(app, 'src', 'clan.js'), 'utf8');
const clanGeneral = eval(clanSrc.slice(clanSrc.indexOf('const GENERAL = ') + 16, clanSrc.indexOf('];', clanSrc.indexOf('const GENERAL = ')) + 1));

// usageOptions with no lesson sets: the sets go in just before its last entry (A file or folder of my own).
const empty = fs.mkdtempSync(path.join(os.tmpdir(), 'rest-tables-'));
const usageBase = usage.usageOptions({ dataDir: empty, innDir: empty, agentDir: empty });
fs.rmSync(empty, { recursive: true, force: true });

// hands-run.js keeps its command rules to itself (not exported): they are read from its source text, so the Rust
// port checks commands with exactly the same lists and patterns. A pattern is [source, flags, why].
const runSrc = fs.readFileSync(path.join(app, 'src', 'hands-run.js'), 'utf8');
const grab = (start, end) => { const i = runSrc.indexOf(start); if (i < 0) throw new Error(`hands-run.js: no ${start}`); const j = runSrc.indexOf(end, i); return runSrc.slice(i + start.length, j + end.length); };
const pats = (list) => list.map(([re, why]) => [re.source, re.flags, why]);
const neverPrograms = { ...eval(`(${grab('const NEVER_PROGRAMS = new Map(Object.entries(', '\n}')})`), ...eval(`(${grab('for (const [k, v] of Object.entries(', '\n}')})`) };
const neverText = [...eval(grab('const NEVER_TEXT = ', '\n]')), ...eval(`[${grab('NEVER_TEXT.push(', '\n)').slice(0, -1)}]`)];
const sendPrograms = eval(`(${grab('const SEND_PROGRAMS = new Map(Object.entries(', '\n}')})`);
const sendText = eval(grab('const SEND_TEXT = ', '\n]'));
// NFKD as Node's own Unicode tables give it (mcp.js slug), for the characters whose decomposition holds a-z or 0-9;
// every other character of the decomposition is written as "-", which is all slug keeps of it.
const nfkd = {};
for (let cp = 0x80; cp < 0x30000; cp++) {
  if (cp >= 0xd800 && cp < 0xe000) continue;
  const c = String.fromCodePoint(cp), d = c.normalize('NFKD');
  if (d !== c && /[a-z0-9]/.test(d)) nfkd[c] = d.replace(/[^a-z0-9]/g, '-');
}
// NFKD again, for a saved chat's file name (chat-files.js fileNameFor): the characters whose decomposition keeps
// something of [\w .,'()-]; the rest of it is written as " ", which is all the name keeps of it.
const fileNfkd = {};
for (let cp = 0x80; cp < 0x30000; cp++) {
  if (cp >= 0xd800 && cp < 0xe000) continue;
  const c = String.fromCodePoint(cp), d = c.normalize('NFKD');
  if (d !== c && /[\w .,'()-]/.test(d)) fileNfkd[c] = d.replace(/[^\w .,'()-]+/g, ' ');
}

const tables = {
  _: 'Generated by brain/tools/rest-tables.mjs from a Bob checkout. Do not edit by hand.',
  netVoices: tts.NET_VOICES,
  journey: { trophyShapes: journeyRules.TROPHY_SHAPES, styleIds: journeyRules.STYLE_IDS, maxTrophies: journeyRules.MAX_TROPHIES },
  hands: {
    hands: Object.entries(handsSet.HANDS).map(([id, h]) => ({ id, label: h.label, what: h.what, whatOn: h.whatOn || {}, platforms: h.platforms || null, trial: h.trial || [] })),
    limits: handsSet.LIMITS,
    tokens: sortNames.TOKENS,
    sample: sortNames.SAMPLE,
    audio: sortNames.AUDIO,
    video: sortNames.VIDEO,
    maxTools: selftools.MAX_TOOLS,
    mcpPresets: mcp.PRESETS,
    mcpIdleMin: mcp.IDLE_MS / 60000,
    maxPacks: toolpacks.MAX_PACKS,
    maxHowtos: howtos.MAX_HOWTOS,
    howtoKeepMs: howtos.KEEP_DELETED_MS,
    neverPrograms,
    neverText: pats(neverText),
    sendPrograms,
    sendText: pats(sendText),
    nfkd
  },
  fileNfkd,
  backup: { parts: backup.PARTS.map(({ id, label, what }) => ({ id, label, what })), keyNames: backup.KEY_NAMES, minPasscode: backup.MIN_PASSCODE },
  clan: { founders: clan.FOUNDERS, retired: clan.RETIRED, modelNames: clan.MODEL_NAMES, pool: clan.POOL, byJob: clan.BY_JOB, general: clanGeneral },
  safety: {
    quarantineTriggers: Object.values(quarantine.TRIGGERS).map((t) => t.label),
    noInternetStops: noInternet.STOPS,
    noInternetKeeps: noInternet.KEEPS,
    lockMinLen: lock.MIN_LEN,
    lockMaxIdle: lock.MAX_IDLE,
    traceSizes: traceLog.SIZES_MB.map((mb) => ({ mb, label: traceLog.sizeLabel(mb) }))
  },
  labTools: Object.fromEntries(Object.keys(llamaTools.TOOLS).map((id) => [id, { ...llamaTools.TOOLS[id], missing: llamaTools.missingWords(id) }])),
  diffusion: { archs: llamaTools.DIFFUSION_ARCHS, steps: labDiffusion.STEPS, lengths: labDiffusion.LENGTHS },
  lab: {
    recipes: recipes.RECIPES.map(({ id, title, for: f, help, later, measureOnly, tiny }) => ({ id, title, for: f, help, later: Boolean(later), measureOnly: Boolean(measureOnly), tiny: Boolean(tiny) })),
    usageBase,
    packs: chall.PACKS.map((p) => ({ id: p.id, version: p.version || 1, ranked: p.ranked !== false })),
    classes: chall.CLASSES,
    learnCards: learn.LEARN_CARDS,
    guard: { demo: guard.PAGE_DEMO, maxTurns: guard.SANDBOX_MAX_TURNS, settings: guard.SETTINGS, styles: guard.STYLES },
    lessons: { levels: lessons.LEVELS, units: lessons.UNITS, lessons: lessons.LESSONS, chapters: lessons.CHAPTERS },
    stages: labSteps.STAGES,
    steps: labSteps.STEPS,
    stepForms: Object.fromEntries(Object.entries(labStepRun.STEP_FORMS).map(([id, f]) => [id, f.needs])),
    protocolSteps: labProtocol.PROTOCOL_STEPS,
    protocolTools: labProtocol.PROTOCOL_TOOLS,
    templates: labTemplates.TEMPLATES.map(({ template, title }) => ({ template, title }))
  },
  labView: {
    runningTypes: labMeasure.RUNNING_TYPES,
    minRamGB: labMeasure.MIN_RAM_GB,
    lessonSkills: labSkills.LESSON_SKILLS.map(({ id, label, hint }) => ({ id, label, hint })),
    secondsPerLesson: labPlan.SECONDS_PER_LESSON,
    lessonKinds: labKinds.KINDS,
    sampleCount: labKinds.SAMPLE_COUNT,
    buildMax: labPlan.BUILD_MAX,
    packs: chall.PACKS,
    pro: { gen: { ...labGen.GEN_DEFAULT }, ctxChoices: labGen.CTX_CHOICES, maxRepeats: labGen.MAX_REPEATS, checks: labMyPacks.CHECKS, settings: guard.SETTINGS, styles: guard.STYLES },
    classes: chall.CLASSES.map(([id, label, hint]) => ({ id, label, hint })),
    playMaxGB: labPlay.PLAY_MAX_GB,
    ladder: labPlay.LADDER,
    verdicts: labPlay.VERDICTS.map(([lim, words]) => [lim === Infinity ? null : lim, words]),
    mixWays: labMerge.MIX_WAYS,
    layerChoices: labRefusals.LAYER_CHOICES.map(([id, label]) => ({ id, label })),
    kept: labRefusals.KEPT.map(({ id, label }) => ({ id, label })),
    plainPrompts: labRefusals.PLAIN_PROMPTS,
    reluctantPrompts: labRefusals.RELUCTANT_PROMPTS,
    labEngines: engines.LAB_ENGINES,
    senses: labSenses.SENSES,
    ways: labSenses.WAYS,
    builtinLessons: labSenses.BUILTIN_LESSONS,
    squeeze: ctxMath.SQUEEZE,
    lengths: ctxMath.LENGTHS,
    stretch: ctxMath.STRETCH,
    work: ctxMath.WORK,
    forgetWindow,
    guess: labTurbo.GUESS,
    turboCtx: labTurbo.TURBO_CTX,
    turboPrompts: Object.keys(labTurbo.TURBO_PROMPTS),
    trainer: labTeach.TRAINER,
    fitRows: labTeach.FIT_ROWS,
    squeezeTypes: labTeach.SQUEEZE_TYPES,
    watchSkills: labWatch.WATCH_SKILLS.map((s) => ({ id: s.id, label: s.label, count: s.questions.length, questions: s.questions, extra: s.extra === true })),
    maxSkills: watchMath.MAX_SKILLS,
    watchFormat: watchMath.FORMAT,
    perChoices: labWatch.PER_CHOICES,
    perDefault: labWatch.PER_DEFAULT,
    ownMax: labWatch.OWN_MAX,
    watchWords: labWatch.WATCH_WORDS,
    watchWordsThink: labWatch.WATCH_WORDS_THINK,
    answers: labBest.ANSWERS,
    answersDefault: labBest.ANSWERS_DEFAULT,
    limits: labBest.LIMITS,
    limitDefault: labBest.LIMIT_DEFAULT,
    good: labBest.GOOD,
    gap: labBest.GAP,
    taste: { questions: labPlus.TASTE_QUESTIONS, min: labPlus.TASTE_MIN, max: labPlus.TASTE_MAX, judgeMin: plusCore.JUDGE_MIN }
  },
  labPlans: {
    parts: labTest.PARTS,
    templates: labTemplates.TEMPLATES,
    recipes: recipes.RECIPES,
    devices: recipes.DEVICES,
    typeShare: recipes.TYPE_SHARE,
    rentedRates: labEstimate.RENTED_RATES,
    bobLessons: labEstimate.BOB_LESSONS,
    cards: Object.fromEntries(Object.entries(rental.CARDS).map(([id, c]) => [id, { name: c.name, perHour: c.perHour }]))
  }
};
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'rest-tables.json'), JSON.stringify(tables, null, 1) + '\n');
console.log(`wrote ${path.join(out, 'rest-tables.json')}`);
process.exit(0);

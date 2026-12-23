// Bob's bob_help (self-help.js settingsNow and bobHelp) on a set of settings and topics, for agent::self_help's test.
// The settings are written as Bob's config loader leaves them (clean values), with made-up folders.
//   node crates/brain/tests/prompts/gen-bob-help.mjs <bob app folder> > crates/brain/tests/golden/bob-help.json
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const app = process.argv[2];
const { settingsNow, bobHelp } = await import(pathToFileURL(path.join(app, 'src', 'self-help.js')).href);
const painter = path.join('C:', 'Users', 'Sam', 'inn', 'painter');
const base = { painterDir: painter, models: { bob: 'qwen3.6:27b' } };
const cfgs = [
  {},
  base,
  { ...base, webSearch: true, howtos: true, editOwn: true, chatRedo: false, answerMidJob: false, stopWords: false, thinkBubble: false, statusJokes: false, patchesSteps: false, guppiNotes: false, quickSeesJob: true },
  { ...base, readingSpeed: 'fast', turboEveryday: false, lockBrainMemory: true, hotExperts: true, hotExpertsGB: 6, brainMemType: { a: 'q8', b: 'standard', c: 'q4' }, engineNotes: true },
  { ...base, crashCatcher: true, quietHours: { on: true, from: '21:30', to: '06:45' }, globalAsk: { on: true, key: 'CommandOrControl+Alt+B' }, chatPlaces: false, fadeChat: { on: true, minutes: 90, mode: 'delete' }, amnesiaOffer: true },
  { ...base, fadeChat: { on: true, minutes: 10080, mode: 'hide' }, globalAsk: { on: true, key: 'nonsense' } },
  { ...base, moreTools: { defaultsV: 1, calculator: false, email: true, charts: true }, presetList: [{}, {}], chatPresets: true, notesFolders: [{ path: 'x' }], textSize: 120, todayPlace: 'Leeds' },
  { ...base, models: { bob: 'qwen3.8:27b' }, moreTools: { pictureText: false } },
  { ...base, models: { bob: 'qwen3.8:27b' } },
  { ...base, timeZone: 'Europe/London', timeZoneSet: true, selfWork: { enabled: true, repos: ['a', 'b'], helpers: true }, session: 'coding', autoSession: false, gamingLock: true, brainMode: 'always' },
  { ...base, ollamaKeepAlive: -1, oneBrain: true, soloEffort: true, autostart: true, tray: false, ownBar: false, updates: { autoCheck: true }, engineUpdates: { auto: false }, planFirst: true },
  { ...base, jobHelps: { steer: true, timeLimit: true, minutes: 20, sources: true }, resumeJobs: true, engine: 'ollama', tts: { provider: 'kokoro' } },
  { ...base, hands: { enabled: true, free: true, files: { on: true }, run: { on: true } }, housekeeping: { enabled: true }, checkins: { enabled: true, how: 'hours', hours: 1, own: ['look at the plants'] } },
  { ...base, checkins: { enabled: true, how: 'weekdays', at: '7:05', own: ['a', 'b'] }, hands: { enabled: false } },
  { ...base, adventure: { gm: 'main', players: 'gm', extras: { dice: true, music: true }, rules: { coins: true }, difficulty: 'hard' }, games: { brain: 'main', talk: 'end', keep: true, kid: true } },
  { ...base, workshop: { enabled: true }, cloud: [{ name: 'Helper A', enabled: true }, { name: 'B', enabled: false }], quickOnCpu: true, chatWhileBusy: false, mootBeside: true, netReview: true, gamingCard: 'never' },
  { ...base, houseStyle: { music: { style: 'chiptune, upbeat', seconds: 30, vocals: 'lyrics' }, pictures: { shape: 'wide' }, times: { morning: '07:00', night: '23:30' } }, projects: { Garden: 'x', Bike: 'y' }, defaultProject: 'Garden' },
  { ...base, saveDir: path.join('D:', 'Art'), painterDir: path.join('D:', 'Art'), readyWhileTyping: true, gamesFirst: true, pictureFit: true },
  { ...base, saveDir: path.join('D:', 'Gone'), saveDirMissing: true }
];
const topics = ['web search switch', 'Hands', 'how do I make him faster', 'xx', 'zzqqzz nothing', 'Effort moot', 'Quiet hours'];
const out = {
  settings: cfgs.map((cfg) => ({ cfg, now: settingsNow(structuredClone(cfg)) })),
  help: topics.map((topic) => ({ cfg: base, topic, answer: bobHelp(structuredClone(base), topic) }))
};
process.stdout.write(`${JSON.stringify(out, null, 1)}\n`);

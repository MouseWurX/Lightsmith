// Records what Bob's Node brain starts and sends to hear and to speak, for tests/voice_args.rs.
//
//   node node-voice.mjs <bob app folder> <cases.json> <out.json>
//
// cases.json is written by voice_args.rs (the fixture folder already filled in). Bob's own transcribe (src/stt.js),
// say (src/tts.js), Ears (src/hearing.js) and xaiHear/xaiSay (src/talk.js) run for each case with
// child_process.execFile and spawn wrapped and fetch replaced: the program, arguments, added environment keys and
// what is written to it are recorded, and so is every web request (address, headers, JSON body or form fields). The
// stand-ins answer at once (a WAV file written where the program would write it, "OK <id>" from the voice worker, a
// short JSON answer from the web), so nothing is started, nothing leaves the computer and no model is loaded.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import cp from 'node:child_process';
import crypto from 'node:crypto';
import { EventEmitter } from 'node:events';
import { syncBuiltinESMExports } from 'node:module';
import { pathToFileURL } from 'node:url';

const [app, casesFile, outFile] = process.argv.slice(2);
const cases = JSON.parse(fs.readFileSync(casesFile, 'utf8').replace(/^﻿/, ''));
const root = cases.root;
const tmp = path.join(root, 'tmp');
fs.mkdirSync(tmp, { recursive: true });

const UUID = '0a1b2c3d-1111-4222-8333-444455556666';
crypto.randomUUID = () => UUID;
os.tmpdir = () => tmp;
os.cpus = () => Array.from({ length: cases.cpus }, () => ({ model: 'Test CPU', speed: 0, times: {} }));
process.env.VOICE_TEST_KEY = 'env-key';
const baseEnv = { ...process.env };

let seen = [];
const added = (env) => { const a = {}; for (const [k, v] of Object.entries(env || process.env)) if (baseEnv[k] !== v) a[k] = v; return a; };
cp.execFile = (exe, args, opts, cb) => {
  seen.push({ program: { exe, args: [...args], env: added(opts?.env), stdin: '' } });
  setImmediate(() => cb(null, '[00:00:00.000 --> 00:00:02.000]  "Hello there."\n'));
  return new EventEmitter();
};
function fakeChild(rec, onLine) {
  const child = new EventEmitter();
  child.exitCode = null;
  child.pid = 4242;
  child.stdout = new EventEmitter();
  child.stderr = new EventEmitter();
  child.kill = () => { if (child.exitCode === null) { child.exitCode = 0; setImmediate(() => child.emit('close', 0)); } return true; };
  child.stdin = {
    write(d) { rec.stdin += d; onLine?.(String(d), child); return true; },
    end(d) { if (d) rec.stdin += d; onLine?.(String(d || ''), child, true); }
  };
  return child;
}
cp.spawn = (exe, args, opts = {}) => {
  const rec = { exe, args: [...args], env: added(opts.env), stdin: '' };
  seen.push({ program: rec });
  return fakeChild(rec, (line, child, ended) => {
    const out = args[args.indexOf('--output_file') + 1];
    if (ended && args.includes('--output_file')) { fs.writeFileSync(out, 'RIFF'); setImmediate(() => { child.exitCode = 0; child.emit('close', 0); }); return; }
    for (const l of line.split('\n').filter(Boolean)) { const job = JSON.parse(l); fs.writeFileSync(job.out, 'RIFF'); setImmediate(() => child.stdout.emit('data', `OK ${job.id}\n`)); }
  });
};
syncBuiltinESMExports();

function formFields(form) {
  const out = [];
  for (const [k, v] of form.entries()) out.push([k, typeof v === 'string' ? v : `${v.name};${v.type};${v.size}`]);
  return out;
}
const fakeFetch = async (url, opts = {}) => {
  if (!String(url).endsWith('/health')) {
    const ask = { url: String(url), headers: { ...(opts.headers || {}) } };
    if (opts.body instanceof FormData) ask.form = formFields(opts.body);
    else if (typeof opts.body === 'string') ask.json = JSON.parse(opts.body);
    seen.push({ web: ask });
  }
  return { ok: true, status: 200, json: async () => ({ text: ' heard ', message: { content: '"heard"' }, choices: [{ message: { content: 'heard' } }] }), text: async () => '', arrayBuffer: async () => new ArrayBuffer(4) };
};
globalThis.fetch = fakeFetch;

const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const stt = await load('src/stt.js');
const tts = await load('src/tts.js');
const talk = await load('src/talk.js');
const hearing = await load('src/hearing.js');

const WAV = Buffer.from('RIFF0000WAVEfmt test-wave-bytes');
const merged = (c) => ({ ...cases.base, ...c.cfg });
const out = { hear: {}, say: {}, xai: {}, words: [], names: [], clean: [] };

for (const c of cases.hear) {
  seen = [];
  const cfg = merged(c);
  const ears = new hearing.Ears(cfg, { resolve: () => ({ gguf: path.join(root, 'ears', 'gemma-4-E4B-it-Q4_0.gguf'), mmproj: path.join(root, 'ears', 'mmproj-gemma-4-E4B-it-Q8_0.gguf') }), spawnFn: cp.spawn, fetchFn: fakeFetch });
  let r = {};
  try { r.text = await stt.transcribe(cfg, WAV, { ears, platform: 'linux' }); } catch (e) { r.error = e.message; }
  ears.stop();
  clearInterval(ears.timer);
  out.hear[c.name] = { ...r, seen };
}
for (const c of cases.say) {
  seen = [];
  tts.stopVoices();
  const cfg = merged(c);
  let r = {};
  try { const wav = await tts.say(cfg, c.text, { voice: c.voice || '' }); r.bytes = wav.length; } catch (e) { r.error = e.message; }
  out.say[c.name] = { ...r, seen };
}
tts.stopVoices();
for (const c of cases.xai) {
  seen = [];
  let r = {};
  try {
    if (c.hear) r.text = await talk.xaiHear(WAV, { key: 'xai-test', language: c.language, fetchImpl: fakeFetch });
    else r.bytes = (await talk.xaiSay(c.say, { key: 'xai-test', voice: c.voice, language: c.language, fetchImpl: fakeFetch })).length;
  } catch (e) { r.error = e.message; }
  out.xai[c.name] = { ...r, seen };
}
out.words = cases.words.map((w) => tts.speakable(w));
out.names = cases.names.map((n) => tts.netVoiceFor(n.cfg, n.name));
out.clean = cases.clean.map((s) => stt.clean(s));
fs.writeFileSync(outFile, JSON.stringify(out, null, 2));
process.exit(0);

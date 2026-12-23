// Records the llama-server command line Bob's Node brain builds, for tests/engine_args.rs.
//
//   node node-args.mjs <bob app folder> <cases.json> <out.json>
//
// cases.json is written by engine_args.rs (fixture folders and paths already filled in). For each case this makes
// Bob's own LlamaCpp (src/llamacpp.js) with the case's settings, puts in the case's facts about the computer (free and
// total RAM, processors, what the engine's --help offers, GUPPI's calibration and speeds) through the hooks Bob's own
// tests use, and runs the real startEngineNow. child_process.spawn is wrapped so the program, arguments and
// environment the engine would get are recorded; the process started instead is Bob's own fake llama-server
// (test/mock-llama-server.js), so the whole start, /health wait and stop run as they do in Bob. No model is loaded.
// Environment: only the keys Bob adds or changes are recorded (the harness is started with a small fixed environment).
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import cp from 'node:child_process';
import { syncBuiltinESMExports } from 'node:module';
import { pathToFileURL } from 'node:url';

const [app, casesFile, outFile] = process.argv.slice(2);
const cases = JSON.parse(fs.readFileSync(casesFile, 'utf8').replace(/^﻿/, ''));
const mock = path.join(app, 'test', 'mock-llama-server.js');

// The spawn wrapper: record, then start the fake server with the same arguments.
const realSpawn = cp.spawn;
let seen = null;
cp.spawn = (exe, args, opts = {}) => {
  const env = opts.env || process.env;
  const added = {};
  for (const [k, v] of Object.entries(env)) if (process.env[k] !== v) added[k] = v;
  seen = { exe, args: [...args], env: added };
  return realSpawn(process.execPath, [mock, ...args], { ...opts, env: { ...env } });
};
// The computer's processors and memory, per case (os is read at call time by Bob's helpers).
let cpus = [], freeMem = 0, totalMem = 0;
os.cpus = () => cpus;
os.freemem = () => freeMem;
os.totalmem = () => totalMem;
syncBuiltinESMExports();

const { LlamaCpp } = await import(pathToFileURL(path.join(app, 'src', 'llamacpp.js')).href);
const { pickLlamaExe } = await import(pathToFileURL(path.join(app, 'src', 'config.js')).href);

const out = { starts: {}, exes: {} };
for (const c of cases.starts) {
  const f = c.facts || {};
  cpus = Array.from({ length: f.cpus || 8 }, () => ({ model: f.cpuModel || 'Test CPU', speed: 0, times: {} }));
  freeMem = f.freeRam; totalMem = f.totalRam;
  fs.mkdirSync(c.cfg.dataDir, { recursive: true });
  const e = new LlamaCpp(c.cfg);
  e.freeRam = () => f.freeRam;
  e.totalRam = () => f.totalRam;
  e.kvCaps = () => ({ exe: e.exePath(), has: false, tiers: false, q2: false, sink: false, ...(f.kv || {}) });
  e.guppiProfile = () => f.guppiProfile || null;
  e.condSpeedsFor = () => f.speeds || undefined;
  e.recentPrompts = f.recentPrompts || [];
  e.careData.apuFit = f.apuFit || {}; // built-in graphics: what each brain may use after running out of memory before
  e.portCheck = async () => true; // the port the case names is used as it is
  seen = null;
  let error = '';
  try {
    await e.startEngineNow(c.model, undefined, { ctx: c.ctx, cpu: c.cpu === true, roomChecked: true });
  } catch (err) { error = String(err.message || err); }
  await e.stopServer().catch(() => {});
  clearInterval(e.idleTimer);
  out.starts[c.name] = seen ? { exe: seen.exe, args: seen.args, env: seen.env, ...(error ? { error } : {}) } : { error };
}
for (const c of cases.exes || []) {
  const have = new Set(c.exists || []);
  out.exes[c.name] = pickLlamaExe(c.configured || '', c.agentDir, { brainEngine: c.brainEngine, platform: c.platform || 'linux', exists: (p) => have.has(p) });
}
fs.writeFileSync(outFile, JSON.stringify(out, null, 2));
process.exit(0);

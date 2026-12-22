// Records what Bob's Node brain starts and sends to paint, for tests/painter_args.rs.
//
//   node node-painter.mjs <bob app folder> <cases.json> <out.json>
//
// cases.json is written by painter_args.rs (the fixture folder already filled in). For each case Bob's own sd-cli
// route (src/painter.js paint) runs with child_process.spawn replaced by a stand-in that records the program and its
// arguments and writes a small PNG or WebM header where the picture would go; sd-server's start-up arguments and its
// request body come from src/painter-server.js (PainterServer serverExe, buildArgs and requestFor), called directly.
// Nothing is started, nothing leaves the computer and no model is loaded. The day, the random id and the seed are
// fixed: 2026-01-02, 0a1b2c3d-..., Math.random() = 0.5.
import fs from 'node:fs';
import path from 'node:path';
import cp from 'node:child_process';
import crypto from 'node:crypto';
import { EventEmitter } from 'node:events';
import { syncBuiltinESMExports } from 'node:module';
import { pathToFileURL } from 'node:url';

const [app, casesFile, outFile] = process.argv.slice(2);
const cases = JSON.parse(fs.readFileSync(casesFile, 'utf8').replace(/^﻿/, ''));

crypto.randomUUID = () => '0a1b2c3d-1111-4222-8333-444455556666';
Math.random = () => 0.5;
Date.prototype.toISOString = function () { return '2026-01-02T03:04:05.000Z'; };

let seen = null;
cp.spawn = (exe, args) => {
  seen = { exe, args: [...args] };
  const out = args[args.indexOf('-o') + 1];
  const video = args.includes('vid_gen');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, video ? Buffer.from('1a45dfa30000', 'hex') : Buffer.from('89504e470d0a1a0a0000', 'hex'));
  const child = new EventEmitter();
  child.stdout = new EventEmitter();
  child.stderr = new EventEmitter();
  child.kill = () => true;
  setImmediate(() => child.emit('close', 0));
  return child;
};
syncBuiltinESMExports();

const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
const painter = await load('src/painter.js');
const { PainterServer } = await load('src/painter-server.js');
const tuning = await load('src/tuning.js');

const merged = (c) => ({ ...cases.base, ...c.cfg });
const tryIt = (f) => { try { return f(); } catch (e) { return { error: e.message }; } };
const flagsOut = (f) => ({ extra: f.extra, clipOnCpu: Boolean(f.clipOnCpu), size: f.size, fit: f.fit });

const out = { paint: {}, flags: [], available: [], frames: [], outputs: [] };
for (const c of cases.paint) {
  const cfg = merged(c);
  if (c.broken) tuning.pictureFitFailed(); else tuning.pictureFitReset();
  const r = {};
  if (!c.noCli) {
    seen = null;
    // Every case's picture has the same name: start each in an empty folder.
    fs.rmSync(cfg.painterDir, { recursive: true, force: true });
    try {
      const made = await painter.paint(cfg, c.kind, c.ask, {});
      r.cli = { ...seen, file: made.file };
    } catch (e) { r.cli = { error: e.message }; }
  }
  const srv = new PainterServer(cfg, { fetchImpl: async () => { throw new Error('no web in tests'); }, vramOf: async () => 0, freeVram: async () => null, freeRam: () => 0 });
  r.serverExe = srv.serverExe();
  r.server = tryIt(() => srv.buildArgs(c.kind, cases.port));
  r.flags = flagsOut(tuning.paintFlags(cfg, c.kind, cfg.painter.sdcpp[c.kind]));
  if (cfg.painter.sdcpp[c.kind] && !r.server.error) r.request = srv.requestFor(c.kind, c.ask);
  out.paint[c.name] = r;
}
for (const f of cases.flags) {
  if (f.broken) tuning.pictureFitFailed(); else tuning.pictureFitReset();
  out.flags.push(flagsOut(tuning.paintFlags(f.cfg, f.kind, f.spec || {}, { gb: f.gb, files: f.files })));
}
tuning.pictureFitReset();
for (const a of cases.available) out.available.push(painter.paintingAvailable(a.cfg, a.kind));
for (const f of cases.frames) out.frames.push(painter.framesFor(f.spec, f.seconds));
fs.mkdirSync(path.join(cases.root, 'made'), { recursive: true });
cases.outputs.forEach((o, i) => {
  const f = path.join(cases.root, 'made', `out-${i}`);
  fs.writeFileSync(f, Buffer.from(o.hex, 'hex'));
  out.outputs.push(painter.checkOutput(f, o.kind));
});
fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
// The PainterServer module may keep timers; nothing is left to wait for.
process.exit(0);

// Loaded into Bob's brain by the prompt recorder (node --import), so his prompts never carry the real computer's
// readings:
// - The clock. Bob reads the time for his prompts with `new Date()` (brain.js now()), so `new Date()` with no
//   arguments reads the frozen time in LS_CLOCK_FILE (milliseconds since 1970) instead of the computer's clock.
//   Date.now() runs at the real pace but starts from the frozen time (so a day Bob writes from it, like the date on a
//   memory line, is the recording's day, not the day it was recorded), and dates made from a value are left alone,
//   so timers and waits behave as usual. The fake
//   model server may move the frozen time on (LS_CLOCK_STEP_MS), which shows whether a prompt reads the time once per
//   turn or on every step.
// - The memory. The "Right now" line names the RAM in use (brain-words.js realState): os.totalmem and os.freemem
//   answer LS_RAM_TOTAL and LS_RAM_FREE (bytes). BOB_FREE_MEM_GB, Bob's own test key, is set to match by record.mjs.
// - The hardware, for a case that names it (`hardware` in cases.json: the model shop's card for something to
//   download). LS_NO_GPU: no graphics card (nvidia-smi, lspci, PowerShell and sysctl answer nothing); LS_DISK_FREE:
//   the bytes free on every disk (fs.statfsSync).
import fs from 'node:fs';
import os from 'node:os';
import cp from 'node:child_process';
import { syncBuiltinESMExports } from 'node:module';

const file = process.env.LS_CLOCK_FILE;
const Real = Date;
const frozen = () => { try { return Number(fs.readFileSync(file, 'utf8')); } catch { return Real.now(); } };
const offset = file ? frozen() - Real.now() : 0;
class FrozenDate extends Real {
  constructor(...a) { if (a.length) super(...a); else super(frozen()); }
  static now() { return Real.now() + offset; }
}
if (file) globalThis.Date = FrozenDate;

if (process.env.LS_RAM_TOTAL) {
  os.totalmem = () => Number(process.env.LS_RAM_TOTAL);
  os.freemem = () => Number(process.env.LS_RAM_FREE);
  syncBuiltinESMExports();
}

if (process.env.LS_NO_GPU) {
  const realExecFile = cp.execFile;
  const asks = new Set(['nvidia-smi', 'lspci', 'powershell.exe', 'sysctl']);
  cp.execFile = function (file, ...rest) {
    if (!asks.has(file)) return realExecFile.call(this, file, ...rest);
    const cb = rest.find((x) => typeof x === 'function');
    setImmediate(() => cb?.(new Error('no graphics card on the fake computer'), ''));
    return { kill() {}, on() {} };
  };
  syncBuiltinESMExports();
}
if (process.env.LS_DISK_FREE) {
  const free = Number(process.env.LS_DISK_FREE);
  fs.statfsSync = () => ({ type: 0, bsize: 1, blocks: free * 2, bfree: free, bavail: free, files: 0, ffree: 0 });
  syncBuiltinESMExports();
}

// The web, for a case that names one (`web` in cases.json, passed as LS_FAKE_WEB): every request to a host other than
// this computer is answered from the case's pages (address -> { status, headers, body }, or a list answered in turn,
// the last one again after that), and anything else gets a 404. Nothing reaches the internet. Each request is logged
// to LS_WEB_LOG (method, address and the headers sent), so a replay can check it asked the same.
if (process.env.LS_FAKE_WEB) {
  const pages = JSON.parse(process.env.LS_FAKE_WEB);
  const used = new Map();
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (input, opts = {}) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    const u = new URL(url);
    if (['127.0.0.1', 'localhost', '[::1]'].includes(u.hostname)) return realFetch(input, opts);
    if (opts.signal?.aborted) throw opts.signal.reason ?? new DOMException('This operation was aborted', 'AbortError');
    const headers = Object.entries(Object.fromEntries(new Headers(opts.headers || {}).entries())).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    if (process.env.LS_WEB_LOG) fs.appendFileSync(process.env.LS_WEB_LOG, `${JSON.stringify([opts.method || 'GET', u.href, headers])}\n`);
    let page = pages[u.href];
    if (Array.isArray(page)) { const i = used.get(u.href) || 0; used.set(u.href, i + 1); page = page[Math.min(i, page.length - 1)]; }
    page ||= { status: 404, headers: { 'content-type': 'text/plain' }, body: 'no such fake page' };
    if (page.throw) throw new TypeError(page.throw);
    const status = page.status || 200;
    const nullBody = [101, 204, 205, 304].includes(status) || (opts.method || 'GET') === 'HEAD';
    return new Response(nullBody ? null : (page.body ?? ''), { status, headers: page.headers || {} });
  };
}

// LibreOffice, for a case that uses the Office Hand (`office: true` in cases.json, LS_OFFICE_LOG): the real helper runs
// (office-uno.py through LibreOffice's Python), and each job is logged in order: the job Bob sent on standard input,
// what the helper printed, and the file it made (base64), so a replay can answer the same without LibreOffice.
if (process.env.LS_OFFICE_LOG) {
  const realSpawn = cp.spawn;
  cp.spawn = function (file, args, ...rest) {
    const child = realSpawn.call(this, file, args, ...rest);
    if (!Array.isArray(args) || !String(args[0] || '').endsWith('office-uno.py')) return child;
    let input = '', out = '';
    const end = child.stdin.end.bind(child.stdin);
    child.stdin.end = (d, ...more) => { input += d ?? ''; return end(d, ...more); };
    child.stdout.on('data', (d) => { out += d; });
    child.on('close', () => {
      let job = null;
      try { job = JSON.parse(input); } catch {}
      const made = [];
      for (const f of [job?.out].filter(Boolean)) { try { made.push({ path: f, base64: fs.readFileSync(f).toString('base64') }); } catch {} }
      fs.appendFileSync(process.env.LS_OFFICE_LOG, `${JSON.stringify({ job, out, made })}\n`);
    });
    return child;
  };
  syncBuiltinESMExports();
}

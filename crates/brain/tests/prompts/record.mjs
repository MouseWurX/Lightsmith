// The prompt recorder: what Bob's real Node brain sends to its model server, request by request, through a turn.
//
//   node crates/brain/tests/prompts/record.mjs <bob app folder> <out folder> [case name ...]
//
// For each case in cases.json: a fresh home in a temp folder (config.example.json with the case's settings, a fake
// model folder), Bob's brain started as parity.rs starts it (BOB_TEST=1, TZ=UTC, a dead Ollama address), with
// fake-pc.mjs loaded so `new Date()` reads a frozen time, and his own engine pointed at mock-model.mjs, which answers
// with the case's scripted replies (including tool calls) and logs every request body. The case's messages are sent
// through POST /api/chat one after another, each waiting for its turn's "done" event. Written to
// <out>/<case>.json: the case itself, and every request Bob sent, in order, with the temp folder written as <HOME>.
// Each turn also keeps what the chat window saw and what was saved (the agent loop's parity, tests/live.rs):
//   events  every event on /api/events that carries this turn's id, in order (ids and times as Node made them);
//   others  every event in the same span that carries no turn id (the queue's, status and brain events), in order;
//   saved   the chat file (inn/bob/sessions/<id>.json) as Bob wrote it once the turn was over;
//   older   the chat's older file (<id>.older.json), only when there is one: the messages trimmed off the chat.
// A seeded file given as { "hex": "..." } is written as those bytes (a Word file, a PDF, a SQLite database).
// <HOME> in a scripted reply (a tool call naming a file by its full path) is the temp folder too.
// A turn may answer the OK cards it raises (approve: true or false, or "all" or "today" for Allow all and Allow for
// today; with note: the words typed, as ask_user's pick;
// items: the steps ticked on a combined card, as [{ n }];
// POST /api/approve) and press Stop when an event of
// a given type first arrives (stopOn, POST /api/stop; stopDelayMs later, when given).
// A turn with post sends that route instead of a chat message (POST <post> with body; its answer kept as reply), waits
// for an event of type waitFor when given, and keeps the files named in look as they are afterwards (looked). With
// offer, the body's id is the last Set it up card's; with follow, the last job runs again and its "done" is waited for.
//
// A case with pictures: files seeded from base64 (pictures on the reference shelf, inn/references); a turn with refs
// attaches those shelf pictures to its message (POST /api/chat refs); vision: the brains that have a picture reader.
//
// A case with noFfmpeg: Bob's PATH leaves out every folder holding FFmpeg, so Save as offers to set it up, as it does
// on a computer without it (the Rust replay never has FFmpeg).
//
// A case with web: the pages a fake web answers with (fake-pc.mjs), so the web tools never reach the internet; every
// request Bob sent there is kept, in order, as webAsked ([method, address, headers]).
//
// Needs Node 20 or newer. Never reads the real computer's settings: the home, config and models are made here.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const [app, outDir, ...only] = process.argv.slice(2);
if (!app || !outDir) { console.error('usage: record.mjs <bob app folder> <out folder> [case ...]'); process.exit(2); }
const cases = JSON.parse(fs.readFileSync(path.join(here, 'cases.json'), 'utf8').replace(/\r\n/g, '\n'));
fs.mkdirSync(outDir, { recursive: true });

const freePort = () => new Promise((ok) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => ok(p)); }); });
// The fake computer's memory (fake-pc.mjs): 32 GiB, 20 GiB of it free.
const RAM_TOTAL = 32 * 1024 ** 3, RAM_FREE = 20 * 1024 ** 3;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// The whole value with every copy of the temp folder written as <HOME> (either slash, JSON-escaped, or in a link).
// The whole value with every copy of the temp folder written as <HOME> (either slash, and JSON-escaped).
function scrub(v, root) {
  if (typeof v === 'string') return v.split(root).join('<HOME>').split(root.replaceAll('\\', '\\\\')).join('<HOME>').split(encodeURIComponent(root)).join('<HOME>');
  if (Array.isArray(v)) return v.map((x) => scrub(x, root));
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, scrub(x, root)]));
  return v;
}

// A model in an Ollama-style models folder (as Bob's test/run-llamacpp-test.js makes them): Bob's engine finds the file
// there and starts the fake server on it.
// eyes: the model also has a picture reader (a projector layer, as Ollama keeps a vision model's mmproj).
function addModel(models, name, hex, eyes = false) {
  const [n, tag] = name.split(':');
  const dir = path.join(models, 'manifests', 'registry.ollama.ai', 'library', n);
  fs.mkdirSync(dir, { recursive: true });
  fs.mkdirSync(path.join(models, 'blobs'), { recursive: true });
  fs.writeFileSync(path.join(models, 'blobs', `sha256-${hex}`), 'GGUF');
  const layers = [{ mediaType: 'application/vnd.ollama.image.model', digest: `sha256:${hex}` }];
  if (eyes) { fs.writeFileSync(path.join(models, 'blobs', `sha256-${hex}ee`), 'GGUF'); layers.push({ mediaType: 'application/vnd.ollama.image.projector', digest: `sha256:${hex}ee` }); }
  fs.writeFileSync(path.join(dir, tag || 'latest'), JSON.stringify({ layers }));
}

// A stand-in ACE-Step API (acestep-api): /release_task starts task "song-1", /query_result says it is done with one
// file, and that file is a tiny WAV. The same answers as tests/live.rs's fake_ace.
const TINY_WAV = Buffer.from('RIFF\x24\x00\x00\x00WAVEfmt ', 'latin1'); // a WAV's first 16 bytes is all a test needs
function fakeAce() {
  return new Promise((ok) => {
    const server = http.createServer((req, res) => {
      let body = '';
      req.on('data', (d) => { body += d; });
      req.on('end', () => {
        const json = (v) => { res.writeHead(200, { 'content-type': 'application/json' }); res.end(JSON.stringify(v)); };
        if (req.method === 'POST' && req.url === '/release_task') return json({ data: { task_id: 'song-1', status: 'queued' }, code: 200, error: null });
        if (req.method === 'POST' && req.url === '/query_result') return json({ data: [{ task_id: 'song-1', status: 1, result: JSON.stringify([{ file: '/v1/audio?path=song-1.wav' }]) }], code: 200, error: null });
        if (req.method === 'GET' && req.url.startsWith('/v1/audio')) { res.writeHead(200, { 'content-type': 'audio/wav' }); return res.end(TINY_WAV); }
        res.writeHead(404); res.end();
      });
    });
    server.listen(0, '127.0.0.1', () => ok({ server, url: `http://127.0.0.1:${server.address().port}` }));
  });
}

async function recordCase(name, c) {
  let ace = null;
  const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'ls-prompts-')));
  try {
    const models = path.join(tmp, 'models');
    // Settings may name <HOME> (the temp folder), <NODE> (this Node) and <FAKE> (this folder, for the stand-in
    // painter and sound programs: fake-sd.mjs, fake-sfx.mjs), so a case can run a "program" on any system.
    const esc = (p) => JSON.stringify(p).slice(1, -1);
    // <ACE>: a stand-in ACE-Step music server on this computer (fakeAce below), for a case that makes a song.
    const aceAt = JSON.stringify(c.settings || {}).includes('<ACE>') ? await fakeAce() : null;
    if (aceAt) ace = aceAt.server;
    const settings = JSON.parse(JSON.stringify(c.settings || {}).split('<ACE>').join(aceAt?.url || '').split('<HOME>').join(esc(tmp)).split('<NODE>').join(esc(process.execPath)).split('<FAKE>').join(esc(here)));
    // The session brains (Quick, Gaming, ...) get files too, so a case can run on one.
    const brains = [...new Set([...Object.values(settings.models || {}), ...Object.values(settings.sessionBrains || {})].filter((m) => typeof m === 'string' && m))];
    brains.forEach((m, i) => addModel(models, m, `${(i + 1).toString(16).padStart(3, '0')}abc`, (c.vision || []).includes(m)));
    const example = JSON.parse(fs.readFileSync(path.join(app, 'config.example.json'), 'utf8'));
    const enginePort = await freePort();
    const cfg = { ...example, ...settings };
    cfg.llamacpp = { ...example.llamacpp, ...(settings.llamacpp || {}), exe: process.execPath, preArgs: [path.join(here, 'mock-model.mjs')], ollamaModelsDir: models, port: enginePort };
    fs.writeFileSync(path.join(tmp, 'config.json'), JSON.stringify(cfg, null, 2));
    const home = path.join(tmp, 'home');
    fs.mkdirSync(path.join(home, 'inn', 'bob'), { recursive: true });
    for (const [rel, body] of Object.entries(c.files || {})) {
      const f = path.join(home, ...rel.split('/'));
      fs.mkdirSync(path.dirname(f), { recursive: true });
      // <HOME> in a seeded file is the temp folder (a list that names a file by its full path). { base64 } or { hex }
      // alone is a binary file (a picture, a document, a database), written as its bytes.
      const one = body && typeof body === 'object' && Object.keys(body).length === 1;
      const bin = one && typeof body.base64 === 'string';
      if (one && typeof body.hex === 'string') fs.writeFileSync(f, Buffer.from(body.hex, 'hex'));
      else fs.writeFileSync(f, bin ? Buffer.from(body.base64, 'base64') : (typeof body === 'string' ? body : JSON.stringify(body, null, 2)).split('<HOME>').join(tmp));
      // Dated at the case's clock, so a replay can date them the same (list_folder shows each file's day).
      // filesAt: an older day for the seeded files (Tidy leaves files from the last two minutes alone).
      // fileTimes: a day of its own for one file (list_folder sorted by newest).
      const at = new Date(Date.parse(c.fileTimes?.[rel] || c.filesAt || c.clock || cases.clock));
      fs.utimesSync(f, at, at);
    }
    // pictures: files seeded from base64 (a picture on the reference shelf), dated as the other seeded files.
    for (const [rel, b64] of Object.entries(c.pictures || {})) {
      const f = path.join(home, ...rel.split('/'));
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, Buffer.from(b64, 'base64'));
      const at = new Date(Date.parse(c.filesAt || c.clock || cases.clock));
      fs.utimesSync(f, at, at);
    }
    const log = path.join(tmp, 'requests.jsonl');
    const webLog = path.join(tmp, 'web.jsonl');
    const officeLog = path.join(tmp, 'office.jsonl');
    const clock = path.join(tmp, 'clock');
    fs.writeFileSync(clock, String(Date.parse(c.clock || cases.clock)));
    const port = await freePort();
    const bob = spawn(process.execPath, ['--import', path.join(here, 'fake-pc.mjs'), path.join(app, 'src', 'server.js')], {
      env: {
        PATH: c.noFfmpeg ? String(process.env.PATH || '').split(path.delimiter).filter((d) => !['ffmpeg', 'ffmpeg.exe'].some((x) => fs.existsSync(path.join(d, x)))).join(path.delimiter) : process.env.PATH, SYSTEMROOT: process.env.SYSTEMROOT || '', BOB_TEST: '1', TZ: 'UTC', HOME: home, USERPROFILE: home,
        BOB_CONFIG: path.join(tmp, 'config.json'), BOB_AGENT_DIR: home, BOB_OLLAMA_URL: 'http://127.0.0.1:9', BOB_PORT: String(port),
        LS_PROMPT_LOG: log, LS_MOCK_REPLIES: JSON.stringify(c.replies || []).split('<HOME>').join(JSON.stringify(tmp).slice(1, -1)), LS_CLOCK_FILE: clock, LS_CLOCK_STEP_MS: String(c.clockStepMs || 0), LS_RAM_TOTAL: String(RAM_TOTAL), LS_RAM_FREE: String(RAM_FREE), BOB_FREE_MEM_GB: String(RAM_FREE / 1024 ** 3),
        ...(c.hardware ? { LS_NO_GPU: '1', LS_DISK_FREE: String(Math.round(c.hardware.freeGB * 1e9)) } : {}),
        ...(c.web ? { LS_FAKE_WEB: JSON.stringify(c.web), LS_WEB_LOG: webLog } : {}),
        ...(c.office ? { LS_OFFICE_LOG: officeLog } : {}),
        // keys: stand-in service keys (never real ones) for a case that switches on a cloud helper.
        ...(c.keys || {})
      },
      stdio: ['ignore', 'pipe', process.env.LS_VERBOSE ? 'inherit' : 'ignore']
    });
    let said = '';
    await new Promise((ok, no) => {
      bob.stdout.on('data', (d) => { said += d; if (said.includes('open for business')) ok(); });
      bob.on('exit', (code) => no(new Error(`Bob's brain stopped (${code}): ${said.slice(0, 400)}`)));
    });
    const base = `http://127.0.0.1:${port}`;
    const events = [];
    const stop = new AbortController();
    (async () => {
      const res = await fetch(`${base}/api/events`, { signal: stop.signal, headers: { 'x-bob': '1' } });
      let buf = '';
      for await (const chunk of res.body) {
        buf += Buffer.from(chunk).toString();
        let i;
        while ((i = buf.indexOf('\n\n')) >= 0) {
          const line = buf.slice(0, i).split('\n').find((l) => l.startsWith('data: '));
          buf = buf.slice(i + 2);
          if (line) { try { events.push(JSON.parse(line.slice(6))); } catch {} }
        }
      }
    })().catch(() => {});
    await sleep(200);
    const opened = events.length; // the frames /api/events opens with (Bob's state, waiting cards)
    const turns = [];
    const session = c.session || 'main';
    const chatFile = path.join(home, 'inn', 'bob', 'sessions', `${session.replace(/[^a-zA-Z0-9-]/g, '')}.json`);
    const readChat = () => { try { return JSON.parse(fs.readFileSync(chatFile, 'utf8').replace(/^﻿/, '')); } catch { return []; } };
    // turn-changes.js records: each with its files (file, existed, tool, whether a copy was kept, too big, the hash after).
    const changesDir = path.join(home, 'inn', 'bob', 'turn-changes');
    const readChanges = () => { try { return fs.readdirSync(changesDir).filter((n) => n.endsWith('.json')).sort().map((n) => { const r = JSON.parse(fs.readFileSync(path.join(changesDir, n), 'utf8')); return { name: n, sessionId: r.sessionId, askId: r.askId, jobId: r.jobId, bytes: r.bytes, files: r.files.map((f) => ({ file: f.file, existed: f.existed, tool: f.tool, blob: Boolean(f.blob), ...(f.tooBig ? { tooBig: true } : {}), after: f.after === undefined ? 'unset' : f.after })) }; }); } catch { return []; } };
    const logged = () => { try { return fs.readFileSync(log, 'utf8').split('\n').filter(Boolean).length; } catch { return 0; } };
    const chats = [];
    const firstRequest = [];
    try {
      let lastId = null;
      for (const t of c.turns) {
        chats.push(readChat());
        firstRequest.push(logged());
        // startup: a job queue.json held from an earlier run, which Bob picks up by himself 1.5 s after he starts (as the
        // first turn, its events count from the first one after the frames the stream opens with).
        const from = t.startup && !turns.length ? opened : events.length;
        const post = (p, b) => fetch(`${base}${p}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-bob': '1', origin: base }, body: JSON.stringify(b) });
        // What a POST answered: the chat route's JSON, or { status, body } for the Tasks buttons.
        const act = async (a, jobId) => {
          if (typeof a.chat === 'string') return (await post('/api/chat', { sessionId: session, text: a.chat, effort: 'low' })).json();
          const r = await post(`/api/queue/${a.queue}`, { id: jobId });
          return { status: r.status, body: await r.json() };
        };
        // follow: the turn is the last job running again (resumed by words, a Tasks button or its own timer), so its
        // events carry the earlier turn's id. A turn with text sends it first (its answer is kept as reply); one with
        // queue presses that Tasks button on the last job.
        let id, reply;
        if (t.post) {
          // post: a route that asks the brain outside a turn (POST /api/hk/run, /api/chat/compact), with its body. Its
          // answer is kept as { status, body }; waitFor: an event type that says the work behind it is over.
          // offer: the body's id is the last Set it up card's (POST /api/setup/answer); follow: the last job runs again.
          const b = { ...(t.body || {}) };
          if (t.offer) b.id = [...events].reverse().find((e) => e.type === 'offer-setup')?.id || '';
          const r = await post(t.post, b);
          reply = { status: r.status, body: await r.json() };
          if (t.follow) id = lastId;
          const deadline = Date.now() + 60000;
          while (t.waitFor && !events.slice(from).some((e) => e.type === t.waitFor)) {
            if (Date.now() > deadline) throw new Error(`${name}: no "${t.waitFor}" after ${t.post}`);
            await sleep(50);
          }
        } else if (t.startup) {
          const deadline = Date.now() + 30000;
          const taken = new Set(turns.map((x) => x.events[0]?.turnId));
          for (;;) {
            id = events.find((e) => e.type === 'start' && !taken.has(e.turnId))?.turnId;
            if (id) break;
            if (Date.now() > deadline) throw new Error(`${name}: no job picked up from queue.json`);
            await sleep(50);
          }
        } else if (t.follow) {
          if (typeof t.text === 'string') reply = await act({ chat: t.text });
          else if (t.queue) reply = await act({ queue: t.queue }, lastId);
          id = lastId;
        } else {
          const r = await post('/api/chat', { sessionId: session, ...Object.fromEntries(Object.entries(t).filter(([k]) => ['text', 'effort', 'refs', 'redo'].includes(k))) });
          const body = await r.json();
          id = body.turnId;
          // A message the app acted on itself (stop and wait words): no job, no turn. Its answer is kept.
          if (!id) reply = body;
        }
        const deadline = Date.now() + 60000;
        let mine = [];
        const answered = new Set();
        let stopped = false;
        const during = (t.during || []).map((d) => ({ ...d, sent: false }));
        const duringReplies = [];
        for (;;) {
          if (!id) { await sleep(t.settleMs || 600); break; }
          mine = events.slice(from).filter((e) => e.turnId === id);
          if (t.stopOn && !stopped && mine.some((e) => e.type === t.stopOn)) { stopped = true; if (t.stopDelayMs) await sleep(t.stopDelayMs); await post('/api/stop', {}); }
          // on: an event type of this turn, or "brain-ready": Bob's status line says he is thinking on a loaded brain (the
          // request is about to go out).
          const seen = (d) => (d.on === 'brain-ready' ? events.slice(from).some((e) => e.type === 'status' && e.state === 'thinking' && e.model) : mine.some((e) => e.type === d.on));
          for (const d of during) if (!d.sent && seen(d)) { d.sent = true; if (d.delayMs) await sleep(d.delayMs); duringReplies.push(await act(d, id)); }
          for (const e of mine) if (e.type === 'approval' && !answered.has(e.id) && (typeof t.approve === 'boolean' || typeof t.approve === 'string') && !stopped) { answered.add(e.id); await post('/api/approve', { id: e.id, allow: t.approve, ...(typeof t.note === 'string' ? { note: t.note } : {}), ...(Array.isArray(t.items) ? { items: t.items } : {}) }); }
          if (mine.some((e) => e.type === 'done')) break;
          if (Date.now() > deadline) throw new Error(`${name}: no "done" for "${t.text}"`);
          await sleep(50);
        }
        if (id) lastId = id;
        const errors = mine.filter((e) => e.type === 'error').map((e) => e.text);
        await sleep(300); // the turn's after-work (saving the chat, settling) is done before the next message
        mine = id ? events.slice(from).filter((e) => e.turnId === id) : [];
        // The queue's and the engine's events in the same span (queue, status, brain, busy-note): they carry no turn id.
        const others = events.slice(from).filter((e) => e.turnId === undefined);
        let saved = null;
        try { saved = JSON.parse(fs.readFileSync(chatFile, 'utf8').replace(/^\uFEFF/, '')); } catch {}
        let older;
        try { older = JSON.parse(fs.readFileSync(chatFile.replace(/\.json$/, '.older.json'), 'utf8').replace(/^\uFEFF/, '')); } catch {}
        // The Undo records (turn-changes.js) as they are after the turn.
        const changes = readChanges();
        let undo;
        if (t.undo !== undefined) {
          // Undo of an earlier turn (its number): POST /api/turn-undo with that turn's ask id, then which asks still have
          // changes, and the files named in undoFiles as they are afterwards.
          const askOf = (n) => turns[n]?.events.find((e) => e.type === 'asked')?.id;
          const r = await post('/api/turn-undo', { sessionId: session, askId: askOf(t.undo) || '' });
          const u = await fetch(`${base}/api/turn-changes?session=${encodeURIComponent(session)}`, { headers: { 'x-bob': '1' } });
          undo = { status: r.status, body: await r.json(), asks: (await u.json()).asks, files: Object.fromEntries((t.undoFiles || []).map((f) => [f, (() => { try { return fs.readFileSync(path.join(home, ...f.split('/')), 'utf8'); } catch { return null; } })()])) };
        }
        // look: files (under the home) as they are after the turn, null when there is none.
        const looked = t.look ? Object.fromEntries(t.look.map((f) => [f, (() => { try { return fs.readFileSync(path.join(home, ...f.split('/')), 'utf8'); } catch { return null; } })()])) : undefined;
        turns.push({ ...t, ...(looked ? { looked } : {}), final: mine.filter((e) => e.type === 'final').map((e) => e.text).pop() ?? null, ...(errors.length ? { errors } : {}), ...(reply !== undefined ? { reply } : {}), ...(duringReplies.length ? { duringReplies } : {}), events: mine, others, saved, ...(older ? { older } : {}), changes, ...(undo ? { undoResult: undo } : {}) });
      }
      chats.push(readChat());
    } finally {
      stop.abort();
      bob.kill();
      await new Promise((r) => bob.once('exit', r).once('error', r));
    }
    // Each body exactly as Node wrote it: parsed here, and checked to write back to the same bytes, so the golden file
    // can keep it readable and the Rust test can still compare bytes (serde_json writes JSON the way JSON.stringify does).
    const lines = fs.existsSync(log) ? fs.readFileSync(log, 'utf8').replace(/\r\n/g, '\n').split('\n').filter(Boolean) : [];
    const requests = lines.map((l, i) => {
      const { raw } = JSON.parse(l);
      const body = JSON.parse(raw);
      if (JSON.stringify(body) !== raw) throw new Error(`${name}: request ${i + 1} doesn't write back to the same bytes`);
      return { turn: firstRequest.filter((n) => n <= i).length - 1, body };
    });
    // The chats keep only what the brain is sent (role, content, tool calls, tool names and ids, hidden) and the pictures
    // a message attached (refs: shelf ids, the same every run), so ids and
    // times, which change every run, stay out of the golden file.
    const keepMsg = (m) => Object.fromEntries(Object.entries(m).filter(([k]) => ['role', 'content', 'tool_calls', 'tool_name', 'tool_call_id', 'hidden', 'text', 'moot', 'step', 'refs'].includes(k)));
    // homeLen: the temp folder's length, so a replay can use a home of the same length (a step's size counts its text).
    const webAsked = c.web && fs.existsSync(webLog) ? fs.readFileSync(webLog, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : undefined;
    // officeRan: each LibreOffice job in order (fake-pc.mjs), so a replay answers the same without LibreOffice.
    const officeRan = c.office && fs.existsSync(officeLog) ? fs.readFileSync(officeLog, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : undefined;
    const out = { ...scrub({ case: name, ...c, turns, chats: chats.map((list) => list.map(keepMsg)), requests, ...(webAsked ? { webAsked } : {}), ...(officeRan ? { officeRan } : {}) }, tmp), homeLen: tmp.length };
    fs.writeFileSync(path.join(outDir, `${name}.json`), JSON.stringify(out, null, 2) + '\n');
    console.log(`${name}: ${requests.length} request(s)`);
  } finally {
    ace?.close();
    await sleep(100);
    try { fs.rmSync(tmp, { recursive: true, force: true }); } catch {}
  }
}

for (const [name, c] of Object.entries(cases.cases)) {
  if (only.length && !only.includes(name)) continue;
  await recordCase(name, c);
}

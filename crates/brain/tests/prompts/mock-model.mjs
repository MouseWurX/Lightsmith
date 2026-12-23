// A fake llama-server for the prompt recorder (crates/brain/tests/prompts/record.mjs). Bob starts it as his own engine
// (llamacpp.exe = node, preArgs = this file), exactly as Bob's test/mock-llama-server.js is started.
//
// Every POST body it receives is appended, whole and unchanged, to LS_PROMPT_LOG (one JSON line per request:
// { path, body }). Replies to /v1/chat/completions come in order from LS_MOCK_REPLIES (a JSON array; each item is
// { content } or { tool_calls: [{ name, arguments }] }); when the list runs out it answers "All done.". A priming
// request (stream false, max_tokens 1) is answered with one word and takes no scripted reply. A reply with delayMs is
// sent that long after the request came in (a slow model server that is still healthy: /health answers at once).
import fs from 'node:fs';
import http from 'node:http';

const argv = process.argv.slice(2);
const arg = (f) => argv[argv.indexOf(f) + 1];
const port = Number(arg('--port'));
const ctx = Number(arg('-c')) || 0;
const log = process.env.LS_PROMPT_LOG;
const replies = JSON.parse(process.env.LS_MOCK_REPLIES || '[]');
// The script is shared by every server this test starts (a reload starts a new one): the count lives in a file.
const countFile = `${log}.count`;
const next = () => {
  let n = 0;
  try { n = Number(fs.readFileSync(countFile, 'utf8')) || 0; } catch {}
  fs.writeFileSync(countFile, String(n + 1));
  return replies[n] || { content: 'All done.' };
};

http.createServer(async (req, res) => {
  let body = '';
  for await (const c of req) body += c;
  if (req.method === 'POST' && log && req.url === '/v1/chat/completions') fs.appendFileSync(log, JSON.stringify({ raw: body }) + '\n');
  const json = (o, status = 200) => { res.writeHead(status, { 'content-type': 'application/json' }); res.end(JSON.stringify(o)); };
  if (req.url === '/health') return json({ status: 'ok' });
  if (req.url === '/props') return json({ default_generation_settings: { n_ctx: ctx } });
  if (req.url === '/tokenize') return json({ tokens: Array.from({ length: Math.ceil(JSON.parse(body || '{}').content?.length / 4 || 0) }, () => 1) });
  if (req.url === '/v1/chat/completions') {
    const j = JSON.parse(body);
    if (j.stream === false) return json({ choices: [{ message: { role: 'assistant', content: 'ok' }, finish_reason: 'stop' }] });
    const r = next();
    // The clock moves on with every answer (fake-pc.mjs), so a prompt that read the time on each step would show it.
    const clock = process.env.LS_CLOCK_FILE, stepMs = Number(process.env.LS_CLOCK_STEP_MS) || 0;
    if (clock && stepMs) fs.writeFileSync(clock, String(Number(fs.readFileSync(clock, 'utf8')) + stepMs));
    if (r.delayMs) await new Promise((ok) => setTimeout(ok, r.delayMs));
    if (res.destroyed || req.socket.destroyed) return;
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    const send = (o) => res.write(`data: ${JSON.stringify(o)}\n\n`);
    if (r.tool_calls) r.tool_calls.forEach((c, index) => send({ choices: [{ delta: { tool_calls: [{ index, id: c.id || `mock_${index}`, type: 'function', function: { name: c.name, arguments: JSON.stringify(c.arguments || {}) } }] } }] }));
    else for (const w of String(r.content || '').split(/(?<= )/)) send({ choices: [{ delta: { content: w } }] });
    send({ choices: [{ delta: {}, finish_reason: r.tool_calls ? 'tool_calls' : 'stop' }], timings: { prompt_n: 10, cache_n: 0, predicted_n: 5, predicted_per_second: 50, prompt_per_second: 500 } });
    res.write('data: [DONE]\n\n');
    return res.end();
  }
  res.writeHead(404); res.end();
}).listen(port, '127.0.0.1');

// A fake of Bob's brain for bob-core's twin tests (tests/twin.rs): plain Node http, like src/server.js, with the same
// habits (its send() headers, POSTs refused without x-bob, an event stream written as it happens, a 404 as JSON), so
// what bob-core passes through can be compared with what comes straight from it. It reads nothing on the computer and
// listens on a free port on 127.0.0.1, printed as the first line: "PORT <n>".
import http from 'node:http';
import crypto from 'node:crypto';

const send = (res, code, body, type = 'application/json', extra = {}) => {
  res.writeHead(code, { 'content-type': type, 'cache-control': 'no-store', 'x-content-type-options': 'nosniff', ...extra });
  res.end(typeof body === 'string' || Buffer.isBuffer(body) ? body : JSON.stringify(body));
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
// The same bytes every time: a big body whose every MB differs, so a dropped or doubled piece shows.
const bigChunk = (i) => Buffer.alloc(1024 * 1024, i % 251);

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  const p = url.pathname;
  if (req.method === 'POST' && req.headers['x-bob'] !== '1') return send(res, 403, { error: 'missing header' });
  if (req.method === 'GET' && p === '/api/status') {
    return send(res, 200, { ok: true, host: req.headers.host, xbob: req.headers['x-bob'] || '', query: url.search, cookie: req.headers.cookie || '' }, 'application/json', { 'x-brain': 'fake', 'set-cookie': ['a=1; Path=/', 'b=2; Path=/'] });
  }
  if (req.method === 'POST' && p === '/api/echo') {
    let raw = '';
    for await (const c of req) raw += c;
    let got; try { got = JSON.parse(raw); } catch { return send(res, 400, { error: 'bad json' }); }
    return send(res, 200, { got, type: req.headers['content-type'] || '', xbob: req.headers['x-bob'] });
  }
  if (req.method === 'POST' && p === '/api/upload') {
    const h = crypto.createHash('sha256');
    let bytes = 0;
    for await (const c of req) { bytes += c.length; h.update(c); }
    return send(res, 200, { bytes, sha256: h.digest('hex') });
  }
  if (req.method === 'GET' && p === '/api/events') {
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive' });
    for (let i = 0; i < 5; i++) {
      if (i) await wait(150);
      res.write(`data: ${JSON.stringify({ type: 'beat', n: i })}\n\n`);
    }
    return res.end();
  }
  if (req.method === 'GET' && p === '/big') {
    const mb = Math.min(64, Number(url.searchParams.get('mb')) || 8);
    res.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': String(mb * 1024 * 1024) });
    res.write(bigChunk(0));
    await wait(300); // the rest comes later: a front door that waits for the whole body is caught here
    for (let i = 1; i < mb; i++) if (!res.write(bigChunk(i))) await new Promise((r) => res.once('drain', r));
    return res.end();
  }
  return send(res, 404, { error: 'not found' });
});
// Not something Bob's brain has today; here so bob-core's pass-through of an upgrade is tested: an echo after a 101.
server.on('upgrade', (req, socket, head) => {
  socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: echo\r\nConnection: Upgrade\r\n\r\n');
  if (head.length) socket.write(head);
  socket.pipe(socket);
});
if (process.env.FAKE_KEEP_ALIVE_MS) server.keepAliveTimeout = Number(process.env.FAKE_KEEP_ALIVE_MS); // a test of closing kept connections
server.listen(0,'127.0.0.1', () => console.log(`PORT ${server.address().port}`));
process.stdin.on('end', () => process.exit(0)); // the test is gone: so is this
process.stdin.resume();

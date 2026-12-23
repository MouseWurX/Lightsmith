// fetch_page and web_search (tools.js, web-search.js, page-text.js, private-web.js) as Node answers them, for
// agent/web.rs's test:
//   node crates/brain/tests/prompts/gen-web.mjs <bob app folder> > crates/brain/tests/golden/web.json
// Every web request goes to a fake fetch that answers from each case's own list of addresses (made-up sites only), so
// nothing is sent anywhere; the clock and the randomness are fixed, and the pacing waits are written down instead of
// waited. The cases run in order in one process, as the pacing and the blocked sites carry over from one to the next;
// web.rs replays them in the same order.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const [app] = process.argv.slice(2);
if (!app) { console.error('usage: gen-web.mjs <bob app folder>'); process.exit(2); }
const FAKE_HOME = '/home/you';
process.env.HOME = FAKE_HOME;
process.env.USERPROFILE = FAKE_HOME;
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'ls-web-')));
const src = (f) => pathToFileURL(path.join(app, 'src', f)).href;

const html = (title, body) => `<!doctype html><html><head><title>${title}</title><script>var x = "<p>not this</p>";</script></head><body>${body}</body></html>`;
const filler = (n, w = 'Lanterns keep the old harbour lit at night') => Array.from({ length: n }, (_, i) => `${w} (${i + 1}).`).join(' ');
const ARTICLE = html('Harbour lights &amp; more', `<nav><a href="/">Home</a> <a href="/x">Menu</a></nav>
<header><h1>Site name</h1></header>
<div class="cookie-banner"><p>We use cookies</p></div>
<article><h1>The harbour lights</h1><p>${filler(14)}</p><h2>History</h2><table><tr><td>Year</td><td>Lamps</td></tr><tr><td>1901</td><td>12</td></tr></table>
<ul><li>First &lt;lamp&gt;</li><li>Second &#8212; lamp &#x263A;</li></ul><p>Caf&eacute; &nbsp; &quot;quoted&quot; &#39;single&#39;</p></article>
<footer>Contact us</footer>`);
const NO_MAIN = html('Plain page', `<div id="sidebar"><ul><li>Side</li></ul></div><h3>Notes</h3><p>Short words here.<br>Next line.</p><!-- a comment <p>hidden</p> -->`);
const LONG = html('Long page', `<main>${Array.from({ length: 40 }, (_, i) => `<p>${filler(10, `Part line ${i + 1} about lighthouses`)}</p>`).join('\n')}<p>The keyword needle sits here.</p>${filler(30)}</main>`);
const ddg = (rows) => html('DuckDuckGo', rows.map(([t, u, s]) => `<div class="result"><a rel="nofollow" class="result__a" href="${u}">${t}</a><a class="result__snippet" href="${u}">${s}</a></div>`).join('\n'));
const mojeek = (rows) => html('Mojeek', `<ul class="results-standard">${rows.map(([t, u, s]) => `<li><a class="title" href="${u}">${t}</a><p class="s">${s}</p></li>`).join('')}</ul>`);
const ok = (body, type = 'text/html; charset=utf-8', more = {}) => ({ status: 200, headers: { 'content-type': type, ...more }, body });
const DDG = (q, df) => `https://html.duckduckgo.com/html/?q=${encodeURIComponent(q)}${df ? `&df=${df}` : ''}`;
const MOJ = (q) => `https://www.mojeek.com/search?q=${encodeURIComponent(q)}`;
const NO_ROBOTS = { status: 404, headers: { 'content-type': 'text/plain' }, body: 'none' };

const page = (args, routes, more = {}) => ({ tool: 'fetch_page', args, routes, ...more });
// Documents behind a link (doc-text.js): a body given as { b64 } is sent as those bytes.
const DOCS = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'golden', 'docs');
const b64 = (f) => ({ b64: fs.readFileSync(path.join(DOCS, f)).toString('base64') });
const DUMMY_PDF = '%PDF-1.4\n1 0 obj << /Length 44 >>\nstream\nBT /F1 12 Tf 72 712 Td (Dummy PDF file) Tj ET\nendstream\nendobj\n%%EOF';
const SCAN_PDF = '%PDF-1.4\n1 0 obj << /Type /XObject /Subtype /Image /Length 3 >>\nstream\nabc\nendstream\nendobj\n%%EOF';
const DOCX = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';
// The backup search services (web-search.js ASK), with made-up keys: from the environment (env, set for the case
// only) or handed in with the settings (searchBackup.keys, the Lab's way). Their counts live in dataDir.
const backup = (args, routes, searchBackup, more = {}) => search(args, routes, { advance: 30000, searchBackup, ...more });
const NOTHING_FREE = (q, df) => ({ [DDG(q, df)]: ok(ddg([])), [MOJ(q)]: ok(mojeek([])) });
const J = (o, status = 200) => ({ status, headers: { 'content-type': 'application/json' }, body: typeof o === 'string' ? o : JSON.stringify(o) });
const BRAVE = (q, more = '') => `https://api.search.brave.com/res/v1/web/search?q=${encodeURIComponent(q)}&count=8${more}`;
const MARGINALIA = (q) => `https://api2.marginalia-search.com/search?query=${encodeURIComponent(q)}&count=8`;
const MOJEEK_API = (q, key, more = '') => `https://www.mojeek.com/search?q=${encodeURIComponent(q)}&fmt=json&t=8&api_key=${encodeURIComponent(key)}${more}`;
const TAVILY = 'https://api.tavily.com/search';
const FIRECRAWL = 'https://api.firecrawl.dev/v2/search';
const BRAVE_KEY = { BRAVE_SEARCH_API_KEY: 'made-up-brave-key' };
const search = (args, routes, more = {}) => ({ tool: 'web_search', args, routes, ...more });
const CASES = [
  ['article', page({ url: 'https://lights.example/harbour' }, { 'https://lights.example/harbour': ok(ARTICLE) })],
  ['no-main', page({ url: 'https://lights.example/plain' }, { 'https://lights.example/plain': ok(NO_MAIN) })],
  ['plain-text', page({ url: 'https://lights.example/notes.txt' }, { 'https://lights.example/notes.txt': ok('a <b>bold</b> line\nline two', 'text/plain') })],
  ['raw-github', page({ url: 'https://raw.githubusercontent.com/some/repo/main/README' }, { 'https://raw.githubusercontent.com/some/repo/main/README': ok('<p>kept as it is</p>', 'text/html') })],
  ['long-part-1', page({ url: 'https://lights.example/long' }, { 'https://lights.example/long': ok(LONG) })],
  ['long-part-2', page({ url: 'https://lights.example/long', part: 2 }, { 'https://lights.example/long': ok(LONG) })],
  ['long-part-9', page({ url: 'https://lights.example/long', part: 9 }, { 'https://lights.example/long': ok(LONG) })],
  ['long-find', page({ url: 'https://lights.example/long', find: 'Keyword NEEDLE' }, { 'https://lights.example/long': ok(LONG) })],
  ['long-find-many', page({ url: 'https://lights.example/long', find: 'lighthouses' }, { 'https://lights.example/long': ok(LONG) })],
  ['long-find-none', page({ url: 'https://lights.example/long', find: 'zebra' }, { 'https://lights.example/long': ok(LONG) })],
  ['short-find', page({ url: 'https://lights.example/plain', find: 'next' }, { 'https://lights.example/plain': ok(NO_MAIN) })],
  ['redirects', page({ url: 'https://lights.example/old?a=1' }, {
    'https://lights.example/old?a=1': { status: 301, headers: { location: '../moved/here' }, body: '' },
    'https://lights.example/moved/here': { status: 302, headers: { location: '//other.example/final#top' }, body: '' },
    'https://other.example/final': ok('{"done": true}', 'application/json')
  })],
  ['redirect-home', page({ url: 'https://lights.example/go' }, { 'https://lights.example/go': { status: 307, headers: { location: 'http://192.168.1.20/admin' }, body: '' } })],
  ['redirect-loop', page({ url: 'https://loop.example/a' }, { 'https://loop.example/a': { status: 302, headers: { location: '/a' }, body: '' } })],
  ['home-number', page({ url: 'http://2130706433/x' }, {})],
  ['home-names', page({ url: 'http://printer.local/' }, {})],
  ['home-v6', page({ url: 'http://[::1]:8080/' }, {})],
  ['home-v6-long', page({ url: 'https://[0:0:0:0:0:0:0:1]/' }, {})],
  ['home-short-v4', page({ url: 'http://127.1:8080/x' }, {})],
  ['home-hex-v4', page({ url: 'http://0xC0.0xA8.0.1/' }, {})],
  ['v4-mapped', page({ url: 'http://[::ffff:127.0.0.1]/' }, { 'http://[::ffff:7f00:1]/': ok(NO_MAIN) })],
  ['bad-host', page({ url: 'https://lig hts.example/' }, {})],
  ['bad-number-host', page({ url: 'http://1.2.3.4.5/' }, {})],
  ['spaced', page({ url: '  https://Lights.EXAMPLE:443/a/./b/../c d\\e?q=a b#f g ' }, { 'https://lights.example/a/c': ok('x', 'text/plain') })],
  ['redirect-mailto', page({ url: 'https://lights.example/mail' }, { 'https://lights.example/mail': { status: 302, headers: { location: 'mailto:a@b.example' }, body: '' } })],
  ['redirect-query', page({ url: 'https://lights.example/q/r?x=1' }, { 'https://lights.example/q/r?x=1': { status: 303, headers: { location: '?y=2' }, body: '' }, 'https://lights.example/q/r?y=2': { status: 308, headers: { location: 's' }, body: '' }, 'https://lights.example/q/s': ok('done', 'text/plain') })],
  ['json-blob', page({ url: '{"link": "https://lights.example/plain"}' }, { 'https://lights.example/plain': ok(NO_MAIN) })],
  ['not-a-link', page({ url: 'lights dot example' }, {})],
  ['picture', page({ url: 'https://lights.example/lamp.png' }, { 'https://lights.example/lamp.png': ok('PNG', 'image/png') })],
  ['no-type', page({ url: 'https://lights.example/blob' }, { 'https://lights.example/blob': { status: 200, headers: {}, body: 'x' } })],
  ['not-found', page({ url: 'https://lights.example/gone' }, { 'https://lights.example/gone': { status: 404, headers: { 'content-type': 'text/html' }, body: html('Not found', '<p>No such page</p>') } })],
  ['dropped-twice', page({ url: 'https://down.example/' }, { 'https://down.example/': { throw: 'fetch failed' } })],
  ['dropped-once', page({ url: 'https://flaky.example/' }, { 'https://flaky.example/': [{ throw: 'fetch failed' }, ok(NO_MAIN)] })],
  ['busy-then-ok', page({ url: 'https://busy.example/' }, { 'https://busy.example/': [{ status: 503, headers: { 'retry-after': '1' }, body: 'busy' }, ok(NO_MAIN)] })],
  ['captcha-200', page({ url: 'https://check.example/page' }, { 'https://check.example/page': ok(html('Are you a robot?', '<div class="g-recaptcha"></div>')) }, { job: 'job-a', privateWeb: { otherSources: false } })],
  ['blocked-other-sources', page({ url: 'https://news.example/2026/harbour-lights-return.html' }, {
    'https://news.example/2026/harbour-lights-return.html': { status: 403, headers: { 'content-type': 'text/html' }, body: '<title>Just a moment...</title> cloudflare' },
    'https://html.duckduckgo.com/robots.txt': NO_ROBOTS,
    [DDG('harbour lights return -site:news.example')]: ok(ddg([
      ['Mirror', '//duckduckgo.com/l/?uddg=https%3A%2F%2Fnews.example%2Fcopy&amp;rut=1', 'same site, skipped'],
      ['Harbour lights return', '//duckduckgo.com/l/?uddg=https%3A%2F%2Fport.example%2Flights&amp;rut=2', 'The &lt;lights&gt; are back'],
      ['Short one', 'https://tiny.example/x', 'little']
    ])),
    'https://port.example/lights': ok(ARTICLE)
  }, { job: 'job-a' })],
  ['blocked-before', page({ url: 'https://news.example/other-story' }, {
    'https://html.duckduckgo.com/robots.txt': NO_ROBOTS,
    [DDG('other -site:news.example')]: ok(ddg([]))
  }, { job: 'job-a', more: { 'https://archive.org/wayback/available?url=https%3A%2F%2Fnews.example%2Fother-story': ok('{"archived_snapshots":{"closest":{"available":true,"url":"http://web.archive.org/web/2026/https://news.example/other-story","status":"200"}}}', 'application/json'), 'https://web.archive.org/web/2026/https://news.example/other-story': ok(ARTICLE) } })],
  ['blocked-nothing-else', page({ url: 'https://shut.example/a/b' }, {
    'https://shut.example/a/b': { status: 429, headers: { 'content-type': 'text/html', 'retry-after': '2' }, body: 'slow down' },
    'https://archive.org/wayback/available?url=https%3A%2F%2Fshut.example%2Fa%2Fb': ok('{"archived_snapshots":{}}', 'application/json')
  }, { job: 'job-b' })],
  ['blocked-short-copies', page({ url: 'https://wall.example/lamp-oil-prices' }, {
    'https://wall.example/lamp-oil-prices': { status: 401, headers: {}, body: '' },
    [DDG('lamp oil prices -site:wall.example')]: ok(ddg([['A', 'https://a.example/1', 's'], ['B', 'https://b.example/2', 's'], ['C', 'https://c.example/3', 's']])),
    'https://a.example/1': ok(html('A', '<p>tiny</p>')),
    'https://archive.org/wayback/available?url=https%3A%2F%2Fwall.example%2Flamp-oil-prices': { throw: 'fetch failed' },
    'https://b.example/2': { status: 403, headers: { 'content-type': 'text/html' }, body: 'captcha please' }
  }, { job: 'job-c', advance: 20000 })],
  ['bad-escape', page({ url: 'https://wall2.example/100%zz-off' }, { 'https://wall2.example/100%zz-off': { status: 403, headers: {}, body: '' } }, { job: 'job-d' })],
  ['private-web', page({ url: 'https://lights.example/plain?utm_source=x&id=7&fbclid=y#utm_medium=z' }, { 'https://lights.example/plain?id=7': ok(NO_MAIN) }, { privateWeb: { on: true } })],
  ['search', search({ query: 'harbour lights' }, {
    [DDG('harbour lights')]: ok(ddg([
      ['Harbour <b>lights</b>', '//duckduckgo.com/l/?uddg=https%3A%2F%2Flights.example%2Fharbour%3Fa%3D1%26b%3D2&amp;rut=abc', 'All about &amp; the <b>lights</b>.'],
      ['Second', 'https://second.example/page', 'Snippet two']
    ]))
  }, { advance: 30000 })],
  ['search-week-mojeek', search({ query: 'lamp "oil"', when: 'week' }, {
    [DDG('lamp "oil"', 'w')]: ok(ddg([])),
    'https://www.mojeek.com/robots.txt': ok('User-agent: *\nDisallow: /private\n', 'text/plain'),
    [MOJ('lamp "oil"')]: ok(mojeek([['Oil &amp; lamps', 'https://oil.example/?a=1&amp;b=2', 'About <em>oil</em>']]))
  }, { advance: 30000 })],
  ['search-paced', search({ query: 'second search' }, { [DDG('second search')]: ok(ddg([['One', 'https://one.example/', 'x']])) })],
  ['search-blocked', search({ query: 'blocked now' }, {
    [DDG('blocked now')]: { status: 202, headers: { 'content-type': 'text/html' }, body: '<div class="anomaly-modal">bots use DuckDuckGo too</div>' },
    [MOJ('blocked now')]: ok(html('Captcha', '<p>prove it</p>'))
  }, { advance: 30000 })],
  ['search-resting', search({ query: 'still blocked' }, {}, { advance: 60000 })],
  ['search-slow-down', search({ query: 'slow please' }, {
    'https://html.duckduckgo.com/robots.txt': NO_ROBOTS,
    [DDG('slow please')]: [{ status: 429, headers: { 'retry-after': '1' }, body: '' }, { status: 429, headers: { 'retry-after': '30' }, body: '' }],
    'https://www.mojeek.com/robots.txt': NO_ROBOTS,
    [MOJ('slow please')]: { status: 503, headers: {}, body: '' }
  }, { advance: 16 * 60000 + 24 * 3600000 })],
  ['search-robots', search({ query: 'robots' }, {
    'https://html.duckduckgo.com/robots.txt': ok('User-agent: *\nAllow: /\n\nUser-agent: Bob\nDisallow: /html/\n', 'text/plain'),
    'https://www.mojeek.com/robots.txt': { status: 500, headers: {}, body: '' }
  }, { advance: 48 * 3600000 })],
  ['search-empty', search({ query: '   ' }, {})],
  ['search-cap', search({ query: 'one too many' }, {}, { freeSearches: 6, advance: 48 * 3600000 })],
  ['search-cap-last', search({ query: 'last one' }, {
    'https://html.duckduckgo.com/robots.txt': NO_ROBOTS,
    [DDG('last one')]: ok(ddg([]), 'text/html'),
    'https://www.mojeek.com/robots.txt': NO_ROBOTS
  }, { freeSearches: 5 })],
  ['search-ddg-error', search({ query: 'odd %' }, {
    [DDG('odd %')]: ok(ddg([['Bad', '//duckduckgo.com/l/?uddg=%E0%A4%A&amp;rut=1', 'x']])),
    [MOJ('odd %')]: ok(mojeek([]))
  }, { advance: 30000 })],
  ['search-ddg-down', search({ query: 'down' }, { [DDG('down')]: { throw: 'fetch failed' }, [MOJ('down')]: { status: 500, headers: {}, body: '' } }, { advance: 30000 })],
  ['search-person', search({ query: 'person here' }, {
    [DDG('person here')]: { status: 202, headers: { 'content-type': 'text/html' }, body: 'anomaly' },
    [MOJ('person here')]: ok(mojeek([]))
  }, { advance: 30000, privateWeb: { humanCheck: true } })],
  ['search-person-resting', search({ query: 'person again' }, {
    [MOJ('person again')]: ok(mojeek([]))
  }, { advance: 30000, privateWeb: { humanCheck: true } })],
  ['search-private', search({ query: 'quiet' }, { [DDG('quiet')]: ok(ddg([['Q', 'https://q.example/', 'q']])) }, { advance: 30000, privateWeb: { on: true } })],
  ['doc-pdf', page({ url: 'https://docs.example/guide.pdf' }, { 'https://docs.example/guide.pdf': ok(DUMMY_PDF, 'application/pdf') })],
  ['doc-scan', page({ url: 'https://docs.example/scan' }, { 'https://docs.example/scan': ok(SCAN_PDF, 'Application/PDF; qs=0.1') })],
  ['doc-octet-docx', page({ url: 'https://docs.example/files/minutes.docx' }, { 'https://docs.example/files/minutes.docx': ok(b64('minutes.docx'), 'application/octet-stream') })],
  ['doc-untyped-pptx', page({ url: 'https://docs.example/talk.PPTX?v=2' }, { 'https://docs.example/talk.PPTX?v=2': { status: 200, headers: {}, body: b64('talk.pptx') } })],
  ['doc-docx-find', page({ url: 'https://docs.example/m', find: 'brass' }, { 'https://docs.example/m': ok(b64('minutes.docx'), DOCX) })],
  ['doc-pdf-part-2', page({ url: 'https://docs.example/m.pdf', part: 2 }, { 'https://docs.example/m.pdf': ok(b64('minutes.pdf'), 'application/pdf') })],
  ['doc-broken', page({ url: 'https://docs.example/x' }, { 'https://docs.example/x': ok('PK but not a zip', DOCX) })],
  ['doc-empty-rtf', page({ url: 'https://docs.example/empty.rtf' }, { 'https://docs.example/empty.rtf': ok('{\\rtf1 }', 'text/rtf') })],
  ['doc-xlsx-octet-no-ext', page({ url: 'https://docs.example/download' }, { 'https://docs.example/download': ok(b64('tally.xlsx'), 'binary/octet-stream') })],
  ['doc-blocked', page({ url: 'https://docs.example/locked.pdf' }, { 'https://docs.example/locked.pdf': { status: 403, headers: { 'content-type': 'application/pdf' }, body: DUMMY_PDF } })],
  ['backup-brave-env', backup({ query: 'lamp oil', when: 'week' }, { ...NOTHING_FREE('lamp oil', 'w'), [BRAVE('lamp oil', '&freshness=pw')]: J({ web: { results: [
    { title: '<strong>Lamp</strong> oil', url: 'https://oil.example/a', description: 'Oil   for <b>lamps</b>\nand wicks' },
    { title: 'not a web link', url: 'ftp://files.example/oil' },
    { title: 5, url: 'https://n.example/', description: null }] } }) }, { use: { brave: true } }, { env: BRAVE_KEY })],
  ['backup-order-lab-keys', backup({ query: 'wick trimming', when: 'day' }, { ...NOTHING_FREE('wick trimming', 'd'), [TAVILY]: J({ error: 'busy' }, 500),
    [MARGINALIA('wick trimming')]: J({ results: [{ title: 'Wicks', url: 'https://wick.example/', description: 'Trim them' }] }) },
    { use: { marginalia: true, tavily: true }, order: ['tavily', 'nope', 'marginalia'], keys: { tavily: ' made-up-tavily-key ', marginalia: 'made-up-marginalia-key' } })],
  ['backup-cap-and-limit', backup({ query: 'harbour' }, { ...NOTHING_FREE('harbour'), [FIRECRAWL]: J({ error: 'Too many requests' }, 429) },
    { use: { brave: true, firecrawl: true }, caps: { brave: 0, firecrawl: '7' } }, { env: BRAVE_KEY })],
  ['backup-resting', backup({ query: 'harbour two' }, NOTHING_FREE('harbour two'), { use: { firecrawl: true } })],
  ['backup-private-first', backup({ query: 'beacon', when: 'month' }, { [MOJEEK_API('beacon', 'made-up-mojeek-key', '&since=month')]: J({ response: { status: 'OK', results: [{ title: 'Beacon', url: 'https://beacon.example/', desc: 'A  light' }] } }) },
    { use: { mojeek: true }, keys: { mojeek: 'made-up-mojeek-key' } }, { privateWeb: { on: true } })],
  ['backup-key-kept-out', backup({ query: 'masts' }, { ...NOTHING_FREE('masts'), [MOJEEK_API('masts', 'made-up-mojeek-key')]: J({ response: { status: 'Bad key: made-up-mojeek-key is not known' } }) },
    { use: { mojeek: true }, keys: { mojeek: 'made-up-mojeek-key' } })],
  ['backup-found-nothing', backup({ query: 'buoys' }, { ...NOTHING_FREE('buoys'), [TAVILY]: J({ results: [] }), [BRAVE('buoys')]: J(''),
    [MARGINALIA('buoys')]: J({ results: [{ title: 'Only one', url: 'https://only.example/', description: '' }] }) },
    { use: { tavily: true, brave: true, marginalia: true }, order: ['tavily', 'brave'], keys: { tavily: 'made-up-tavily-key', marginalia: 'made-up-marginalia-key' } }, { env: BRAVE_KEY })],
  ['backup-blocked-no-key', backup({ query: 'fog horn' }, { [DDG('fog horn')]: { status: 202, headers: { 'content-type': 'text/html' }, body: '<div class="anomaly-modal">bots use DuckDuckGo too</div>' },
    [MOJ('fog horn')]: { status: 403, headers: { 'content-type': 'text/html' }, body: 'Captcha' } }, { use: { brave: true } })],
  ['backup-firecrawl-next-day', backup({ query: 'pier lights' }, { ...NOTHING_FREE('pier lights'), [FIRECRAWL]: J({ success: true, data: { web: [{ url: 'https://pier.example/', metadata: { title: 'From the page', description: 'Its own words' } }, { title: 'Plain', url: 'http://plain.example/' }] } }) },
    { use: { firecrawl: true } }, { advance: 86400000 })],
  ['backup-firecrawl-said-no', backup({ query: 'pier lamps', when: 'year' }, { ...NOTHING_FREE('pier lamps', 'y'), [FIRECRAWL]: J({ success: false, error: 'Quota limit reached for this address' }) },
    { use: { firecrawl: true }, order: 'firecrawl' })]
];

let code = 0;
try {
  const conf = path.join(tmp, 'config.json');
  fs.copyFileSync(path.join(app, 'config.example.json'), conf);
  process.env.BOB_CONFIG = conf;
  process.env.BOB_AGENT_DIR = tmp;
  let clock = Date.parse('2026-12-01T09:00:00Z');
  Date.now = () => clock;
  Math.random = () => 0.5;
  const { buildTools } = await import(src('tools.js'));
  const ws = await import(src('web-search.js'));
  let waits = [], asked = [], routes = {}, used = {};
  ws.resetPacing({ wait: async (ms) => { waits.push(ms); clock += ms; }, rand: () => 0.25 });
  const answer = (r) => {
    if (r.throw) throw new TypeError(r.throw);
    const body = r.body && typeof r.body === 'object' ? Buffer.from(r.body.b64, 'base64') : r.body;
    const res = new Response(r.status >= 200 && ![204, 304].includes(r.status) ? body : null, { status: r.status, headers: r.headers });
    // A Response made from a string says text/plain on its own; a server that sends no type sends none.
    if (!Object.keys(r.headers || {}).some((k) => k.toLowerCase() === 'content-type')) res.headers.delete('content-type');
    return res;
  };
  globalThis.fetch = async (url, opts = {}) => {
    let u = String(url).split('#')[0]; // fetch never sends the #part
    for (let hop = 0; ; hop++) {
      const h = {};
      for (const [k, v] of Object.entries(opts.headers || {})) h[k.toLowerCase()] = String(v);
      asked.push([opts.method || 'GET', u, Object.entries(h).sort(), ...(opts.body ? [String(opts.body)] : [])]);
      let r = routes[u];
      if (Array.isArray(r)) { const i = used[u] || 0; used[u] = i + 1; r = r[Math.min(i, r.length - 1)]; }
      if (!r) r = { status: 404, headers: { 'content-type': 'text/plain' }, body: 'no such fake page' };
      const res = answer(r);
      const loc = r.headers?.location;
      if (opts.redirect === 'manual' || ![301, 302, 303, 307, 308].includes(res.status) || !loc) return res;
      if (hop >= 20) throw new TypeError('fetch failed');
      u = new URL(loc, u).href.split('#')[0];
    }
  };
  const out = [];
  for (const [name, c] of CASES) {
    clock += c.advance || 0;
    waits = []; asked = []; used = {};
    routes = { ...c.routes, ...(c.more || {}) };
    const cfg = { agentDir: tmp, dataDir: tmp, webSearch: true, ...(c.privateWeb ? { privateWeb: c.privateWeb } : {}), ...(c.searchBackup ? { searchBackup: c.searchBackup } : {}) };
    for (const [k, v] of Object.entries(c.env || {})) process.env[k] = v;
    const tools = buildTools(cfg);
    const ctx = { job: c.job ? { id: c.job } : null, ...(c.freeSearches !== undefined ? { ledger: {}, freeSearches: c.freeSearches } : {}) };
    let said;
    try { said = { ok: await tools[c.tool].run(c.args, ctx) }; } catch (e) { said = { error: String(e?.message || e) }; }
    for (const k of Object.keys(c.env || {})) delete process.env[k];
    let counts = null;
    try { counts = JSON.parse(fs.readFileSync(path.join(tmp, 'search-backup-count.json'), 'utf8')); } catch {}
    out.push({ name, tool: c.tool, args: c.args, job: c.job || '', privateWeb: c.privateWeb || null, freeSearches: c.freeSearches ?? null, advance: c.advance || 0, routes, said, asked, waits, freeAfter: c.freeSearches !== undefined ? ctx.freeSearches : null, searchBackup: c.searchBackup || null, env: c.env || null, counts });
  }
  process.stdout.write(JSON.stringify({ start: Date.parse('2026-12-01T09:00:00Z'), cases: out }, null, 1) + '\n');
} catch (e) {
  console.error(e);
  code = 1;
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
  process.exit(code);
}

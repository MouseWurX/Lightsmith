// Writes the locked-box parity homes (tests/homes/box, box-stuck, box-plain) with made-up keys only: values sealed as
// secret-box.js Box.seal does, with fixed IVs so the files come out the same each time.
//   node crates/brain/tools/box-homes.mjs crates/brain/tests/homes
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
const root = process.argv[2];
const KEY = Buffer.alloc(32, 0x11), OTHER = Buffer.alloc(32, 0x22);
let n = 0;
const seal = (text, key = KEY) => {
  const iv = Buffer.alloc(12, ++n);
  const c = crypto.createCipheriv('aes-256-gcm', key, iv);
  c.setAAD(Buffer.from('bob secret box'));
  const body = Buffer.concat([c.update(Buffer.from(String(text), 'utf8')), c.final()]);
  return 'bobsecret1:' + Buffer.concat([iv, c.getAuthTag(), body]).toString('base64');
};
const w = (home, rel, v) => { const f = path.join(root, home, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, typeof v === 'string' ? v : JSON.stringify(v, null, 1) + '\n'); };
const base = (extra = {}) => ({ host: '127.0.0.1', port: 7777, engine: 'llamacpp', llamacpp: { port: 8091, ctx: 32768, args: [], modelArgs: {}, models: {} },
  models: { bob: '', tinker: '', ledger: '', scout: '', painter: '', reviewer: '' }, readRoots: [], readOnlyRoots: [], projects: {}, ...extra });
const BOX = { v: 1, how: 'file', kept: 'file', made: '2026-11-20T10:00:00.000Z' };

// box: everything opens.
w('box', 'box-key.txt', KEY.toString('hex') + '\n');
w('box', 'config.json', base({ remote: { enabled: false, passcode: seal('made-up phone code'), hosts: [], bindAddress: '0.0.0.0' }, telegram: { enabled: false },
  rentals: { list: [{ keyEnv: 'RENT_ONE_KEY' }, { keyEnv: 'lower_bad' }] }, cloud: [{ apiKeyEnv: 'CLOUD_TWO_KEY' }, { apiKeyEnv: 'OPENAI_API_KEY' }] }));
w('box', 'home/inn/bob/secret-box.json', BOX);
w('box', 'home/inn/bob/settings.json', { receipts: true, moreTools: { email: true, emailHost: 'Imap.GMail.com', emailPort: '993', emailUser: ' someone@example.org ', emailFolder: 'Bob "mail"' , calendars: [{ id: 'cal1', name: 'Mine', kind: 'link' }], apis: [{ id: 'api9', name: 'Svc', base: 'https://example.org' }] },
  backup: { auto: true, every: 'day', folder: '/no/such/backups', keep: 7 } });
w('box', 'home/inn/bob/keys.json', { BOB_TELEGRAM_TOKEN: seal('12345:abcdefghijABCDEFGHIJ0123456789'), BOB_EMAIL_PASSWORD: seal('made-up app password'), HF_TOKEN: seal('  made-up hf  '),
  RENT_ONE_KEY: 'plain made-up key', CLOUD_TWO_KEY: seal('two\nlines'), BOB_CALENDAR_CAL1: seal('https://example.org/cal.ics'), BOB_API_API9: seal('k', OTHER), EXTRA_SAVED_KEY: seal('extra'), lower: 'x', OPENAI_API_KEY: '' });
// Nothing plain in it: Bob locks plain values (and cleans the whole list) in place at start, which Lightsmith leaves to him.
w('box', 'home/inn/bob/mcp-servers.json', { servers: [{ id: 'one', env: { A: seal('a'), C: '', D: seal('d', OTHER), E: 5 } }, { id: 'two', env: [seal('y')] }, { id: 3, env: { Z: seal('z') } }, { id: 'four', env: null }] });
w('box', 'home/inn/bob/backup-state.json', { lastAuto: 1763600000000, lastFile: '/no/such/backups/Bob backup.zip', extra: true, 7: 'seven' });
w('box', 'home/inn/bob/restore-result.json', { ok: true, placed: 12, from: 'Bob backup.zip' });
w('box', 'home/inn/bob/spending.json', { format: 1, sheet: seal(JSON.stringify([
  { id: 'a1', date: '2025-03-04', shop: 'Corner shop', total: 12.5, currency: 'EUR', category: 'food', note: '=SUM(A1)', added: '2025-03-04T10:00:00Z' },
  { id: 'a2', date: '2025-03-01', shop: 'Shop, "big"', total: 7.25, currency: 'EUR', category: 'home', note: 'two\nlines', added: '2025-03-01T10:00:00Z' },
  { id: 'a3', date: '2025-02-11', shop: 'Bakery', total: 3, currency: 'USD', category: 'food', note: '', added: '2025-02-11T10:00:00Z' }
])) });

// box-stuck: the key file is gone, so nothing sealed opens (the sheet is the 500).
w('box-stuck', 'config.json', base({ remote: { enabled: false, passcode: seal('made-up phone code'), hosts: [], bindAddress: '0.0.0.0' }, telegram: { enabled: false } }));
w('box-stuck', 'home/inn/bob/secret-box.json', BOX);
w('box-stuck', 'home/inn/bob/settings.json', { moreTools: { emailHost: 'imap.example.org', emailUser: 'someone@example.org', emailSendHost: 'smtp.example.net', emailSendPort: 2525 } });
w('box-stuck', 'home/inn/bob/keys.json', { BOB_TELEGRAM_TOKEN: seal('12345:abcdefghijABCDEFGHIJ0123456789'), BOB_EMAIL_PASSWORD: seal('made-up app password'), HF_TOKEN: 'plain made-up hf' });
w('box-stuck', 'home/inn/bob/spending.json', { format: 1, sheet: seal('[]') });

// box-plain: a box that opens, a sheet saved plain (an older Bob) with odd lines, a phone code too short.
w('box-plain', 'box-key.txt', KEY.toString('hex') + '\n');
w('box-plain', 'config.json', base({ remote: { enabled: false, passcode: '12345', hosts: [], bindAddress: '0.0.0.0' }, telegram: { enabled: false } }));
w('box-plain', 'home/inn/bob/secret-box.json', BOX);
w('box-plain', 'home/inn/bob/settings.json', { moreTools: { emailHost: 'outlook.office365.com', emailUser: '', emailPort: 70000 }, backup: { folder: 'relative/folder', keep: 31 } });
w('box-plain', 'home/inn/bob/backup-state.json', '"ab"');
w('box-plain', 'home/inn/bob/spending.json', { format: 1, sheet: JSON.stringify([
  { date: '2025-01-05', total: 1.25, currency: 'EUR', category: 'food' },
  { date: '2025-01-09', total: '2.5', currency: 'EUR', category: 'food' },
  { date: '2025-01-10', total: 4, category: 'food' },
  { date: '2025-01-11', currency: 'GBP' },
  { date: '2025-01-12', total: null, currency: 'GBP' },
  { date: '2025-01-12', total: 3, currency: 'GBP' }
]) });
console.log('made');

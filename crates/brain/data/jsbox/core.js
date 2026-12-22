// The tool runner's own built-in parts (agent/sandbox.rs). A made tool or a pack tool is plain JavaScript that was
// written for Node's built-in modules (fs, path, crypto, zlib...). Lightsmith runs it in its own embedded engine
// (QuickJS) instead of Node, so this script gives it the parts of those modules a tool needs, built on the few
// native calls in `__ls`. Every file call is checked in Rust against the folders on the tool's card: nothing here is
// a security boundary, it only shapes the answers the way Node's own modules do.
//
// Runs once as a plain script before the tool's code. Leaves `__lsMods` (the modules, by name), `__lsCall` (run the
// tool) and `__lsTimers` (fire due timers) for the Rust side, and Node's usual globals for the tool.
(function () {
  'use strict';
  const N = globalThis.__ls;
  delete globalThis.__ls;
  const WIN = N.platform === 'win32';

  // ------------------------------------------------------------------ errors

  const codes = {
    ENOENT: 'no such file or directory', EEXIST: 'file already exists', ENOTDIR: 'not a directory',
    EISDIR: 'illegal operation on a directory', ENOTEMPTY: 'directory not empty', EACCES: 'permission denied',
    EPERM: 'operation not permitted', EIO: 'i/o error',
  };
  function failed(r, call, p) {
    if (!r || typeof r !== 'object' || !('__err' in r)) return r;
    let e;
    if (r.__err === 'ERR_ACCESS_DENIED') {
      e = new Error('Access to this API has been restricted');
      e.code = 'ERR_ACCESS_DENIED';
      e.permission = r.write ? 'FileSystemWrite' : 'FileSystemRead';
      e.resource = r.path || p || '';
    } else if (codes[r.__err]) {
      e = new Error(`${r.__err}: ${codes[r.__err]}, ${call} '${p}'`);
      e.code = r.__err; e.errno = -1; e.syscall = call; e.path = p;
    } else {
      e = new Error(r.message || String(r.__err));
      if (r.__err) e.code = r.__err;
    }
    throw e;
  }

  // ------------------------------------------------------------------ bytes and text

  const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const B64I = {};
  for (let i = 0; i < 64; i++) B64I[B64[i]] = i;
  B64I['-'] = 62; B64I['_'] = 63;
  function toB64(u, url) {
    let s = '';
    let i = 0;
    for (; i + 2 < u.length; i += 3) {
      const n = (u[i] << 16) | (u[i + 1] << 8) | u[i + 2];
      s += B64[n >> 18] + B64[(n >> 12) & 63] + B64[(n >> 6) & 63] + B64[n & 63];
    }
    if (i < u.length) {
      const n = (u[i] << 16) | ((i + 1 < u.length ? u[i + 1] : 0) << 8);
      s += B64[n >> 18] + B64[(n >> 12) & 63] + (i + 1 < u.length ? B64[(n >> 6) & 63] : '=') + '=';
    }
    if (url) s = s.replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    return s;
  }
  function fromB64(s) {
    s = String(s).replace(/[^A-Za-z0-9+/\-_]/g, '');
    const out = new Uint8Array(Math.floor(s.length * 3 / 4));
    let o = 0, acc = 0, bits = 0;
    for (const c of s) {
      acc = (acc << 6) | B64I[c]; bits += 6;
      if (bits >= 8) { bits -= 8; out[o++] = (acc >> bits) & 255; }
    }
    return out.subarray(0, o);
  }
  function toHex(u) { let s = ''; for (const b of u) s += (b < 16 ? '0' : '') + b.toString(16); return s; }
  function fromHex(s) {
    s = String(s);
    const n = Math.floor(s.length / 2);
    const out = new Uint8Array(n);
    let i = 0;
    for (; i < n; i++) { const v = parseInt(s.substr(i * 2, 2), 16); if (Number.isNaN(v)) break; out[i] = v; }
    return out.subarray(0, i);
  }
  function encOf(e) {
    const x = String(e || 'utf8').toLowerCase();
    if (x === 'utf-8') return 'utf8';
    if (x === 'binary') return 'latin1';
    if (x === 'ucs2' || x === 'ucs-2' || x === 'utf-16le') return 'utf16le';
    if (['utf8', 'hex', 'base64', 'base64url', 'latin1', 'ascii', 'utf16le'].includes(x)) return x;
    throw new TypeError(`Unknown encoding: ${e}`);
  }
  function encode(str, e) {
    str = String(str);
    switch (encOf(e)) {
      case 'utf8': return N.enc(str);
      case 'hex': return fromHex(str);
      case 'base64': case 'base64url': return fromB64(str);
      case 'latin1': case 'ascii': { const u = new Uint8Array(str.length); for (let i = 0; i < str.length; i++) u[i] = str.charCodeAt(i) & 255; return u; }
      case 'utf16le': { const u = new Uint8Array(str.length * 2); for (let i = 0; i < str.length; i++) { const c = str.charCodeAt(i); u[i * 2] = c & 255; u[i * 2 + 1] = c >> 8; } return u; }
    }
  }
  function decode(u, e) {
    switch (encOf(e)) {
      case 'utf8': return N.dec(u);
      case 'hex': return toHex(u);
      case 'base64': return toB64(u, false);
      case 'base64url': return toB64(u, true);
      case 'latin1': { let s = ''; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode.apply(null, u.subarray(i, i + 8192)); return s; }
      case 'ascii': { let s = ''; for (const b of u) s += String.fromCharCode(b & 127); return s; }
      case 'utf16le': { let s = ''; for (let i = 0; i + 1 < u.length; i += 2) s += String.fromCharCode(u[i] | (u[i + 1] << 8)); return s; }
    }
  }
  function bytesOf(x, e) {
    if (typeof x === 'string') return encode(x, e);
    if (x instanceof Uint8Array) return x;
    if (x instanceof ArrayBuffer) return new Uint8Array(x);
    if (ArrayBuffer.isView(x)) return new Uint8Array(x.buffer, x.byteOffset, x.byteLength);
    if (Array.isArray(x)) return Uint8Array.from(x);
    if (x && typeof x === 'object' && x.type === 'Buffer' && Array.isArray(x.data)) return Uint8Array.from(x.data);
    return encode(String(x), e);
  }

  class Buffer extends Uint8Array {
    static from(x, e, len) {
      if (x instanceof ArrayBuffer) return new Buffer(x, e || 0, len === undefined ? x.byteLength - (e || 0) : len);
      const b = bytesOf(x, e);
      const out = new Buffer(b.length);
      out.set(b);
      return out;
    }
    static alloc(n, fill, e) { const b = new Buffer(n); if (fill !== undefined) b.fill(fill, 0, n, e); return b; }
    static allocUnsafe(n) { return new Buffer(n); }
    static allocUnsafeSlow(n) { return new Buffer(n); }
    static isBuffer(x) { return x instanceof Buffer; }
    static isEncoding(e) { try { encOf(e); return true; } catch { return false; } }
    static byteLength(x, e) { return typeof x === 'string' ? encode(x, e).length : (x.byteLength ?? x.length); }
    static concat(list, total) {
      if (total === undefined) total = list.reduce((n, b) => n + b.length, 0);
      const out = Buffer.alloc(total);
      let o = 0;
      for (const b of list) { if (o >= total) break; const part = b.length > total - o ? b.subarray(0, total - o) : b; out.set(part, o); o += part.length; }
      return out;
    }
    static compare(a, b) { return a.compare(b); }
    toString(e, start = 0, end = this.length) { return decode(this.subarray(start, end), e); }
    toJSON() { return { type: 'Buffer', data: Array.from(this) }; }
    equals(o) { if (this.length !== o.length) return false; for (let i = 0; i < this.length; i++) if (this[i] !== o[i]) return false; return true; }
    compare(o) { const n = Math.min(this.length, o.length); for (let i = 0; i < n; i++) if (this[i] !== o[i]) return this[i] < o[i] ? -1 : 1; return this.length === o.length ? 0 : this.length < o.length ? -1 : 1; }
    slice(s, e) { return this.subarray(s, e); }
    fill(v, s = 0, e = this.length, enc) {
      if (typeof v === 'string') { const b = encode(v, enc); if (b.length === 0) return super.fill(0, s, e); for (let i = s, j = 0; i < e; i++, j = (j + 1) % b.length) this[i] = b[j]; return this; }
      return super.fill(v, s, e);
    }
    write(str, offset = 0, len, e) {
      if (typeof offset === 'string') { e = offset; offset = 0; }
      if (typeof len === 'string') { e = len; len = undefined; }
      const b = encode(str, e);
      const n = Math.min(b.length, this.length - offset, len ?? Infinity);
      this.set(b.subarray(0, n), offset);
      return n;
    }
    copy(t, ts = 0, ss = 0, se = this.length) { const part = this.subarray(ss, se); const n = Math.min(part.length, t.length - ts); t.set(part.subarray(0, n), ts); return n; }
    indexOf(v, from = 0, e) {
      if (typeof v === 'number') return super.indexOf(v, from);
      const n = bytesOf(v, e);
      outer: for (let i = Math.max(0, from); i <= this.length - n.length; i++) { for (let j = 0; j < n.length; j++) if (this[i + j] !== n[j]) continue outer; return i; }
      return -1;
    }
    includes(v, from, e) { return this.indexOf(v, from, e) !== -1; }
    readUInt8(o = 0) { return this[o]; }
    readInt8(o = 0) { const v = this[o]; return v > 127 ? v - 256 : v; }
    readUInt16LE(o = 0) { return this[o] | (this[o + 1] << 8); }
    readUInt16BE(o = 0) { return (this[o] << 8) | this[o + 1]; }
    readUInt32LE(o = 0) { return (this[o] | (this[o + 1] << 8) | (this[o + 2] << 16)) + this[o + 3] * 0x1000000; }
    readUInt32BE(o = 0) { return this[o] * 0x1000000 + ((this[o + 1] << 16) | (this[o + 2] << 8) | this[o + 3]); }
    readInt16LE(o = 0) { const v = this.readUInt16LE(o); return v > 32767 ? v - 65536 : v; }
    readInt16BE(o = 0) { const v = this.readUInt16BE(o); return v > 32767 ? v - 65536 : v; }
    readInt32LE(o = 0) { return this[o] | (this[o + 1] << 8) | (this[o + 2] << 16) | (this[o + 3] << 24); }
    readInt32BE(o = 0) { return (this[o] << 24) | (this[o + 1] << 16) | (this[o + 2] << 8) | this[o + 3]; }
    readFloatLE(o = 0) { return new DataView(this.buffer, this.byteOffset).getFloat32(o, true); }
    readFloatBE(o = 0) { return new DataView(this.buffer, this.byteOffset).getFloat32(o, false); }
    readDoubleLE(o = 0) { return new DataView(this.buffer, this.byteOffset).getFloat64(o, true); }
    readDoubleBE(o = 0) { return new DataView(this.buffer, this.byteOffset).getFloat64(o, false); }
    writeUInt8(v, o = 0) { this[o] = v; return o + 1; }
    writeUInt16LE(v, o = 0) { this[o] = v; this[o + 1] = v >> 8; return o + 2; }
    writeUInt16BE(v, o = 0) { this[o] = v >> 8; this[o + 1] = v; return o + 2; }
    writeUInt32LE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setUint32(o, v, true); return o + 4; }
    writeUInt32BE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setUint32(o, v, false); return o + 4; }
    writeInt32LE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setInt32(o, v, true); return o + 4; }
    writeInt32BE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setInt32(o, v, false); return o + 4; }
    writeDoubleLE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setFloat64(o, v, true); return o + 8; }
    writeDoubleBE(v, o = 0) { new DataView(this.buffer, this.byteOffset).setFloat64(o, v, false); return o + 8; }
  }
  const asBuf = (u) => Buffer.from(u.buffer, u.byteOffset, u.length);

  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(s = '') { return N.enc(String(s)); }
    encodeInto(s, dest) { const b = N.enc(String(s)); const n = Math.min(b.length, dest.length); dest.set(b.subarray(0, n)); return { read: s.length, written: n }; }
  }
  class TextDecoder {
    constructor(label = 'utf-8') { this.encoding = String(label).toLowerCase(); encOf(this.encoding === 'utf-16le' ? 'utf16le' : this.encoding === 'latin1' || this.encoding === 'iso-8859-1' || this.encoding === 'windows-1252' ? 'latin1' : 'utf8'); }
    decode(b) {
      if (b === undefined) return '';
      const u = bytesOf(b);
      if (this.encoding === 'utf-16le') return decode(u, 'utf16le');
      if (this.encoding === 'latin1' || this.encoding === 'iso-8859-1' || this.encoding === 'windows-1252') return decode(u, 'latin1');
      let s = N.dec(u);
      if (s.charCodeAt(0) === 0xfeff) s = s.slice(1);
      return s;
    }
  }

  // ------------------------------------------------------------------ util

  function inspect(v, opts, seen = new Set(), depth = 0) {
    const max = (opts && typeof opts.depth === 'number') ? opts.depth : 2;
    if (typeof v === 'string') return depth ? `'${v}'` : v;
    if (typeof v === 'function') return `[Function: ${v.name || 'anonymous'}]`;
    if (typeof v === 'bigint') return `${v}n`;
    if (typeof v === 'symbol') return v.toString();
    if (v === null || typeof v !== 'object') return String(v);
    if (seen.has(v)) return '[Circular *1]';
    if (v instanceof Error) return v.stack ? `${v.name}: ${v.message}\n${v.stack}`.trim() : `${v.name}: ${v.message}`;
    if (v instanceof Date) return v.toISOString();
    if (v instanceof RegExp) return String(v);
    if (v instanceof Uint8Array) return `<Buffer ${Array.from(v.subarray(0, 50), (b) => (b < 16 ? '0' : '') + b.toString(16)).join(' ')}${v.length > 50 ? ` ... ${v.length - 50} more bytes` : ''}>`;
    if (depth > max) return Array.isArray(v) ? '[Array]' : '[Object]';
    seen.add(v);
    let out;
    if (Array.isArray(v)) out = `[ ${v.map((x) => inspect(x, opts, seen, depth + 1)).join(', ')} ]`.replace('[  ]', '[]');
    else if (v instanceof Map) out = `Map(${v.size}) { ${[...v].map(([k, x]) => `${inspect(k, opts, seen, depth + 1)} => ${inspect(x, opts, seen, depth + 1)}`).join(', ')} }`;
    else if (v instanceof Set) out = `Set(${v.size}) { ${[...v].map((x) => inspect(x, opts, seen, depth + 1)).join(', ')} }`;
    else {
      const keys = Object.keys(v);
      out = keys.length ? `{ ${keys.map((k) => `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : `'${k}'`}: ${inspect(v[k], opts, seen, depth + 1)}`).join(', ')} }` : '{}';
    }
    seen.delete(v);
    return out;
  }
  function format(f, ...a) {
    if (typeof f !== 'string') return [f, ...a].map((x) => inspect(x)).join(' ');
    let i = 0;
    const s = f.replace(/%([sdifjoO%])/g, (m, c) => {
      if (c === '%') return '%';
      if (i >= a.length) return m;
      const x = a[i++];
      switch (c) {
        case 's': return typeof x === 'string' ? x : inspect(x);
        case 'd': case 'i': return String(c === 'i' ? parseInt(x) : Number(x));
        case 'f': return String(parseFloat(x));
        case 'j': try { return JSON.stringify(x); } catch { return '[Circular]'; }
        default: return inspect(x);
      }
    });
    return [s, ...a.slice(i).map((x) => inspect(x))].join(' ');
  }
  function isDeepStrictEqual(a, b) {
    if (Object.is(a, b)) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) return false;
    if (Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
    if (a instanceof Date) return a.getTime() === b.getTime();
    if (a instanceof Map || a instanceof Set) return isDeepStrictEqual([...a], [...b]);
    const ka = Object.keys(a), kb = Object.keys(b);
    return ka.length === kb.length && ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && isDeepStrictEqual(a[k], b[k]));
  }
  function promisify(fn) {
    return (...a) => new Promise((res, rej) => fn(...a, (e, v) => (e ? rej(e) : res(v))));
  }
  const util = {
    format, inspect, promisify, isDeepStrictEqual, TextEncoder, TextDecoder,
    deprecate: (f) => f, inherits: (c, p) => { Object.setPrototypeOf(c.prototype, p.prototype); Object.setPrototypeOf(c, p); },
    types: { isDate: (x) => x instanceof Date, isRegExp: (x) => x instanceof RegExp, isPromise: (x) => x instanceof Promise, isUint8Array: (x) => x instanceof Uint8Array },
    isArray: Array.isArray,
  };

  // ------------------------------------------------------------------ console

  const out = (...a) => N.log(format(...a) + '\n');
  const counts = {};
  const console = {
    log: out, info: out, warn: out, error: out, debug: out, trace: out,
    dir: (x, o) => N.log(inspect(x, o) + '\n'),
    table: (x) => N.log(inspect(x) + '\n'),
    count: (l = 'default') => out(`${l}: ${(counts[l] = (counts[l] || 0) + 1)}`),
    time() {}, timeEnd() {}, timeLog() {}, group() {}, groupEnd() {}, assert: (c, ...a) => { if (!c) out('Assertion failed', ...a); },
  };

  // ------------------------------------------------------------------ timers

  let tid = 0;
  const timers = new Map();
  function addTimer(fn, ms, args, every) {
    if (typeof fn !== 'function') throw new TypeError('The "callback" argument must be of type function');
    const id = ++tid;
    const delay = Math.max(0, Number(ms) || 0);
    timers.set(id, { fn, args, at: Date.now() + delay, every: every ? Math.max(1, delay) : 0 });
    return { id, ref() { return this; }, unref() { return this; }, hasRef: () => true, refresh() { return this; }, [Symbol.toPrimitive]: () => id };
  }
  const clear = (t) => { if (t != null) timers.delete(typeof t === 'object' ? t.id : Number(t)); };
  const setTimeout = (fn, ms, ...a) => addTimer(fn, ms, a, false);
  const setInterval = (fn, ms, ...a) => addTimer(fn, ms, a, true);
  const setImmediate = (fn, ...a) => addTimer(fn, 0, a, false);
  // Fire every timer that is due; answer how long until the next one (ms), or -1 when none is left.
  function fireTimers() {
    const now = Date.now();
    const due = [...timers.entries()].filter(([, t]) => t.at <= now).sort((a, b) => a[1].at - b[1].at);
    for (const [id, t] of due) {
      if (!timers.has(id)) continue;
      if (t.every) t.at = now + t.every; else timers.delete(id);
      t.fn(...t.args);
    }
    if (!timers.size) return -1;
    let next = Infinity;
    for (const t of timers.values()) next = Math.min(next, t.at);
    return Math.max(0, next - Date.now());
  }

  // ------------------------------------------------------------------ path

  function makePath(win) {
    const sep = win ? '\\' : '/';
    const isSep = (c) => c === '/' || (win && c === '\\');
    const root = (p) => {
      if (!win) return p.startsWith('/') ? '/' : '';
      const m = /^([a-zA-Z]:)?([\\/])?/.exec(p);
      const unc = /^[\\/]{2}[^\\/]+[\\/][^\\/]+/.exec(p);
      if (unc) return unc[0].replace(/\//g, '\\') + '\\';
      return (m[1] || '') + (m[2] ? '\\' : '');
    };
    function normalize(p) {
      p = String(p);
      if (p === '') return '.';
      const r = root(p);
      const trailing = isSep(p[p.length - 1]);
      const parts = [];
      for (const seg of p.slice(r.length).split(win ? /[\\/]+/ : /\/+/)) {
        if (!seg || seg === '.') continue;
        if (seg === '..') { if (parts.length && parts[parts.length - 1] !== '..') parts.pop(); else if (!r) parts.push('..'); }
        else parts.push(seg);
      }
      let s = r + parts.join(sep);
      if (!s) return r || '.';
      if (trailing && parts.length) s += sep;
      return s;
    }
    const isAbsolute = (p) => { p = String(p); return win ? /^([a-zA-Z]:)?[\\/]/.test(p) || /^[\\/]{2}/.test(p) : p.startsWith('/'); };
    const join = (...a) => { const j = a.filter((x) => String(x) !== '').join(sep); return normalize(j || '.'); };
    function resolve(...a) {
      let r = '';
      for (let i = a.length - 1; i >= 0 && !isAbsolute(r); i--) { const x = String(a[i]); if (x) r = r ? x + sep + r : x; }
      if (!isAbsolute(r)) r = cwd() + sep + r;
      if (win && /^[\\/][^\\/]/.test(r)) r = cwd().slice(0, 2) + r;
      let n = normalize(r);
      if (n.length > root(n).length && isSep(n[n.length - 1])) n = n.slice(0, -1);
      return n;
    }
    function dirname(p) {
      p = String(p);
      const r = root(p);
      let e = p.length - 1;
      while (e > r.length && isSep(p[e])) e--;
      while (e >= r.length && !isSep(p[e])) e--;
      while (e > r.length && isSep(p[e - 1])) e--;
      if (e < r.length) return r || '.';
      return p.slice(0, e) || r || '.';
    }
    function basename(p, ext) {
      p = String(p);
      let e = p.length;
      while (e > 0 && isSep(p[e - 1])) e--;
      let s = e;
      while (s > 0 && !isSep(p[s - 1])) s--;
      let b = p.slice(s, e);
      if (win && /^[a-zA-Z]:/.test(b) && s === 0) b = b.slice(2);
      if (ext && b.endsWith(ext) && b !== ext) b = b.slice(0, -ext.length);
      return b;
    }
    function extname(p) { const b = basename(p); const i = b.lastIndexOf('.'); return i <= 0 ? '' : b.slice(i); }
    function relative(from, to) {
      const f = resolve(from), t = resolve(to);
      const eq = (a, b) => (win ? a.toLowerCase() === b.toLowerCase() : a === b);
      if (eq(f, t)) return '';
      const fp = f.slice(root(f).length).split(sep).filter(Boolean), tp = t.slice(root(t).length).split(sep).filter(Boolean);
      if (!eq(root(f), root(t))) return t;
      let i = 0;
      while (i < fp.length && i < tp.length && eq(fp[i], tp[i])) i++;
      return [...fp.slice(i).map(() => '..'), ...tp.slice(i)].join(sep);
    }
    function parse(p) {
      p = String(p);
      const r = root(p), base = basename(p), ext = extname(p);
      let dir = dirname(p);
      if (dir === '.' && !p.startsWith('.')) dir = '';
      return { root: r, dir, base, ext, name: ext ? base.slice(0, -ext.length) : base };
    }
    const formatP = (o) => { const dir = o.dir || o.root || ''; const base = o.base || `${o.name || ''}${o.ext || ''}`; return dir ? (dir === o.root ? dir + base : dir + sep + base) : base; };
    return { sep, delimiter: win ? ';' : ':', normalize, isAbsolute, join, resolve, dirname, basename, extname, relative, parse, format: formatP, toNamespacedPath: (p) => p };
  }
  const posix = makePath(false), win32 = makePath(true);
  posix.posix = win32.posix = posix;
  posix.win32 = win32.win32 = win32;
  const path = WIN ? win32 : posix;
  let workDir = '.';
  function cwd() { return workDir; }

  // ------------------------------------------------------------------ fs

  const pathOf = (p) => {
    if (p instanceof URL) return fileURLToPath(p);
    if (p instanceof Uint8Array) return N.dec(p);
    if (typeof p !== 'string') throw new TypeError('The "path" argument must be of type string');
    return path.resolve(p);
  };
  const encArg = (o) => (typeof o === 'string' ? o : o && o.encoding) || null;
  const flagOf = (o) => (o && typeof o === 'object' && o.flag) || 'w';
  function statObj(s) {
    const st = JSON.parse(s);
    const mk = (ms) => new Date(ms);
    return {
      size: st.size, mode: st.mode, mtimeMs: st.mtimeMs, atimeMs: st.atimeMs, ctimeMs: st.ctimeMs, birthtimeMs: st.birthtimeMs,
      mtime: mk(st.mtimeMs), atime: mk(st.atimeMs), ctime: mk(st.ctimeMs), birthtime: mk(st.birthtimeMs),
      isFile: () => st.file, isDirectory: () => st.dir, isSymbolicLink: () => st.link,
      isBlockDevice: () => false, isCharacterDevice: () => false, isFIFO: () => false, isSocket: () => false,
    };
  }
  class Dirent {
    constructor(name, kind, parent) { this.name = name; this.parentPath = parent; this.path = parent; this._k = kind; }
    isFile() { return this._k === 'file'; }
    isDirectory() { return this._k === 'dir'; }
    isSymbolicLink() { return this._k === 'link'; }
    isBlockDevice() { return false; } isCharacterDevice() { return false; } isFIFO() { return false; } isSocket() { return false; }
  }
  const S = {
    readFileSync(p, o) {
      const f = pathOf(p);
      const b = failed(N.read(f), 'open', f);
      const e = encArg(o);
      return e ? decode(b, e) : asBuf(b);
    },
    writeFileSync(p, data, o) {
      const f = pathOf(p);
      failed(N.write(f, bytesOf(typeof data === 'string' ? data : data, encArg(o) || 'utf8'), flagOf(o).startsWith('a'), flagOf(o).includes('x')), 'open', f);
    },
    appendFileSync(p, data, o) {
      const f = pathOf(p);
      failed(N.write(f, bytesOf(data, encArg(o) || 'utf8'), true, false), 'open', f);
    },
    existsSync(p) { try { return N.exists(pathOf(p)); } catch { return false; } },
    statSync(p, o) {
      const f = pathOf(p);
      const r = N.stat(f, false);
      if (o && o.throwIfNoEntry === false && r && r.__err === 'ENOENT') return undefined;
      return statObj(failed(r, 'stat', f));
    },
    lstatSync(p, o) {
      const f = pathOf(p);
      const r = N.stat(f, true);
      if (o && o.throwIfNoEntry === false && r && r.__err === 'ENOENT') return undefined;
      return statObj(failed(r, 'lstat', f));
    },
    readdirSync(p, o) {
      const f = pathOf(p);
      const list = JSON.parse(failed(N.readdir(f, !!(o && o.recursive)), 'scandir', f));
      if (o && o.withFileTypes) return list.map(([n, k]) => new Dirent(path.basename(n), k, path.join(f, path.dirname(n))));
      const names = list.map(([n]) => n);
      return encArg(o) === 'buffer' ? names.map((n) => Buffer.from(n)) : names;
    },
    mkdirSync(p, o) {
      const f = pathOf(p);
      const rec = !!(o && typeof o === 'object' && o.recursive);
      const r = failed(N.mkdir(f, rec), 'mkdir', f);
      return rec ? r || undefined : undefined;
    },
    rmSync(p, o) { const f = pathOf(p); failed(N.rm(f, !!(o && o.recursive), !!(o && o.force), false), 'rm', f); },
    rmdirSync(p, o) { const f = pathOf(p); failed(N.rm(f, !!(o && o.recursive), false, true), 'rmdir', f); },
    unlinkSync(p) { const f = pathOf(p); failed(N.rm(f, false, false, false), 'unlink', f); },
    renameSync(a, b) { const f = pathOf(a), t = pathOf(b); failed(N.rename(f, t), 'rename', f); },
    copyFileSync(a, b, mode) { const f = pathOf(a), t = pathOf(b); failed(N.copy(f, t, (mode & 1) === 1, false), 'copyfile', f); },
    cpSync(a, b, o) { const f = pathOf(a), t = pathOf(b); failed(N.copy(f, t, !!(o && o.errorOnExist && o.force === false), !!(o && o.recursive)), 'cp', f); },
    realpathSync(p) { const f = pathOf(p); return failed(N.realpath(f), 'realpath', f); },
    accessSync(p, mode = 0) { const f = pathOf(p); failed(N.access(f, (mode & 2) === 2), 'access', f); },
    mkdtempSync(prefix) {
      const f = pathOf(prefix + toHex(N.random(3)));
      failed(N.mkdir(f, false), 'mkdtemp', f);
      return f;
    },
    openSync() { throw Object.assign(new Error('File handles are not available in tools; use readFileSync and writeFileSync.'), { code: 'ERR_NOT_AVAILABLE' }); },
  };
  S.realpathSync.native = S.realpathSync;
  const later = (fn) => (...a) => new Promise((res, rej) => { try { res(fn(...a)); } catch (e) { rej(e); } });
  const P = {
    readFile: later(S.readFileSync), writeFile: later(S.writeFileSync), appendFile: later(S.appendFileSync),
    stat: later(S.statSync), lstat: later(S.lstatSync), readdir: later(S.readdirSync), mkdir: later(S.mkdirSync),
    rm: later(S.rmSync), rmdir: later(S.rmdirSync), unlink: later(S.unlinkSync), rename: later(S.renameSync),
    copyFile: later(S.copyFileSync), cp: later(S.cpSync), realpath: later(S.realpathSync), access: later(S.accessSync),
    mkdtemp: later(S.mkdtempSync),
  };
  const constants = { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1, COPYFILE_EXCL: 1, COPYFILE_FICLONE: 2, COPYFILE_FICLONE_FORCE: 4 };
  P.constants = constants;
  // Node's callback forms: the last argument is (err, value).
  const withCallback = (fn) => (...a) => {
    const cb = a.pop();
    if (typeof cb !== 'function') throw new TypeError('The "cb" argument must be of type function');
    let v;
    try { v = fn(...a); } catch (e) { setImmediate(cb, e); return; }
    setImmediate(cb, null, v);
  };
  const fs = { ...S, promises: P, constants, Dirent };
  for (const k of Object.keys(P)) if (k !== 'constants') fs[k] = withCallback(S[`${k}Sync`]);
  fs.exists = (p, cb) => setImmediate(cb, S.existsSync(p));

  // ------------------------------------------------------------------ URL

  const SPECIAL = { 'http:': '80', 'https:': '443', 'ws:': '80', 'wss:': '443', 'ftp:': '21', 'file:': '' };
  const pctPath = (s) => s.replace(/[^A-Za-z0-9\-._~!$&'()*+,;=:@\/%]/g, (c) => encodeURIComponent(c));
  const pctQuery = (s) => s.replace(/[^A-Za-z0-9\-._~!$&'()*+,;=:@\/?%]/g, (c) => encodeURIComponent(c));
  function dots(p) {
    const segs = p.split('/');
    const out = [];
    for (let i = 0; i < segs.length; i++) {
      const s = segs[i];
      if (s === '.' || s === '%2e') { if (i === segs.length - 1) out.push(''); continue; }
      if (s === '..' || s === '%2e%2e') { if (out.length > 1) out.pop(); if (i === segs.length - 1) out.push(''); continue; }
      out.push(s);
    }
    return out.join('/');
  }
  class URLSearchParams {
    constructor(init) {
      this._l = [];
      this._u = null;
      if (init == null) return;
      if (typeof init === 'string') this._parse(init);
      else if (init instanceof URLSearchParams) this._l = init._l.map((x) => [...x]);
      else if (Array.isArray(init) || typeof init[Symbol.iterator] === 'function') for (const [k, v] of init) this._l.push([String(k), String(v)]);
      else for (const k of Object.keys(init)) this._l.push([k, String(init[k])]);
    }
    _parse(s) {
      this._l = [];
      for (const part of String(s).replace(/^\?/, '').split('&')) {
        if (!part) continue;
        const i = part.indexOf('=');
        const d = (x) => { try { return decodeURIComponent(x.replace(/\+/g, ' ')); } catch { return x; } };
        this._l.push(i < 0 ? [d(part), ''] : [d(part.slice(0, i)), d(part.slice(i + 1))]);
      }
    }
    _touch() { if (this._u) { const s = this.toString(); this._u._search = s ? `?${s}` : ''; } }
    get size() { return this._l.length; }
    append(k, v) { this._l.push([String(k), String(v)]); this._touch(); }
    delete(k) { this._l = this._l.filter(([x]) => x !== String(k)); this._touch(); }
    get(k) { const f = this._l.find(([x]) => x === String(k)); return f ? f[1] : null; }
    getAll(k) { return this._l.filter(([x]) => x === String(k)).map(([, v]) => v); }
    has(k) { return this._l.some(([x]) => x === String(k)); }
    set(k, v) { k = String(k); const i = this._l.findIndex(([x]) => x === k); if (i < 0) this._l.push([k, String(v)]); else { this._l[i][1] = String(v); this._l = this._l.filter(([x], j) => x !== k || j === i); } this._touch(); }
    sort() { this._l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this._touch(); }
    forEach(fn, self) { for (const [k, v] of this._l) fn.call(self, v, k, this); }
    keys() { return this._l.map(([k]) => k)[Symbol.iterator](); }
    values() { return this._l.map(([, v]) => v)[Symbol.iterator](); }
    entries() { return this._l.map((x) => [...x])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() {
      const e = (x) => encodeURIComponent(x).replace(/%20/g, '+').replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
      return this._l.map(([k, v]) => `${e(k)}=${e(v)}`).join('&');
    }
  }
  class URL {
    constructor(input, base) {
      input = String(input).trim();
      const m = /^([a-zA-Z][a-zA-Z0-9+.\-]*):(.*)$/.exec(input);
      if (m && !(base !== undefined && /^[a-zA-Z]$/.test(m[1]) && WIN)) {
        this._set(m[1].toLowerCase() + ':', m[2]);
      } else {
        if (base === undefined) throw Object.assign(new TypeError(`Invalid URL: ${input}`), { code: 'ERR_INVALID_URL', input });
        const b = base instanceof URL ? base : new URL(base);
        this._p = b._p; this._user = b._user; this._pass = b._pass; this._host = b._host; this._port = b._port;
        this._path = b._path; this._search = b._search; this._hash = '';
        let rest = input.replace(/\\/g, b._p in SPECIAL ? '/' : '\\');
        const h = rest.indexOf('#');
        if (h >= 0) { this._hash = rest.slice(h) === '#' ? '' : '#' + rest.slice(h + 1); rest = rest.slice(0, h); }
        if (rest.startsWith('//')) { this._set(b._p, rest); return; }
        if (rest === '' && h >= 0) return;
        const q = rest.indexOf('?');
        let pth = q >= 0 ? rest.slice(0, q) : rest;
        const search = q >= 0 ? rest.slice(q) : null;
        if (pth) {
          if (!pth.startsWith('/')) pth = this._path.replace(/[^/]*$/, '') + pth;
          this._path = pctPath(dots(pth));
          this._search = search === null || search === '?' ? '' : pctQuery(search);
        } else if (search !== null) this._search = search === '?' ? '' : pctQuery(search);
      }
    }
    _set(proto, rest) {
      this._p = proto; this._user = ''; this._pass = ''; this._host = ''; this._port = ''; this._search = ''; this._hash = '';
      const special = proto in SPECIAL;
      if (special) rest = rest.replace(/\\/g, '/');
      const h = rest.indexOf('#');
      if (h >= 0) { this._hash = rest.slice(h) === '#' ? '' : '#' + pctQuery(rest.slice(h + 1)); rest = rest.slice(0, h); }
      const q = rest.indexOf('?');
      if (q >= 0) { const s = rest.slice(q); this._search = s === '?' ? '' : pctQuery(s); rest = rest.slice(0, q); }
      if (special && proto !== 'file:') rest = rest.replace(/^\/*/, '//');
      if (rest.startsWith('//')) {
        rest = rest.slice(2);
        const slash = rest.indexOf('/');
        let auth = slash >= 0 ? rest.slice(0, slash) : rest;
        rest = slash >= 0 ? rest.slice(slash) : '';
        const at = auth.lastIndexOf('@');
        if (at >= 0) { const [u, ...pw] = auth.slice(0, at).split(':'); this._user = u; this._pass = pw.join(':'); auth = auth.slice(at + 1); }
        const pm = /^(\[[^\]]*\]|[^:]*)(?::(\d*))?$/.exec(auth);
        if (!pm) throw Object.assign(new TypeError(`Invalid URL: ${proto}${rest}`), { code: 'ERR_INVALID_URL' });
        this._host = special ? pm[1].toLowerCase() : pm[1];
        this._port = pm[2] && pm[2] !== SPECIAL[proto] ? String(Number(pm[2])) : '';
        if (special && proto !== 'file:' && !this._host) throw Object.assign(new TypeError('Invalid URL'), { code: 'ERR_INVALID_URL' });
        if (proto === 'file:' && this._host === 'localhost') this._host = '';
        this._path = special ? pctPath(dots(rest || '/')) : rest;
      } else {
        this._path = special ? pctPath(dots(rest.startsWith('/') ? rest : '/' + rest)) : rest;
      }
    }
    get protocol() { return this._p; }
    set protocol(v) { this._p = String(v).replace(/:?$/, ':').toLowerCase(); }
    get username() { return this._user; } set username(v) { this._user = String(v); }
    get password() { return this._pass; } set password(v) { this._pass = String(v); }
    get hostname() { return this._host; } set hostname(v) { this._host = String(v).toLowerCase(); }
    get port() { return this._port; } set port(v) { v = String(v); this._port = v === SPECIAL[this._p] ? '' : v; }
    get host() { return this._host + (this._port ? `:${this._port}` : ''); }
    set host(v) { const [h, p] = String(v).split(':'); this._host = h.toLowerCase(); this.port = p || ''; }
    get origin() { return this._p in SPECIAL && this._p !== 'file:' ? `${this._p}//${this.host}` : 'null'; }
    get pathname() { return this._path; } set pathname(v) { v = String(v); this._path = pctPath(dots(v.startsWith('/') ? v : '/' + v)); }
    get search() { return this._search; }
    set search(v) { v = String(v).replace(/^\?/, ''); this._search = v ? '?' + pctQuery(v) : ''; if (this._sp) this._sp._parse(this._search); }
    get searchParams() { if (!this._sp) { this._sp = new URLSearchParams(this._search); this._sp._u = this; } return this._sp; }
    get hash() { return this._hash; } set hash(v) { v = String(v).replace(/^#/, ''); this._hash = v ? '#' + v : ''; }
    get href() {
      const auth = this._user || this._pass ? `${this._user}${this._pass ? ':' + this._pass : ''}@` : '';
      const slashes = this._p in SPECIAL || this._host ? '//' : '';
      return `${this._p}${slashes}${auth}${this.host}${this._path}${this._search}${this._hash}`;
    }
    set href(v) { const u = new URL(v); Object.assign(this, { _p: u._p, _user: u._user, _pass: u._pass, _host: u._host, _port: u._port, _path: u._path, _search: u._search, _hash: u._hash, _sp: null }); }
    toString() { return this.href; }
    toJSON() { return this.href; }
    static canParse(u, b) { try { new URL(u, b); return true; } catch { return false; } }
    static parse(u, b) { try { return new URL(u, b); } catch { return null; } }
  }
  function fileURLToPath(u) {
    const url = u instanceof URL ? u : new URL(String(u));
    if (url.protocol !== 'file:') throw Object.assign(new TypeError('The URL must be of scheme file'), { code: 'ERR_INVALID_URL_SCHEME' });
    const p = decodeURIComponent(url.pathname);
    if (WIN) return url.hostname ? `\\\\${url.hostname}${p.replace(/\//g, '\\')}` : p.slice(1).replace(/\//g, '\\');
    return p;
  }
  function pathToFileURL(p) {
    let r = path.resolve(String(p));
    if (WIN) r = '/' + r.replace(/\\/g, '/');
    const u = new URL('file://');
    u._path = r.split('/').map((s) => encodeURIComponent(s).replace(/%3A/gi, ':')).join('/');
    return u;
  }

  // ------------------------------------------------------------------ crypto

  const HASHES = { sha1: 'sha1', sha256: 'sha256', md5: 'md5', 'sha-1': 'sha1', 'sha-256': 'sha256' };
  const BLOCK = 64;
  const algOf = (a) => { const x = HASHES[String(a).toLowerCase()]; if (!x) throw Object.assign(new Error(`Digest method not supported: ${a} (tools have sha256, sha1 and md5)`), { code: 'ERR_CRYPTO_INVALID_DIGEST' }); return x; };
  const digestOut = (u, e) => (e ? decode(u, e) : asBuf(u));
  class Hash {
    constructor(alg) { this._a = algOf(alg); this._parts = []; }
    update(d, e) { this._parts.push(bytesOf(d, e)); return this; }
    digest(e) { return digestOut(N.hash(this._a, Buffer.concat(this._parts)), e); }
    copy() { const h = new Hash(this._a); h._parts = [...this._parts]; return h; }
  }
  class Hmac {
    constructor(alg, key) {
      this._a = algOf(alg);
      let k = bytesOf(key);
      if (k.length > BLOCK) k = N.hash(this._a, k);
      this._k = new Uint8Array(BLOCK); this._k.set(k);
      this._parts = [];
    }
    update(d, e) { this._parts.push(bytesOf(d, e)); return this; }
    digest(e) {
      const ipad = this._k.map((b) => b ^ 0x36), opad = this._k.map((b) => b ^ 0x5c);
      const inner = N.hash(this._a, Buffer.concat([ipad, ...this._parts]));
      return digestOut(N.hash(this._a, Buffer.concat([opad, inner])), e);
    }
  }
  const randomBytes = (n, cb) => { const b = asBuf(N.random(n)); if (cb) { setImmediate(cb, null, b); return undefined; } return b; };
  function randomUUID() {
    const b = N.random(16);
    b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128;
    const h = toHex(b);
    return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
  }
  function getRandomValues(a) { const b = N.random(a.byteLength); new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(b); return a; }
  function randomInt(min, max, cb) {
    if (max === undefined || typeof max === 'function') { cb = max; max = min; min = 0; }
    const range = max - min;
    const b = N.random(6);
    const n = min + Math.floor(((b[0] * 2 ** 40 + b[1] * 2 ** 32 + b[2] * 2 ** 24 + b[3] * 2 ** 16 + b[4] * 2 ** 8 + b[5]) / 2 ** 48) * range);
    if (cb) { setImmediate(cb, null, n); return undefined; }
    return n;
  }
  const crypto = {
    createHash: (a) => new Hash(a), createHmac: (a, k) => new Hmac(a, k), randomBytes, randomUUID, randomInt, getRandomValues,
    getHashes: () => ['md5', 'sha1', 'sha256'],
    timingSafeEqual: (a, b) => { if (a.length !== b.length) throw new RangeError('Input buffers must have the same byte length'); let d = 0; for (let i = 0; i < a.length; i++) d |= a[i] ^ b[i]; return d === 0; },
    hash: (a, d, e = 'hex') => digestOut(N.hash(algOf(a), bytesOf(d)), e),
  };
  crypto.webcrypto = { getRandomValues, randomUUID };

  // ------------------------------------------------------------------ zlib

  const zipped = (kind) => (d, o) => asBuf(failed(N.zip(kind, bytesOf(d), (o && o.level) ?? 6), 'zlib', ''));
  const zlib = {
    gzipSync: zipped('gzip'), gunzipSync: zipped('gunzip'), deflateSync: zipped('deflate'), inflateSync: zipped('inflate'),
    deflateRawSync: zipped('deflateRaw'), inflateRawSync: zipped('inflateRaw'), unzipSync: zipped('unzip'),
    constants: { Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9, Z_DEFAULT_COMPRESSION: -1 },
  };
  for (const k of ['gzip', 'gunzip', 'deflate', 'inflate', 'deflateRaw', 'inflateRaw', 'unzip']) zlib[k] = withCallback(zlib[`${k}Sync`]);

  // ------------------------------------------------------------------ events, os, querystring, assert, string_decoder

  class EventEmitter {
    constructor() { this._ev = {}; }
    on(n, f) { (this._ev[n] ||= []).push(f); return this; }
    addListener(n, f) { return this.on(n, f); }
    prependListener(n, f) { (this._ev[n] ||= []).unshift(f); return this; }
    once(n, f) { const w = (...a) => { this.off(n, w); f(...a); }; w.listener = f; return this.on(n, w); }
    off(n, f) { const l = this._ev[n]; if (l) this._ev[n] = l.filter((x) => x !== f && x.listener !== f); return this; }
    removeListener(n, f) { return this.off(n, f); }
    removeAllListeners(n) { if (n === undefined) this._ev = {}; else delete this._ev[n]; return this; }
    emit(n, ...a) {
      const l = this._ev[n];
      if (!l || !l.length) { if (n === 'error') throw a[0] instanceof Error ? a[0] : new Error(String(a[0])); return false; }
      for (const f of [...l]) f.apply(this, a);
      return true;
    }
    listenerCount(n) { return (this._ev[n] || []).length; }
    listeners(n) { return [...(this._ev[n] || [])]; }
    eventNames() { return Object.keys(this._ev); }
    setMaxListeners() { return this; }
  }
  EventEmitter.EventEmitter = EventEmitter;
  EventEmitter.once = (em, n) => new Promise((res) => em.once(n, (...a) => res(a)));
  EventEmitter.defaultMaxListeners = 10;

  const os = {
    EOL: WIN ? '\r\n' : '\n', platform: () => N.platform, type: () => ({ win32: 'Windows_NT', darwin: 'Darwin' }[N.platform] || 'Linux'),
    arch: () => N.arch, release: () => '', tmpdir: () => workDir, homedir: () => workDir, hostname: () => 'localhost',
    cpus: () => [], totalmem: () => 0, freemem: () => 0, endianness: () => 'LE', uptime: () => 0, loadavg: () => [0, 0, 0],
    availableParallelism: () => 1, devNull: WIN ? '\\\\.\\nul' : '/dev/null', constants: {},
  };

  const qsEsc = (s) => encodeURIComponent(s);
  const querystring = {
    escape: qsEsc, unescape: (s) => { try { return decodeURIComponent(s); } catch { return s; } },
    parse(s, sep = '&', eq = '=') {
      const o = {};
      for (const part of String(s).split(sep)) {
        if (!part) continue;
        const i = part.indexOf(eq);
        const k = querystring.unescape((i < 0 ? part : part.slice(0, i)).replace(/\+/g, ' '));
        const v = i < 0 ? '' : querystring.unescape(part.slice(i + eq.length).replace(/\+/g, ' '));
        if (k in o) o[k] = [].concat(o[k], v); else o[k] = v;
      }
      return o;
    },
    stringify(o, sep = '&', eq = '=') {
      return Object.keys(o || {}).flatMap((k) => [].concat(o[k]).map((v) => `${qsEsc(k)}${eq}${qsEsc(v == null ? '' : String(v))}`)).join(sep);
    },
  };
  querystring.decode = querystring.parse;
  querystring.encode = querystring.stringify;

  class AssertionError extends Error {
    constructor(o) { super(o.message); this.name = 'AssertionError'; this.code = 'ERR_ASSERTION'; this.actual = o.actual; this.expected = o.expected; this.operator = o.operator; }
  }
  const fail = (msg, actual, expected, operator, dflt) => {
    if (msg instanceof Error) throw msg;
    throw new AssertionError({ message: msg || dflt, actual, expected, operator });
  };
  function looseDeep(a, b) {
    // eslint-disable-next-line eqeqeq
    if (a == b) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) return false;
    const ka = Object.keys(a), kb = Object.keys(b);
    return ka.length === kb.length && ka.every((k) => looseDeep(a[k], b[k]));
  }
  function assert(v, msg) { if (!v) fail(msg, v, true, '==', 'The expression evaluated to a falsy value'); }
  Object.assign(assert, {
    ok: assert, AssertionError, fail: (msg) => fail(msg, undefined, undefined, 'fail', 'Failed'),
    // eslint-disable-next-line eqeqeq
    equal: (a, b, m) => { if (a != b) fail(m, a, b, '==', `${inspect(a)} == ${inspect(b)}`); },
    // eslint-disable-next-line eqeqeq
    notEqual: (a, b, m) => { if (a == b) fail(m, a, b, '!=', `${inspect(a)} != ${inspect(b)}`); },
    strictEqual: (a, b, m) => { if (!Object.is(a, b)) fail(m, a, b, 'strictEqual', `Expected values to be strictly equal:\n\n${inspect(a)} !== ${inspect(b)}`); },
    notStrictEqual: (a, b, m) => { if (Object.is(a, b)) fail(m, a, b, 'notStrictEqual', `Expected "actual" to be strictly unequal to: ${inspect(b)}`); },
    deepEqual: (a, b, m) => { if (!looseDeep(a, b)) fail(m, a, b, 'deepEqual', 'Expected values to be loosely deep-equal'); },
    deepStrictEqual: (a, b, m) => { if (!isDeepStrictEqual(a, b)) fail(m, a, b, 'deepStrictEqual', 'Expected values to be strictly deep-equal'); },
    notDeepStrictEqual: (a, b, m) => { if (isDeepStrictEqual(a, b)) fail(m, a, b, 'notDeepStrictEqual', 'Expected "actual" not to be strictly deep-equal to "expected"'); },
    throws: (f, e, m) => { try { f(); } catch { return; } fail(typeof e === 'string' ? e : m, undefined, e, 'throws', 'Missing expected exception.'); },
    doesNotThrow: (f) => { f(); },
    rejects: async (p, e, m) => { try { await (typeof p === 'function' ? p() : p); } catch { return; } fail(typeof e === 'string' ? e : m, undefined, e, 'rejects', 'Missing expected rejection.'); },
    match: (s, re, m) => { if (!re.test(s)) fail(m, s, re, 'match', `The input did not match the regular expression ${re}`); },
  });
  assert.strict = assert;

  class StringDecoder {
    constructor(e = 'utf8') { this.encoding = encOf(e); this._rest = new Uint8Array(0); }
    write(b) {
      let u = bytesOf(b);
      if (this._rest.length) { const j = new Uint8Array(this._rest.length + u.length); j.set(this._rest); j.set(u, this._rest.length); u = j; }
      let cut = u.length;
      if (this.encoding === 'utf8') {
        let i = u.length - 1, back = 0;
        while (i >= 0 && back < 4 && (u[i] & 0xc0) === 0x80) { i--; back++; }
        if (i >= 0) { const lead = u[i]; const need = lead >= 0xf0 ? 4 : lead >= 0xe0 ? 3 : lead >= 0xc0 ? 2 : 1; if (need > back + 1) cut = i; }
      } else if (this.encoding === 'utf16le') cut = u.length - (u.length % 2);
      this._rest = u.slice(cut);
      return decode(u.subarray(0, cut), this.encoding);
    }
    end(b) { const s = b ? this.write(b) : ''; const r = this._rest.length ? decode(this._rest, this.encoding) : ''; this._rest = new Uint8Array(0); return s + r; }
  }

  // ------------------------------------------------------------------ fetch (only when the card allows the internet)

  class Headers {
    constructor(init) {
      this._h = [];
      if (!init) return;
      if (init instanceof Headers) this._h = init._h.map((x) => [...x]);
      else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
      else for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(k, v) { this._h.push([String(k).toLowerCase(), String(v)]); }
    set(k, v) { k = String(k).toLowerCase(); this._h = this._h.filter(([x]) => x !== k); this._h.push([k, String(v)]); }
    get(k) { k = String(k).toLowerCase(); const l = this._h.filter(([x]) => x === k).map(([, v]) => v); return l.length ? l.join(', ') : null; }
    has(k) { k = String(k).toLowerCase(); return this._h.some(([x]) => x === k); }
    delete(k) { k = String(k).toLowerCase(); this._h = this._h.filter(([x]) => x !== k); }
    forEach(fn, self) { for (const [k, v] of this.entries()) fn.call(self, v, k, this); }
    entries() { const keys = [...new Set(this._h.map(([k]) => k))].sort(); return keys.map((k) => [k, this.get(k)])[Symbol.iterator](); }
    keys() { return [...this.entries()].map(([k]) => k)[Symbol.iterator](); }
    values() { return [...this.entries()].map(([, v]) => v)[Symbol.iterator](); }
    getSetCookie() { return this._h.filter(([k]) => k === 'set-cookie').map(([, v]) => v); }
    [Symbol.iterator]() { return this.entries(); }
  }
  class Response {
    constructor(body, init = {}) {
      this._b = body == null ? new Uint8Array(0) : bytesOf(body);
      this.status = init.status ?? 200;
      this.statusText = init.statusText ?? '';
      this.headers = new Headers(init.headers);
      this.url = init.url || '';
      this.redirected = !!init.redirected;
      this.type = 'basic';
      this.bodyUsed = false;
    }
    get ok() { return this.status >= 200 && this.status < 300; }
    _take() { if (this.bodyUsed) return Promise.reject(new TypeError('Body is unusable: Body has already been read')); this.bodyUsed = true; return Promise.resolve(this._b); }
    text() { return this._take().then((b) => N.dec(b)); }
    json() { return this.text().then((t) => JSON.parse(t)); }
    arrayBuffer() { return this._take().then((b) => b.slice().buffer); }
    bytes() { return this._take().then((b) => b.slice()); }
    clone() { const r = new Response(this._b, this); r.headers = new Headers(this.headers); return r; }
  }
  class AbortSignal extends EventEmitter {
    constructor() { super(); this.aborted = false; this.reason = undefined; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    addEventListener(n, f) { this.on(n, f); }
    removeEventListener(n, f) { this.off(n, f); }
    static timeout(ms) { const c = new AbortController(); c._ms = ms; c.signal._ms = ms; return c.signal; }
    static abort(r) { const c = new AbortController(); c.abort(r); return c.signal; }
    static any(list) { const c = new AbortController(); c.signal._ms = Math.min(...list.map((s) => s._ms || Infinity)); return c.signal; }
  }
  class AbortController {
    constructor() { this.signal = new AbortSignal(); }
    abort(r) { const s = this.signal; if (s.aborted) return; s.aborted = true; s.reason = r ?? Object.assign(new Error('This operation was aborted'), { name: 'AbortError' }); s.emit('abort'); }
  }
  async function fetch(input, init = {}) {
    let url = input, method = init.method, headers = init.headers, body = init.body;
    if (input instanceof Request) { url = input.url; method = method || input.method; headers = headers || input.headers; body = body ?? input._body; }
    url = String(url instanceof URL ? url.href : url);
    method = String(method || 'GET').toUpperCase();
    const h = new Headers(headers);
    if (init.signal && init.signal.aborted) throw init.signal.reason;
    let b = new Uint8Array(0);
    if (body != null) {
      if (body instanceof URLSearchParams) { b = N.enc(body.toString()); if (!h.has('content-type')) h.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); }
      else if (typeof body === 'string') { b = N.enc(body); if (!h.has('content-type')) h.set('content-type', 'text/plain;charset=UTF-8'); }
      else b = bytesOf(body);
    }
    const r = N.fetch(method, url, JSON.stringify(h._h), b, init.signal && init.signal._ms ? Number(init.signal._ms) : 0);
    if (r && r.__err) { const e = new TypeError('fetch failed'); e.cause = new Error(r.message || 'fetch failed'); throw e; }
    const meta = JSON.parse(r.meta);
    return new Response(r.body, { status: meta.status, statusText: meta.statusText, headers: meta.headers, url: meta.url, redirected: meta.redirected });
  }
  class Request {
    constructor(input, init = {}) {
      this.url = String(input instanceof Request ? input.url : input instanceof URL ? input.href : input);
      this.method = String(init.method || (input instanceof Request ? input.method : 'GET')).toUpperCase();
      this.headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
      this._body = init.body ?? (input instanceof Request ? input._body : undefined);
      this.signal = init.signal || new AbortSignal();
    }
  }

  // ------------------------------------------------------------------ the globals a tool sees

  const process = {
    env: {}, argv: [], execArgv: [], platform: N.platform, arch: N.arch, pid: 1, ppid: 0, version: '', versions: {},
    release: { name: 'lightsmith-tools' }, exitCode: undefined, cwd,
    nextTick: (f, ...a) => queueMicrotask(() => f(...a)),
    hrtime: Object.assign((prev) => { const ms = Date.now(); const t = [Math.floor(ms / 1000), (ms % 1000) * 1e6]; return prev ? [t[0] - prev[0], t[1] - prev[1]] : t; }, { bigint: () => BigInt(Date.now()) * 1000000n }),
    memoryUsage: () => ({ rss: 0, heapTotal: 0, heapUsed: 0, external: 0 }),
    uptime: () => 0, emitWarning() {}, on() { return process; }, once() { return process; }, off() { return process; },
    exit(code) { throw Object.assign(new Error(`The tool called process.exit(${code ?? ''}); tools answer by returning.`), { code: 'ERR_EXIT' }); },
    stdout: { write: (s) => { N.log(String(s)); return true; }, isTTY: false },
    stderr: { write: (s) => { N.log(String(s)); return true; }, isTTY: false },
  };
  const g = globalThis;
  Object.assign(g, {
    console, setTimeout, setInterval, setImmediate, clearTimeout: clear, clearInterval: clear, clearImmediate: clear,
    Buffer, TextEncoder, TextDecoder, URL, URLSearchParams, AbortController, AbortSignal, process,
    atob: (s) => decode(fromB64(s), 'latin1'), btoa: (s) => toB64(encode(s, 'latin1')),
    structuredClone: (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v))),
    performance: { now: () => Date.now() - started, timeOrigin: Date.now() },
    crypto: { getRandomValues, randomUUID },
  });
  if (typeof g.queueMicrotask !== 'function') g.queueMicrotask = (f) => { Promise.resolve().then(f); };
  const started = Date.now();
  if (N.internet) Object.assign(g, { fetch, Headers, Response, Request });

  const timersPromises = {
    setTimeout: (ms, v) => new Promise((res) => setTimeout(() => res(v), ms)),
    setImmediate: (v) => new Promise((res) => setImmediate(() => res(v))),
    scheduler: { wait: (ms) => new Promise((res) => setTimeout(res, ms)) },
  };

  g.__lsMods = {
    fs, 'fs/promises': P, path, 'path/posix': posix, 'path/win32': win32,
    url: { URL, URLSearchParams, fileURLToPath, pathToFileURL },
    crypto, zlib, util, buffer: { Buffer, atob: g.atob, btoa: g.btoa, constants: { MAX_LENGTH: 2 ** 31 - 1 } },
    events: EventEmitter, os, querystring, assert, 'assert/strict': assert,
    timers: { setTimeout, setInterval, setImmediate, clearTimeout: clear, clearInterval: clear, clearImmediate: clear },
    'timers/promises': timersPromises, string_decoder: { StringDecoder },
  };
  g.__lsTimers = fireTimers;

  // selftools-runner.mjs: run(input, { workDir, filesDir }); the answer is { ok, out } or { ok: false, blocked, error }.
  g.__lsCall = async function (mod, inputText, work, files) {
    workDir = work;
    try {
      const input = JSON.parse(inputText || '{}');
      const run = typeof mod.run === 'function' ? mod.run : mod.default;
      if (typeof run !== 'function') throw new Error('The tool has no run function (it needs "export async function run(input)").');
      let o = await run(input, { workDir: work, filesDir: files });
      if (typeof o !== 'string') o = JSON.stringify(o ?? null, null, 1);
      return JSON.stringify({ ok: true, out: String(o).slice(0, 20000) });
    } catch (e) {
      const blocked = e?.code === 'ERR_ACCESS_DENIED';
      return JSON.stringify({ ok: false, blocked, error: String(blocked ? `The sandbox stopped it: ${e.message}${e.resource ? ` (${e.permission || 'access'}: ${e.resource})` : ''}` : e?.message || e).slice(0, 2000) });
    }
  };
  g.__lsSetWork = (w) => { workDir = w; };
})();

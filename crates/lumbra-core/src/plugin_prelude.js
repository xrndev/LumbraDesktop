// Entorno mínimo de navegador para los plugins. Todo lo que toca el exterior pasa por __fetch y __sleep.
(() => {
  const net = globalThis.__fetch, sleep = globalThis.__sleep, source = globalThis.__lib, random = globalThis.__random;
  delete globalThis.__fetch; delete globalThis.__sleep; delete globalThis.__lib; delete globalThis.__random;
  const g = globalThis;
  g.global = g.window = g.self = g;
  g.module = { exports: {} };
  g.exports = g.module.exports;
  g.process = { env: {} };
  g.console = { log() {}, info() {}, warn() {}, error() {}, debug() {} };

  let timers = 0; const live = new Set();
  g.setTimeout = (f, ms = 0, ...a) => { const id = ++timers; live.add(id); sleep(Number(ms) || 0).then(() => { if (live.delete(id)) f(...a); }); return id; };
  g.clearTimeout = (id) => { live.delete(id); };
  g.setInterval = (f, ms = 0, ...a) => { const id = ++timers; live.add(id); const loop = () => sleep(Math.max(10, Number(ms) || 0)).then(() => { if (live.has(id)) { f(...a); loop(); } }); loop(); return id; };
  g.clearInterval = g.clearTimeout;

  g.TextEncoder = class { encode(s = '') { const u = unescape(encodeURIComponent(String(s))); const o = new Uint8Array(u.length); for (let i = 0; i < u.length; i++) o[i] = u.charCodeAt(i); return o; } };
  g.TextDecoder = class { decode(b) { const u = b instanceof Uint8Array ? b : new Uint8Array(b || 0); let s = ''; for (let i = 0; i < u.length; i++) s += String.fromCharCode(u[i]); try { return decodeURIComponent(escape(s)); } catch { return s; } } };
  const abc = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  g.btoa = (s) => { s = String(s); let o = ''; for (let i = 0; i < s.length; i += 3) { const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2); o += abc[a >> 2] + abc[((a & 3) << 4) | (b >> 4)] + (i + 1 < s.length ? abc[((b & 15) << 2) | (c >> 6)] : '=') + (i + 2 < s.length ? abc[c & 63] : '='); } return o; };
  g.atob = (s) => { s = String(s).replace(/[\s=]/g, ''); let o = '', n = 0, bits = 0; for (const ch of s) { const v = abc.indexOf(ch); if (v < 0) throw new Error('base64 no válido'); n = (n << 6) | v; bits += 6; if (bits >= 8) { bits -= 8; o += String.fromCharCode((n >> bits) & 255); } } return o; };

  const enc = (s) => encodeURIComponent(s).replace(/%20/g, '+'), dec = (s) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch { return s; } };
  g.URLSearchParams = class {
    constructor(init = '') {
      if (typeof init === 'string') this.l = init.replace(/^\?/, '').split('&').filter(Boolean).map((p) => { const i = p.indexOf('='); return i < 0 ? [dec(p), ''] : [dec(p.slice(0, i)), dec(p.slice(i + 1))]; });
      else this.l = (init[Symbol.iterator] ? [...init] : Object.entries(init)).map(([k, v]) => [String(k), String(v)]);
    }
    get(k) { const e = this.l.find((p) => p[0] === k); return e ? e[1] : null; }
    getAll(k) { return this.l.filter((p) => p[0] === k).map((p) => p[1]); }
    has(k) { return this.l.some((p) => p[0] === k); }
    append(k, v) { this.l.push([String(k), String(v)]); }
    set(k, v) { const e = this.l.find((p) => p[0] === k); if (e) { this.l = this.l.filter((p) => p === e || p[0] !== k); e[1] = String(v); } else this.append(k, v); }
    delete(k) { this.l = this.l.filter((p) => p[0] !== k); }
    forEach(f) { this.l.forEach(([k, v]) => f(v, k, this)); }
    keys() { return this.l.map((p) => p[0])[Symbol.iterator](); }
    values() { return this.l.map((p) => p[1])[Symbol.iterator](); }
    entries() { return this.l[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this.l.map(([k, v]) => enc(k) + '=' + enc(v)).join('&'); }
  };
  const parts = /^([a-z][a-z0-9+.-]*:)\/\/(?:[^/?#@]*@)?([^/?#:]*)(?::(\d+))?([^?#]*)(\?[^#]*)?(#.*)?$/i;
  g.URL = class {
    constructor(u, base) {
      u = String(u).trim();
      if (!/^[a-z][a-z0-9+.-]*:/i.test(u)) {
        if (base === undefined) throw new TypeError('URL no válida: ' + u);
        const b = new g.URL(base);
        if (u.startsWith('//')) u = b.protocol + u;
        else if (u.startsWith('/')) u = b.origin + u;
        else if (u.startsWith('?')) u = b.origin + b.pathname + u;
        else if (u.startsWith('#') || !u) u = b.origin + b.pathname + b.search + u;
        else u = b.origin + b.pathname.replace(/[^/]*$/, '') + u;
      }
      const m = parts.exec(u);
      if (!m) throw new TypeError('URL no válida: ' + u);
      this.protocol = m[1].toLowerCase(); this.hostname = m[2].toLowerCase(); this.port = m[3] || '';
      const out = [];
      for (const s of (m[4] || '/').split('/').slice(1)) { if (s === '..') out.pop(); else if (s !== '.') out.push(s); }
      this.pathname = '/' + out.join('/'); this.hash = m[6] || ''; this.searchParams = new g.URLSearchParams(m[5] || '');
      this.raw = m[5] && m[5].length > 1 ? m[5] : ''; this.first = this.searchParams.toString();
    }
    get search() { const s = this.searchParams.toString(); return s === this.first ? this.raw : s && '?' + s; }
    set search(v) { this.raw = v && v[0] !== '?' ? '?' + v : v; this.searchParams = new g.URLSearchParams(v); this.first = this.searchParams.toString(); }
    get host() { return this.hostname + (this.port && ':' + this.port); }
    get origin() { return this.protocol + '//' + this.host; }
    get href() { return this.origin + this.pathname + this.search + this.hash; }
    toString() { return this.href; }
    toJSON() { return this.href; }
  };

  g.Headers = class {
    constructor(h = {}) { this.m = {}; for (const [k, v] of h instanceof g.Headers ? h.entries() : Array.isArray(h) ? h : Object.entries(h)) this.set(k, v); }
    get(k) { return this.m[String(k).toLowerCase()] ?? null; }
    set(k, v) { this.m[String(k).toLowerCase()] = String(v); }
    append(k, v) { this.set(k, this.has(k) ? this.get(k) + ', ' + v : v); }
    has(k) { return String(k).toLowerCase() in this.m; }
    delete(k) { delete this.m[String(k).toLowerCase()]; }
    forEach(f) { for (const [k, v] of this.entries()) f(v, k, this); }
    entries() { return Object.entries(this.m)[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  };
  g.AbortController = class { constructor() { this.signal = { aborted: false, addEventListener() {}, removeEventListener() {} }; } abort() { this.signal.aborted = true; } };
  g.AbortSignal = { timeout: () => new g.AbortController().signal };

  g.fetch = async (input, init = {}) => {
    const headers = new g.Headers(init.headers); let body = init.body;
    if (body instanceof g.URLSearchParams) { body = body.toString(); if (!headers.has('content-type')) headers.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); }
    const r = JSON.parse(await net(JSON.stringify({ url: String(input), method: init.method, headers: headers.m, body: body == null ? undefined : String(body) })));
    if (r.error) throw new TypeError(r.error);
    return {
      ok: r.status >= 200 && r.status < 300, status: r.status, statusText: '', url: r.url, redirected: r.url !== String(input), headers: new g.Headers(r.headers),
      text: async () => r.body, json: async () => JSON.parse(r.body), arrayBuffer: async () => new g.TextEncoder().encode(r.body).buffer,
    };
  };

  g.crypto = {
    getRandomValues(a) { const b = new Uint8Array(a.buffer, a.byteOffset, a.byteLength), r = random(b.length); for (let i = 0; i < b.length; i++) b[i] = r[i]; return a; },
    randomUUID() { const b = this.getRandomValues(new Uint8Array(16)); b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128; const h = Array.from(b, (x) => x.toString(16).padStart(2, '0')).join(''); return [h.slice(0, 8), h.slice(8, 12), h.slice(12, 16), h.slice(16, 20), h.slice(20)].join('-'); },
  };
  g.SCRAPER_ID = ''; g.SCRAPER_SETTINGS = {}; g.TMDB_API_KEY = '';

  // Las librerías se compilan solo si el plugin las usa.
  const names = { 'cheerio': 'cheerio', 'cheerio-without-node-native': 'cheerio', 'react-native-cheerio': 'cheerio', 'crypto-js': 'crypto-js' }, loaded = {};
  g.require = (name) => {
    const lib = names[name];
    if (!lib) throw new Error('módulo no disponible: ' + name);
    if (!loaded[lib]) { const m = { exports: {} }; new Function('module', 'exports', 'require', source(lib))(m, m.exports, g.require); loaded[lib] = m.exports; }
    return loaded[lib];
  };
  for (const [global, lib] of [['cheerio', 'cheerio'], ['CryptoJS', 'crypto-js']])
    Object.defineProperty(g, global, { configurable: true, get: () => g.require(lib), set(value) { Object.defineProperty(g, global, { value, writable: true, configurable: true }); } });
  g.__run = async (args) => {
    const f = g.module.exports.getStreams || g.getStreams;
    if (typeof f !== 'function') throw new Error('el plugin no exporta getStreams');
    const out = await f(...JSON.parse(args));
    return JSON.stringify(Array.isArray(out) ? out : []);
  };
})();

// Remote support: a member's Allcords makes a code, the founder panel reads it.
//
//   POST /api/support/open  { report, app }          -> { code }     (the member's app)
//   POST /api/support/log   { code, lines }           -> { ok, live } (the member's app)
//   POST /api/support/stop  { code }                  -> { ok }       (the member's app)
//   POST /api/support/team  { do, ... } + Bearer      -> panel only
//   GET  /api/support                                 -> { ok }
//
// The member clicks "share with support" in Allcords. The app sends a diagnostic snapshot
// (version, Windows, graphics card, settings, recent errors — never a token, a password or a
// message) and gets a code. It then keeps streaming new error lines while the member leaves
// the support window open; closing it stops the sharing (live = 0). The founder enters the
// code in the panel (signed in with its own Cloudflare login, like the tickets) and sees the
// snapshot and the live errors. Nothing is tied to a name or an account: the code is the key.

import { network } from './tickets.js';

const TABLES = [
  'CREATE TABLE IF NOT EXISTS support_sessions (id INTEGER PRIMARY KEY AUTOINCREMENT, code TEXT NOT NULL UNIQUE, ip TEXT NOT NULL, app TEXT NOT NULL, report TEXT NOT NULL, live INTEGER NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL, ended INTEGER NOT NULL DEFAULT 0)',
  'CREATE INDEX IF NOT EXISTS support_sessions_created ON support_sessions (created)',
  'CREATE TABLE IF NOT EXISTS support_log (id INTEGER PRIMARY KEY AUTOINCREMENT, session INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL)',
  'CREATE INDEX IF NOT EXISTS support_log_session ON support_log (session, id)',
  'CREATE TABLE IF NOT EXISTS ticket_keys (name TEXT PRIMARY KEY, value TEXT NOT NULL, until INTEGER NOT NULL)',
];

const KINDS = ['crash', 'stream', 'perf', 'plugin', 'note'];
const MAX = { body: 96000, report: 48000, line: 2000, lines: 60, app: 30 };
// Per connection: new sessions per day. For everyone: new ones per day. Per session: log
// lines kept at most, and appends per hour.
const LIMIT = { day: 20, all: 500, logTotal: 4000, logHour: 600 };
const HOUR = 3600e3, DAY = 24 * HOUR, KEEP = 7 * DAY;

class Refused extends Error {
  constructor(code, status = 400) { super(code); this.code = code; this.status = status; }
}

const hex = bytes => [...bytes].map(b => b.toString(16).padStart(2, '0')).join('');
const utf8 = s => new TextEncoder().encode(s);

let key = null; // the fingerprint key, kept between two requests (shared salt with the tickets)
async function fingerprint(db, kind, value) {
  if (!key) {
    const read = () => db.prepare("SELECT value FROM ticket_keys WHERE name = 'salt'").first('value');
    let salt = await read();
    if (!salt) {
      await db.prepare("INSERT OR IGNORE INTO ticket_keys (name, value, until) VALUES ('salt', ?1, 0)").bind(hex(crypto.getRandomValues(new Uint8Array(32)))).run();
      salt = await read();
    }
    key = await crypto.subtle.importKey('raw', utf8(salt), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  }
  return hex(new Uint8Array(await crypto.subtle.sign('HMAC', key, utf8(kind + ':' + value)))).slice(0, 40);
}

// Without I, O, 0 and 1: 32 characters, 60 random bits in all.
const LETTERS = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
const newCode = () => [...crypto.getRandomValues(new Uint8Array(12))].map(b => LETTERS[b & 31]).join('').replace(/(.{4})(?=.)/g, '$1-');
const plainCode = code => {
  const c = String(code ?? '').toUpperCase().replace(/[^A-Z0-9]/g, '');
  return c.length === 12 ? c : '';
};

// A Discord token opens the account it belongs to: it is cut out everywhere, as a last guard
// on top of the app's own scrubbing. Anything that looks like a bearer token goes too.
const TOKEN = /[\w-]{23,30}\.[\w-]{6,7}\.[\w-]{27,}|mfa\.[\w-]{60,}|(?<=\s|^|=|:)[A-Za-z0-9+/]{40,}={0,2}(?=\s|$)/g;
const scrub = text => String(text ?? '').replace(TOKEN, '[caché]');

// Plain text only: no control character, and none of those that reverse the reading order.
const clean = (value, max) => scrub(String(value ?? '').replace(/\r\n?/g, '\n')
  .replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, ''))
  .slice(0, max);
const line = (value, max) => clean(value, max * 2).replace(/\s+/g, ' ').slice(0, max);

// ---------- the member's app ----------

async function sessionByCode(db, code) {
  const plain = plainCode(code);
  if (!plain) throw new Refused('unknown', 404);
  const s = await db.prepare('SELECT id, live, created FROM support_sessions WHERE code = ?1').bind(await fingerprint(db, 'code', plain)).first();
  if (!s) throw new Refused('unknown', 404);
  return s;
}

async function open(db, ip, input) {
  let report;
  try {
    const value = JSON.parse(scrub(JSON.stringify(input.report)).slice(0, MAX.report));
    report = value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  } catch (e) { report = {}; }
  const text = JSON.stringify(report).slice(0, MAX.report);
  const app = line(input.app, MAX.app) || '?';
  const code = newCode(), now = Date.now();
  const hash = await fingerprint(db, 'code', plainCode(code)), net = await fingerprint(db, 'ip', ip);
  // Old sessions are swept before a new one, so the table stays small.
  await db.batch([
    db.prepare('DELETE FROM support_log WHERE session IN (SELECT id FROM support_sessions WHERE created < ?1)').bind(now - KEEP),
    db.prepare('DELETE FROM support_sessions WHERE created < ?1').bind(now - KEEP),
  ]);
  // The limits are checked by the insertion itself: sending many at once does not get round them.
  const [added] = await db.batch([
    db.prepare(`INSERT INTO support_sessions (code, ip, app, report, live, created, updated)
      SELECT ?1, ?2, ?3, ?4, 1, ?5, ?5
      WHERE (SELECT COUNT(*) FROM support_sessions WHERE ip = ?2 AND created > ?6) < ${LIMIT.day}
        AND (SELECT COUNT(*) FROM support_sessions WHERE created > ?6) < ${LIMIT.all}`)
      .bind(hash, net, app, text, now, now - DAY),
  ]);
  if (!added.meta.changes) throw new Refused('limit', 429);
  return { code };
}

async function log(db, input) {
  const s = await sessionByCode(db, input.code);
  if (!s.live) return { ok: true, live: false };
  const now = Date.now();
  const lines = (Array.isArray(input.lines) ? input.lines : []).slice(0, MAX.lines)
    .map(l => ({ kind: KINDS.includes(l && l.kind) ? l.kind : 'note', text: line(l && l.text, MAX.line) }))
    .filter(l => l.text);
  if (lines.length) {
    const recent = await db.prepare('SELECT COUNT(*) AS n FROM support_log WHERE session = ?1 AND at > ?2').bind(s.id, now - HOUR).first('n');
    const total = await db.prepare('SELECT COUNT(*) AS n FROM support_log WHERE session = ?1').bind(s.id).first('n');
    if (recent < LIMIT.logHour && total < LIMIT.logTotal) {
      await db.batch([
        ...lines.map(l => db.prepare('INSERT INTO support_log (session, at, kind, text) VALUES (?1, ?2, ?3, ?4)').bind(s.id, now, l.kind, l.text)),
        db.prepare('UPDATE support_sessions SET updated = ?2 WHERE id = ?1').bind(s.id, now),
      ]);
    }
  } else {
    await db.prepare('UPDATE support_sessions SET updated = ?2 WHERE id = ?1').bind(s.id, now).run();
  }
  return { ok: true, live: true };
}

async function stop(db, input) {
  const s = await sessionByCode(db, input.code);
  const now = Date.now();
  await db.prepare('UPDATE support_sessions SET live = 0, ended = ?2, updated = ?2 WHERE id = ?1 AND live = 1').bind(s.id, now).run();
  return { ok: true };
}

// ---------- the team (founder panel) ----------

const summary = s => ({
  id: s.id, app: s.app, live: !!s.live, person: s.person,
  created: s.created, updated: s.updated, ended: s.ended, lines: s.lines,
});

async function teamRead(db, where, value) {
  const s = await db.prepare(`SELECT id, app, report, live, created, updated, ended, substr(ip, 1, 6) AS person,
    (SELECT COUNT(*) FROM support_log l WHERE l.session = support_sessions.id) AS lines
    FROM support_sessions WHERE ${where} = ?1`).bind(value).first();
  if (!s) throw new Refused('unknown', 404);
  const { results } = await db.prepare('SELECT at, kind, text FROM support_log WHERE session = ?1 ORDER BY id').bind(s.id).all();
  let report = {};
  try { report = JSON.parse(s.report) || {}; } catch (e) { report = {}; }
  return { session: { ...summary(s), report }, log: results };
}

async function team(db, request, input) {
  const bearer = (request.headers.get('Authorization') || '').match(/^Bearer ([0-9a-f]{64})$/);
  const hash = bearer && hex(new Uint8Array(await crypto.subtle.digest('SHA-256', utf8(bearer[1]))));
  if (!hash || !await db.prepare('SELECT 1 AS ok FROM ticket_keys WHERE name = ?1 AND until > ?2').bind('team:' + hash, Date.now()).first()) throw new Refused('key', 401);

  if (input.do === 'list') {
    const { results } = await db.prepare(`SELECT id, app, live, created, updated, ended, substr(ip, 1, 6) AS person,
      (SELECT COUNT(*) FROM support_log l WHERE l.session = support_sessions.id) AS lines
      FROM support_sessions ORDER BY live DESC, updated DESC LIMIT 200`).all();
    return { sessions: results.map(summary) };
  }
  if (input.do === 'read') {
    const plain = plainCode(input.code);
    if (plain) return teamRead(db, 'code', await fingerprint(db, 'code', plain));
    const id = Number(input.id);
    if (!Number.isInteger(id) || id < 1) throw new Refused('unknown', 404);
    return teamRead(db, 'id', id);
  }
  if (input.do === 'delete') {
    const id = Number(input.id);
    if (!Number.isInteger(id) || id < 1) throw new Refused('unknown', 404);
    await db.batch([
      db.prepare('DELETE FROM support_log WHERE session = ?1').bind(id),
      db.prepare('DELETE FROM support_sessions WHERE id = ?1').bind(id),
    ]);
    return { ok: true };
  }
  throw new Refused('action');
}

// ---------- HTTP ----------

async function received(request) {
  const chunks = [];
  let size = 0;
  if (request.body) for await (const chunk of request.body) {
    size += chunk.byteLength;
    if (size > MAX.body) throw new Refused('size', 413);
    chunks.push(chunk);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) { all.set(chunk, at); at += chunk.byteLength; }
  try {
    const value = JSON.parse(new TextDecoder().decode(all));
    if (value && typeof value === 'object' && !Array.isArray(value)) return value;
  } catch (e) { }
  throw new Refused('json');
}

async function route(request, env, url) {
  const db = env.STATS, action = url.pathname.slice('/api/support/'.length);
  if (!db) throw new Refused('off', 503);
  if (url.pathname === '/api/support') return { ok: true };
  if (request.method !== 'POST') throw new Refused('method', 405);
  const input = await received(request);
  const run = () => {
    const ip = network(request.headers.get('CF-Connecting-IP') || '');
    if (action === 'team') return team(db, request, input);
    if (action === 'open') return open(db, ip, input);
    if (action === 'log') return log(db, input);
    if (action === 'stop') return stop(db, input);
    throw new Refused('unknown', 404);
  };
  try {
    return await run();
  } catch (e) {
    if (!String(e).includes('no such table')) throw e;
    await db.batch(TABLES.map(sql => db.prepare(sql)));
    return run();
  }
}

export async function support(request, env, url, securityHeaders) {
  const answer = (value, status) => new Response(JSON.stringify(value), {
    status, headers: { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store', ...securityHeaders },
  });
  try {
    return answer(await route(request, env, url), 200);
  } catch (e) {
    if (e instanceof Refused) return answer({ error: e.code }, e.status);
    console.error('support', e);
    return answer({ error: 'server' }, 500);
  }
}

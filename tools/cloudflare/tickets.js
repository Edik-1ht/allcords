// Support tickets: allcords.com/support for the person, the founder panel for the team.
//
//   POST /api/tickets/new    { topic, subject, text, name, app }  -> { code, ticket, messages }
//   POST /api/tickets/list   { codes }                            -> { mine, near, gone }
//   POST /api/tickets/read   { code }                             -> { ticket, messages }
//   POST /api/tickets/reply  { code, text }                       -> { ticket, messages }
//   POST /api/tickets/team   { do, ... } + Authorization: Bearer  -> panel only
//   GET  /api/tickets                                             -> { ok }
//
// How a ticket is tied to its author, without an account:
//   - the network: a fingerprint of the IP address (HMAC with a random key), never the
//     address itself. From the same connection, the site finds the ticket again.
//   - the code: given once to the browser that opened the ticket, stored here only as a
//     fingerprint too. One address is often shared (VPN, school, mobile network), so the
//     address alone shows that a ticket exists, and the code opens its messages.
//
// The panel signs in with a random key that it writes itself in ticket_keys with the
// owner's own Cloudflare login (wrangler): only its SHA-256 is stored, for one day.

const TABLES = [
  'CREATE TABLE IF NOT EXISTS tickets (id INTEGER PRIMARY KEY AUTOINCREMENT, code TEXT NOT NULL UNIQUE, ip TEXT NOT NULL, topic TEXT NOT NULL, subject TEXT NOT NULL, name TEXT NOT NULL, app TEXT NOT NULL, open INTEGER NOT NULL, waiting INTEGER NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL, closed INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0)',
  'CREATE INDEX IF NOT EXISTS tickets_ip ON tickets (ip, updated)',
  'CREATE INDEX IF NOT EXISTS tickets_created ON tickets (created)',
  'CREATE TABLE IF NOT EXISTS ticket_msgs (id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL, team INTEGER NOT NULL, text TEXT NOT NULL, at INTEGER NOT NULL)',
  'CREATE INDEX IF NOT EXISTS ticket_msgs_ticket ON ticket_msgs (ticket, id)',
  'CREATE TABLE IF NOT EXISTS ticket_keys (name TEXT PRIMARY KEY, value TEXT NOT NULL, until INTEGER NOT NULL)',
];

const TOPICS = ['bug', 'install', 'account', 'share', 'plugins', 'other'];
const MAX = { body: 24000, subject: 100, text: 3000, answer: 5000, name: 40, app: 30, codes: 20 };
// Per connection: tickets open at once, and new ones per day. For everyone: new ones per
// day. Per ticket: messages per hour, and in total.
const LIMIT = { open: 3, day: 5, all: 300, hour: 15, messages: 300 };
const HOUR = 3600e3, DAY = 24 * HOUR;

class Refused extends Error {
  constructor(code, status = 400) { super(code); this.code = code; this.status = status; }
}

const hex = bytes => [...bytes].map(b => b.toString(16).padStart(2, '0')).join('');
const utf8 = s => new TextEncoder().encode(s);

let key = null; // the fingerprint key, kept between two requests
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

// An IPv6 connection keeps its first 64 bits; the rest changes from day to day and from
// one device to the next.
export function network(ip) {
  if (!ip.includes(':')) return ip;
  if (ip.includes('.')) return ip.slice(ip.lastIndexOf(':') + 1);
  const [head, tail] = ip.toLowerCase().split('::');
  const left = head ? head.split(':') : [], right = tail ? tail.split(':') : [];
  const all = tail === undefined ? left : [...left, ...Array(Math.max(0, 8 - left.length - right.length)).fill('0'), ...right];
  return all.slice(0, 4).map(g => g.replace(/^0+(?=.)/, '')).join(':');
}

// Without I, O, 0 and 1: 32 characters, 60 random bits in all.
const LETTERS = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
const newCode = () => [...crypto.getRandomValues(new Uint8Array(12))].map(b => LETTERS[b & 31]).join('').replace(/(.{4})(?=.)/g, '$1-');
const plainCode = code => {
  const c = String(code ?? '').toUpperCase().replace(/[^A-Z0-9]/g, '');
  return c.length === 12 ? c : '';
};

// Plain text only: no control character, and none of those that reverse the reading order.
const clean = (value, max) => String(value ?? '').replace(/\r\n?/g, '\n')
  .replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, '')
  .replace(/\n{4,}/g, '\n\n\n').trim().slice(0, max);
const line = (value, max) => clean(value, max * 2).replace(/\s+/g, ' ').slice(0, max);

// A Discord token opens the account it belongs to: it must never be kept here.
const TOKEN = /[\w-]{23,30}\.[\w-]{6,7}\.[\w-]{27,}|mfa\.[\w-]{60,}/;
function message(value, max) {
  const text = clean(value, max);
  if (text.replace(/\s/g, '').length < 2) throw new Refused('text');
  if (TOKEN.test(text)) throw new Refused('secret');
  return text;
}

const COLUMNS = 'id, topic, subject, name, app, open, waiting, created, updated, closed, seen';
const LAST = '(SELECT IFNULL(MAX(m.id), 0) FROM ticket_msgs m WHERE m.ticket = tickets.id AND m.team = 1) AS answer';

const forPerson = t => ({
  id: t.id, topic: t.topic, subject: t.subject, open: !!t.open, waiting: !!t.waiting,
  created: t.created, updated: t.updated, closed: t.closed, unread: t.answer > t.seen,
});
const forTeam = t => ({
  id: t.id, topic: t.topic, subject: t.subject, name: t.name, app: t.app, person: t.person, open: !!t.open, waiting: !!t.waiting,
  created: t.created, updated: t.updated, closed: t.closed, answered: t.answer > 0, seen: t.answer > 0 && t.seen >= t.answer, count: t.count,
});
const messagesOf = (db, id) => db.prepare('SELECT team, text, at FROM ticket_msgs WHERE ticket = ?1 ORDER BY id').bind(id);
const shown = rows => rows.map(m => ({ team: !!m.team, text: m.text, at: m.at }));

// ---------- the person ----------

async function byCode(db, code) {
  const plain = plainCode(code);
  const t = plain && await db.prepare(`SELECT ${COLUMNS}, ${LAST} FROM tickets WHERE code = ?1`).bind(await fingerprint(db, 'code', plain)).first();
  if (!t) throw new Refused('unknown', 404);
  return t;
}

async function read(db, code) {
  const t = await byCode(db, code);
  const { results } = await messagesOf(db, t.id).all();
  if (t.answer > t.seen) await db.prepare('UPDATE tickets SET seen = ?2 WHERE id = ?1').bind(t.id, t.answer).run();
  return { ticket: { ...forPerson(t), unread: false }, messages: shown(results) };
}

async function open(db, ip, input) {
  const topic = TOPICS.includes(input.topic) ? input.topic : 'other';
  const subject = line(input.subject, MAX.subject);
  if (subject.length < 3) throw new Refused('subject');
  if (TOKEN.test(subject)) throw new Refused('secret');
  const text = message(input.text, MAX.text);
  const code = newCode(), now = Date.now();
  const hash = await fingerprint(db, 'code', plainCode(code)), net = await fingerprint(db, 'ip', ip);
  // The limits are checked by the insertion itself: sending many at once does not get round them.
  const [added] = await db.batch([
    db.prepare(`INSERT INTO tickets (code, ip, topic, subject, name, app, open, waiting, created, updated)
      SELECT ?1, ?2, ?3, ?4, ?5, ?6, 1, 1, ?7, ?7
      WHERE (SELECT COUNT(*) FROM tickets WHERE ip = ?2 AND open = 1) < ${LIMIT.open}
        AND (SELECT COUNT(*) FROM tickets WHERE ip = ?2 AND created > ?8) < ${LIMIT.day}
        AND (SELECT COUNT(*) FROM tickets WHERE created > ?8) < ${LIMIT.all}`)
      .bind(hash, net, topic, subject, line(input.name, MAX.name), line(input.app, MAX.app), now, now - DAY),
    db.prepare('INSERT INTO ticket_msgs (ticket, team, text, at) SELECT id, 0, ?2, ?3 FROM tickets WHERE code = ?1').bind(hash, text, now),
  ]);
  if (!added.meta.changes) throw new Refused('limit', 429);
  return { code, ...await read(db, code) };
}

async function reply(db, code, value) {
  const t = await byCode(db, code);
  if (!t.open) throw new Refused('closed', 409);
  const text = message(value, MAX.text), now = Date.now();
  const [added] = await db.batch([
    db.prepare(`INSERT INTO ticket_msgs (ticket, team, text, at) SELECT ?1, 0, ?2, ?3
      WHERE (SELECT open FROM tickets WHERE id = ?1) = 1
        AND (SELECT COUNT(*) FROM ticket_msgs WHERE ticket = ?1 AND team = 0 AND at > ?4) < ${LIMIT.hour}
        AND (SELECT COUNT(*) FROM ticket_msgs WHERE ticket = ?1) < ${LIMIT.messages}`).bind(t.id, text, now, now - HOUR),
    db.prepare('UPDATE tickets SET waiting = 1, updated = ?2 WHERE id = ?1 AND EXISTS (SELECT 1 FROM ticket_msgs WHERE ticket = ?1 AND team = 0 AND at = ?2)').bind(t.id, now),
  ]);
  if (!added.meta.changes) throw new Refused('slow', 429);
  return read(db, code);
}

// `mine`: the tickets this browser holds the code of. `near`: the others opened from the
// same connection, without a word of what they say. `gone`: codes that open nothing now.
async function list(db, ip, input) {
  const codes = [...new Set((Array.isArray(input.codes) ? input.codes : []).slice(0, MAX.codes).map(plainCode))].filter(Boolean);
  const mine = [], gone = [];
  if (codes.length) {
    const hashes = await Promise.all(codes.map(c => fingerprint(db, 'code', c)));
    const { results } = await db.prepare(`SELECT code, ${COLUMNS}, ${LAST} FROM tickets WHERE code IN (${hashes.map((_, i) => '?' + (i + 1)).join(', ')})`).bind(...hashes).all();
    codes.forEach((c, i) => {
      const t = results.find(r => r.code === hashes[i]);
      const code = c.replace(/(.{4})(?=.)/g, '$1-');
      if (t) mine.push({ code, ...forPerson(t) }); else gone.push(code);
    });
    mine.sort((a, b) => b.updated - a.updated);
  }
  const { results } = await db.prepare('SELECT id, open, waiting, updated FROM tickets WHERE ip = ?1 AND updated > ?2 ORDER BY updated DESC LIMIT 20')
    .bind(await fingerprint(db, 'ip', ip), Date.now() - 90 * DAY).all();
  const near = results.filter(r => !mine.some(m => m.id === r.id)).map(r => ({ id: r.id, open: !!r.open, waiting: !!r.waiting, updated: r.updated }));
  return { mine, near, gone };
}

// ---------- the team (founder panel) ----------

const TEAM_ROW = `${COLUMNS}, ${LAST}, substr(ip, 1, 6) AS person, (SELECT COUNT(*) FROM ticket_msgs m WHERE m.ticket = tickets.id) AS count`;

async function teamRead(db, id) {
  const t = await db.prepare(`SELECT ${TEAM_ROW} FROM tickets WHERE id = ?1`).bind(id).first();
  if (!t) throw new Refused('unknown', 404);
  const [messages, others] = await db.batch([
    messagesOf(db, id),
    db.prepare('SELECT id, subject, open FROM tickets WHERE id != ?1 AND ip = (SELECT ip FROM tickets WHERE id = ?1) ORDER BY id DESC LIMIT 20').bind(id),
  ]);
  return { ticket: forTeam(t), messages: shown(messages.results), others: others.results.map(o => ({ id: o.id, subject: o.subject, open: !!o.open })) };
}

async function team(db, request, input) {
  const bearer = (request.headers.get('Authorization') || '').match(/^Bearer ([0-9a-f]{64})$/);
  const hash = bearer && hex(new Uint8Array(await crypto.subtle.digest('SHA-256', utf8(bearer[1]))));
  if (!hash || !await db.prepare('SELECT 1 AS ok FROM ticket_keys WHERE name = ?1 AND until > ?2').bind('team:' + hash, Date.now()).first()) throw new Refused('key', 401);

  if (input.do === 'list') {
    const { results } = await db.prepare(`SELECT ${TEAM_ROW} FROM tickets ORDER BY open DESC, updated DESC LIMIT 300`).all();
    return { tickets: results.map(forTeam) };
  }
  const id = Number(input.id), now = Date.now();
  if (!Number.isInteger(id) || id < 1) throw new Refused('unknown', 404);
  if (input.do === 'read') return teamRead(db, id);
  if (input.do === 'reply') {
    const text = clean(input.text, MAX.answer);
    if (!text) throw new Refused('text');
    const [added] = await db.batch([
      db.prepare('INSERT INTO ticket_msgs (ticket, team, text, at) SELECT id, 1, ?2, ?3 FROM tickets WHERE id = ?1 AND open = 1').bind(id, text, now),
      input.close
        ? db.prepare('UPDATE tickets SET waiting = 0, open = 0, closed = ?2, updated = ?2 WHERE id = ?1 AND open = 1').bind(id, now)
        : db.prepare('UPDATE tickets SET waiting = 0, updated = ?2 WHERE id = ?1 AND open = 1').bind(id, now),
    ]);
    if (!added.meta.changes) { await teamRead(db, id); throw new Refused('closed', 409); }
    return teamRead(db, id);
  }
  if (input.do === 'close') {
    await db.prepare('UPDATE tickets SET open = 0, waiting = 0, closed = ?2, updated = ?2 WHERE id = ?1 AND open = 1').bind(id, now).run();
    return teamRead(db, id);
  }
  if (input.do === 'open') {
    await db.prepare('UPDATE tickets SET open = 1, closed = 0, updated = ?2, waiting = (SELECT 1 - team FROM ticket_msgs WHERE ticket = ?1 ORDER BY id DESC LIMIT 1) WHERE id = ?1 AND open = 0').bind(id, now).run();
    return teamRead(db, id);
  }
  if (input.do === 'delete') {
    await db.batch([
      db.prepare('DELETE FROM ticket_msgs WHERE ticket = ?1').bind(id),
      db.prepare('DELETE FROM tickets WHERE id = ?1').bind(id),
    ]);
    return { ok: true };
  }
  throw new Refused('action');
}

// ---------- HTTP ----------

// Reads the JSON sent, without ever holding more than MAX.body bytes.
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
  const db = env.STATS, action = url.pathname.slice('/api/tickets/'.length);
  if (!db) throw new Refused('off', 503);
  if (url.pathname === '/api/tickets') return { ok: true };
  if (request.method !== 'POST') throw new Refused('method', 405);
  if (action !== 'team' && request.headers.get('Origin') !== url.origin) throw new Refused('origin', 403);
  const input = await received(request);
  const run = () => {
    const ip = network(request.headers.get('CF-Connecting-IP') || '');
    if (action === 'team') return team(db, request, input);
    if (action === 'new') return open(db, ip, input);
    if (action === 'list') return list(db, ip, input);
    if (action === 'read') return read(db, input.code);
    if (action === 'reply') return reply(db, input.code, input.text);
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

export async function tickets(request, env, url, securityHeaders) {
  const answer = (value, status) => new Response(JSON.stringify(value), {
    status, headers: { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store', ...securityHeaders },
  });
  try {
    return answer(await route(request, env, url), 200);
  } catch (e) {
    if (e instanceof Refused) return answer({ error: e.code }, e.status);
    console.error('tickets', e);
    return answer({ error: 'server' }, 500);
  }
}

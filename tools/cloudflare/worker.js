
// allcords.com: sends http:// to https:// and adds the security headers to every
// file of allcords-site (served through the ASSETS binding, _redirects included).
import { tickets } from './tickets.js';
import { support } from './support.js';

const SECURITY_HEADERS = {
  'Strict-Transport-Security': 'max-age=31536000; includeSubDomains',
  'Content-Security-Policy': [
    "default-src 'self'",
    "script-src 'self'",
    "style-src 'self'",
    "img-src 'self' data:",
    "connect-src 'self'",
    "font-src 'self'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
    "frame-ancestors 'none'",
    'upgrade-insecure-requests',
  ].join('; '),
  'X-Content-Type-Options': 'nosniff',
  'X-Frame-Options': 'DENY',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'Permissions-Policy': 'camera=(), microphone=(), geolocation=(), payment=(), usb=(), interest-cohort=()',
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Resource-Policy': 'same-origin',
};

// Statistics (STATS = Cloudflare D1 database). One counter per day and kind, nothing else:
// no IP address, no cookie, no identifier. Read by the founder panel with wrangler.
//   visit            a page of the site opened in a browser (bots excluded)
//   download:<ver>   Allcords.exe downloaded from the site
//   update:<ver>     Allcords.exe downloaded by the app's updater
const BOTS = /bot|crawl|spider|slurp|preview|facebookexternalhit|discord|telegram|whatsapp|curl|wget|python|go-http|headless|lighthouse|monitor/i;

function statKind(request, url, response) {
  if (request.method !== 'GET' || !response.ok) return null;
  const ua = request.headers.get('User-Agent') || '';
  const exe = url.pathname.match(/^\/allcords\/(\d+(?:\.\d+){1,2})\/Allcords\.exe$/);
  if (exe) {
    // The check that follows each release is not a user.
    if (ua.startsWith('Allcords-publish-check')) return null;
    // A resumed download (Range from the middle) is the same download: count only its start.
    const range = request.headers.get('Range');
    if (range && !/^bytes=0-/.test(range)) return null;
    // The app's own updater is never a robot, whatever the filter below says.
    if (ua.startsWith('Allcords/')) return 'update:' + exe[1];
    // A crawler, a scanner or a script fetching an .exe is not someone installing
    // Allcords. Without this, something asking for the same old version about
    // eighty times a day made it look more downloaded than every other version
    // put together, and the number was useless for judging the real audience.
    if (!ua || BOTS.test(ua)) return null;
    return 'download:' + exe[1];
  }
  const page = url.pathname === '/' || (url.pathname.endsWith('.html') && url.pathname !== '/404.html');
  const browser = request.headers.get('Sec-Fetch-Dest') === 'document' || (request.headers.get('Accept') || '').includes('text/html');
  if (page && browser && ua && !BOTS.test(ua)) return 'visit';
  return null;
}

async function count(db, kind) {
  const day = new Date().toISOString().slice(0, 10);
  const add = () => db.prepare('INSERT INTO hits (day, kind, n) VALUES (?1, ?2, 1) ON CONFLICT (day, kind) DO UPDATE SET n = n + 1').bind(day, kind).run();
  try {
    await add();
  } catch (e) {
    if (!String(e).includes('no such table')) throw e;
    await db.exec('CREATE TABLE IF NOT EXISTS hits (day TEXT NOT NULL, kind TEXT NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (day, kind))');
    await add();
  }
}

// --- Join the Allcords server --------------------------------------------------
// Allcords shows Discord's own "Authorize" window for the Allcords bot (scopes
// identify + guilds.join). Only after the person clicks Authorize does Discord give
// a one-time code; here it is exchanged, the person is added to the Allcords server
// and the access token is thrown away. Nothing is stored.
// Settings: DISCORD_CLIENT_ID (var), DISCORD_CLIENT_SECRET and DISCORD_BOT_TOKEN (secrets).
const JOIN_GUILD = '1570916001107673289';
const JOIN_REDIRECT = 'https://allcords.com/join';
const JOIN_ORIGINS = ['https://discord.com', 'https://ptb.discord.com', 'https://canary.discord.com'];

function joinHeaders(request) {
  const origin = request.headers.get('Origin');
  const h = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', Vary: 'Origin', ...SECURITY_HEADERS };
  if (JOIN_ORIGINS.includes(origin)) {
    h['Access-Control-Allow-Origin'] = origin;
    h['Access-Control-Allow-Methods'] = 'GET, POST';
    h['Access-Control-Allow-Headers'] = 'Content-Type';
  }
  return h;
}

async function join(request, env, url) {
  const headers = joinHeaders(request);
  const reply = (body, status = 200) => new Response(JSON.stringify(body), { status, headers });
  if (request.method === 'OPTIONS') return new Response(null, { status: 204, headers });
  const ready = env.DISCORD_CLIENT_ID && env.DISCORD_CLIENT_SECRET && env.DISCORD_BOT_TOKEN;
  if (url.pathname === '/api/join/config' && request.method === 'GET') {
    return ready ? reply({ clientId: env.DISCORD_CLIENT_ID, redirectUri: JOIN_REDIRECT, scopes: ['identify', 'guilds.join'] }) : reply({ error: 'off' }, 503);
  }
  if (url.pathname !== '/api/join' || request.method !== 'POST') return reply({ error: 'not found' }, 404);
  if (!JOIN_ORIGINS.includes(request.headers.get('Origin'))) return reply({ error: 'origin' }, 403);
  if (!ready) return reply({ error: 'off' }, 503);
  let code = '';
  try { code = String((await request.json()).code || ''); } catch (e) { }
  if (!/^[\w-]{10,100}$/.test(code)) return reply({ error: 'code' }, 400);

  const tokenRes = await fetch('https://discord.com/api/v10/oauth2/token', {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({ client_id: env.DISCORD_CLIENT_ID, client_secret: env.DISCORD_CLIENT_SECRET, grant_type: 'authorization_code', code, redirect_uri: JOIN_REDIRECT }),
  });
  if (!tokenRes.ok) return reply({ error: 'authorize' }, 400);
  const grant = await tokenRes.json();
  if (!String(grant.scope || '').split(' ').includes('guilds.join')) return reply({ error: 'scope' }, 400);
  try {
    const meRes = await fetch('https://discord.com/api/v10/users/@me', { headers: { Authorization: `Bearer ${grant.access_token}` } });
    if (!meRes.ok) return reply({ error: 'user' }, 400);
    const me = await meRes.json();
    const add = await fetch(`https://discord.com/api/v10/guilds/${JOIN_GUILD}/members/${me.id}`, {
      method: 'PUT',
      headers: { Authorization: `Bot ${env.DISCORD_BOT_TOKEN}`, 'Content-Type': 'application/json' },
      body: JSON.stringify({ access_token: grant.access_token }),
    });
    // 201: added, 204: already a member.
    if (add.status === 201 || add.status === 204) return reply({ ok: true, joined: add.status === 201, guildId: JOIN_GUILD });
    console.error('join', add.status, (await add.text()).slice(0, 200));
    return reply({ error: 'join' }, 502);
  } finally {
    // The access token is not kept: revoke it now that it has been used once.
    fetch('https://discord.com/api/v10/oauth2/token/revoke', {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({ client_id: env.DISCORD_CLIENT_ID, client_secret: env.DISCORD_CLIENT_SECRET, token: grant.access_token, token_type_hint: 'access_token' }),
    }).catch(() => { });
  }
}

// Showings and clicks of the encarts listed in sponsors.json, so an encart sold
// directly can be billed on real numbers. Only the encart's name travels: the
// app sends nothing about the person looking at it, and nothing is stored here
// but a counter per encart and per day.
async function adEvent(env, url) {
  const nothing = new Response(null, { status: 204, headers: { 'Cache-Control': 'no-store', ...SECURITY_HEADERS } });
  if (!env.STATS) return nothing;
  const id = String(url.searchParams.get('id') || '');
  const event = String(url.searchParams.get('e') || '');
  // A name the app itself accepts, and one of the two events: nothing else counts.
  if (!/^[\w-]{1,64}$/.test(id) || (event !== 'view' && event !== 'click')) return nothing;
  await count(env.STATS, `ad-${event}:${id}`).catch(e => console.error('stats', e));
  return nothing;
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.protocol === 'http:') {
      url.protocol = 'https:';
      return Response.redirect(url.toString(), 301);
    }
    if (url.pathname === '/api/join' || url.pathname === '/api/join/config') return join(request, env, url);
    if (url.pathname === '/api/ad' && request.method === 'GET') return adEvent(env, url);
    if (url.pathname === '/api/tickets' || url.pathname.startsWith('/api/tickets/')) return tickets(request, env, url, SECURITY_HEADERS)
    if (url.pathname === '/api/support' || url.pathname.startsWith('/api/support/')) return support(request, env, url, SECURITY_HEADERS);
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return new Response('Method not allowed', { status: 405, headers: { Allow: 'GET, HEAD', ...SECURITY_HEADERS } });
    }
    const response = await env.ASSETS.fetch(request);
    const headers = new Headers(response.headers);
    for (const [name, value] of Object.entries(SECURITY_HEADERS)) headers.set(name, value);
    // Plugins are shown as text in the "View code" dialog and downloaded, never run by the page.
    if (url.pathname.startsWith('/plugins/files/')) headers.set('Content-Disposition', 'attachment');
    // Announcements and the update manifest must reach users at once; a released .exe never changes.
    const path = url.pathname;
    // A page has no extension in its address (/support): its type says that it is one.
    const page = path === '/' || path.endsWith('.html') || (response.headers.get('Content-Type') || '').startsWith('text/html');
    if (/\.json$/.test(path) || page) headers.set('Cache-Control', 'no-cache');
    else if (/^\/allcords\/\d+(\.\d+){1,2}\//.test(path)) headers.set('Cache-Control', 'public, max-age=31536000, immutable');
    else if (response.ok) headers.set('Cache-Control', 'public, max-age=3600');
    // Counted after the answer is sent: a statistics problem never slows or breaks the site.
    const kind = env.STATS && statKind(request, url, response);
    if (kind) ctx.waitUntil(count(env.STATS, kind).catch(e => console.error('stats', e)));
    return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
  },
};

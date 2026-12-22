const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
const coarse = matchMedia('(pointer: coarse)').matches;
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
// Inline styles are not allowed by the site's CSP: they are set through the DOM instead.
const applyStyles = root => root.querySelectorAll('[data-style]').forEach(el => { el.style.cssText += ';' + el.dataset.style; el.removeAttribute('data-style'); });
applyStyles(document);
// Only same-site paths, in-page anchors and https:// links are ever put in an href.
const safeLink = u => { u = String(u ?? '').trim(); return /^(#[\w-]*|\/(?!\/)[\w\-./?=&%#]*|https:\/\/[^\s"'<>]+)$/.test(u) ? u : ''; };
const pluginFile = u => /^\/plugins\/files\/[\w.-]+\.js$/.test(String(u ?? '')) ? u : '';

// ---------- header, progress, mobile menu, nav pill ----------
const top_ = $('#top'), prog = $('#progress');
const onScroll = () => {
  top_.classList.toggle('scrolled', scrollY > 8);
  const h = document.documentElement.scrollHeight - innerHeight;
  prog.style.setProperty('--p', h > 0 ? (scrollY / h).toFixed(4) : 0);
};
addEventListener('scroll', onScroll, {passive: true}); onScroll();
$('#menu').onclick = () => { const o = document.body.classList.toggle('open'); $('#menu').setAttribute('aria-expanded', o); };
$$('#nav a').forEach(a => a.addEventListener('click', () => document.body.classList.remove('open')));
const pill = $('#pill');
$$('#nav a').forEach(a => a.addEventListener('mouseenter', () => { pill.style.left = a.offsetLeft + 'px'; pill.style.width = a.offsetWidth + 'px'; pill.style.opacity = 1; }));
$('#nav').addEventListener('mouseleave', () => pill.style.opacity = 0);
const navLinks = $$('#nav a[href^="#"]');
const navObserver = new IntersectionObserver(es => es.forEach(e => { if (e.isIntersecting) navLinks.forEach(a => a.classList.toggle('on', a.getAttribute('href') === '#' + e.target.id)); }), {rootMargin: '-45% 0px -50% 0px'});
['features', 'plugins', 'switch', 'faq'].forEach(id => navObserver.observe(document.getElementById(id)));

// ---------- announcement (site.json, edited from the founder panel) ----------
fetch('/site.json', {cache: 'no-store'}).then(r => r.ok ? r.json() : null).then(s => {
  const a = s && s.announcement;
  if (!a || !a.enabled || !a.text) return;
  const key = 'allcords-announce:' + a.text;
  try { if (localStorage.getItem(key)) return; } catch (e) {}
  const link = safeLink(a.link);
  $('#announce-text').innerHTML = link ? `<a href="${esc(link)}">${esc(a.text)}</a>` : esc(a.text);
  $('#announce').classList.add('on');
  $('#announce-x').onclick = () => { $('#announce').classList.remove('on'); try { localStorage.setItem(key, '1'); } catch (e) {} };
}).catch(() => {});

// ---------- release line ----------
fetch('/allcords/latest.json', {cache: 'no-store'}).then(r => r.ok ? r.json() : null).then(m => {
  if (!m || !m.version) return;
  const mb = m.size ? ' · ' + (m.size / 1048576).toFixed(1) + ' MB' : '';
  $$('[data-release]').forEach(el => el.textContent = 'Version ' + m.version + mb + ' · Windows 10 / 11 · Free');
  if (m.notes) $('#release-notes').textContent = 'Version ' + m.version + ' — ' + m.notes;
}).catch(() => {});

// ---------- support: a dot on the link when the team has answered ----------
// Asked only by a browser that has written to support (support.js keeps its codes here).
try {
  const codes = JSON.parse(localStorage.getItem('allcords-support') || '[]');
  if (codes.length) fetch('/api/tickets/list', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({codes})})
    .then(r => r.ok ? r.json() : null).then(l => {
      if (!l || !l.mine.some(t => t.unread)) return;
      $('#nav-support').classList.add('news'); $('#nav-support').title = 'Support has answered you';
      $('#menu').classList.add('news');
    }).catch(() => {});
} catch (e) {}

// ---------- reveal ----------
const io = new IntersectionObserver(es => es.forEach(e => { if (e.isIntersecting) { e.target.classList.add('show'); io.unobserve(e.target); } }), {threshold: .1, rootMargin: '0px 0px -40px 0px'});
function reveal(root) {
  (root || document).querySelectorAll('[data-reveal]:not(.show)').forEach(el => {
    const p = el.parentNode;
    if (p && p.classList && (p.classList.contains('bento') || p.classList.contains('pl-grid')))
      el.style.setProperty('--rd', ([...p.children].indexOf(el) % 3) * .08 + 's');
    still ? el.classList.add('show') : io.observe(el);
  });
}
reveal();

// ---------- rotating word ----------
if (!still) { const words = $$('#rotator i'); let w = 0;
  setInterval(() => { if (document.hidden) return; const cur = words[w]; cur.classList.remove('on'); cur.classList.add('out'); w = (w + 1) % words.length;
    const nx = words[w]; nx.classList.remove('out'); void nx.offsetWidth; nx.classList.add('on'); setTimeout(() => cur.classList.remove('out'), 700); }, 2400); }

// ---------- live demo ----------
const ACCS = [
  {tag: 'G', name: '@gaming', server: 'Night Raid', chans: ['general', 'clips', 'lfg', 'voice-chat'], msgs: [['K', 'kairo', 'anyone up for ranked?'], ['L', 'lumi', 'in 5, grabbing water'], ['K', 'kairo', 'bet. lobby open']]},
  {tag: 'W', name: '@work', server: 'Studio North', chans: ['announcements', 'design', 'standup', 'random'], msgs: [['M', 'maya', 'new mockups are in #design'], ['T', 'theo', 'looks great, shipping friday?'], ['M', 'maya', 'friday it is']]},
  {tag: 'F', name: '@friends', server: 'The Couch', chans: ['general', 'memes', 'movie-night'], msgs: [['R', 'rin', 'movie tonight at 9?'], ['S', 'sam', 'only if it is not another horror one'], ['R', 'rin', 'no promises']]},
  {tag: 'C', name: '@community', server: 'Pixel Club', chans: ['welcome', 'showcase', 'feedback', 'events'], msgs: [['A', 'ash', 'contest results are live!'], ['N', 'nova', 'congrats to everyone'], ['A', 'ash', 'next theme: neon']]},
];
const BADGES = [0, 3, 0, 12];
const rail = $('#rail'), ind = $('#ind');
ACCS.forEach((a, i) => {
  if (i === ACCS.length - 1) { const s = document.createElement('span'); s.className = 'sep'; rail.appendChild(s); }
  const b = document.createElement('button'); b.className = 'acc'; b.textContent = a.tag; b.setAttribute('aria-label', 'Switch to ' + a.name);
  if (BADGES[i]) { const d = document.createElement('span'); d.className = 'badge'; d.textContent = BADGES[i]; b.appendChild(d); }
  b.onclick = () => pick(i, true);
  rail.appendChild(b);
});
let cur = -1, auto = null, typingTimer = null, demoOn = true;
function pick(i, user) {
  if (i === cur) return; cur = i; const a = ACCS[i], btns = $$('#rail .acc');
  btns.forEach((b, k) => b.classList.toggle('on', k === i));
  ind.style.top = (btns[i].offsetTop + 2) + 'px';
  $('#demo-acc').textContent = a.name;
  $('#chans').innerHTML = `<div class="srv">${a.server}<span class="mono">▾</span></div>` + a.chans.map((c, k) => `<div class="ch${k === 0 ? ' on' : ''}" data-style="animation-delay:${k * .05}s">${c}</div>`).join('');
  $('#chat-head').textContent = a.chans[0];
  $('#msgs').innerHTML = a.msgs.map((m, k) => `<div class="msg" data-style="animation-delay:${k * .12}s"><span class="av">${m[0]}</span><div><b>${m[1]}</b><small>today</small><p>${m[2]}</p></div></div>`).join('');
  applyStyles($('#chans')); applyStyles($('#msgs'));
  const t = $('#toast-demo'); t.textContent = 'Switched to ' + a.name; t.classList.add('on'); clearTimeout(t._h); t._h = setTimeout(() => t.classList.remove('on'), 1400);
  typeLine('Message #' + a.chans[0]);
  if (user) { clearInterval(auto); auto = null; clearTimeout(pick._r); pick._r = setTimeout(startAuto, 8000); }
}
function typeLine(text) {
  clearInterval(typingTimer); const el = $('#typing'); el.textContent = ''; if (still) { el.textContent = text; return; }
  let k = 0; typingTimer = setInterval(() => { el.textContent = text.slice(0, ++k); if (k >= text.length) clearInterval(typingTimer); }, 35);
}
function startAuto() { if (auto || still) return; auto = setInterval(() => { if (!document.hidden && demoOn) pick((cur + 1) % ACCS.length); }, 3600); }
pick(0); startAuto();

// ---------- stats count-up ----------
const counters = new IntersectionObserver(es => es.forEach(e => {
  if (!e.isIntersecting) return; counters.unobserve(e.target);
  const el = e.target, end = +el.dataset.count, suffix = el.dataset.suffix || '', t1 = performance.now();
  if (!end || still) { el.textContent = end + suffix; return; }
  (function tick(now) { const k = Math.min(1, (now - t1) / 1200); el.textContent = Math.round(end * (1 - Math.pow(1 - k, 3))) + suffix; if (k < 1) requestAnimationFrame(tick); })(t1);
}), {threshold: .6});

// ---------- plugins catalog (edited from the founder panel) ----------
const CAT_LABEL = {Interface: 'Interface', Themes: 'Themes', Utilities: 'Utilities', Privacy: 'Privacy', Fun: 'Fun'};
let PLUGINS = [], catSel = '';
fetch('/plugins/catalog.json', {cache: 'no-store'}).then(r => r.ok ? r.json() : {plugins: []}).then(c => {
  // Entries with a missing name/id or a file outside /plugins/files are ignored.
  PLUGINS = (Array.isArray(c.plugins) ? c.plugins : [])
    .filter(p => p && typeof p.name === 'string' && /^[\w-]+$/.test(p.id || '') && pluginFile(p.file))
    .map(p => ({...p, featured: !!p.featured, size: Number(p.size) || 0, category: String(p.category || 'Utilities'), description: String(p.description || ''), author: String(p.author || ''), version: String(p.version || '')}))
    .sort((a, b) => (b.featured - a.featured) || a.name.localeCompare(b.name));
  $('#pl-none').style.display = PLUGINS.length ? 'none' : 'block';
  const cats = [...new Set(PLUGINS.map(p => p.category))];
  $('#chips').insertAdjacentHTML('beforeend', cats.map(c => `<button class="chip" data-cat="${esc(c)}">${esc(CAT_LABEL[c] || c)}</button>`).join(''));
  $$('#chips .chip').forEach(b => b.onclick = () => { catSel = b.dataset.cat; $$('#chips .chip').forEach(x => x.classList.toggle('on', x === b)); filter(); });
  $('#pl-grid').innerHTML = PLUGINS.map(p => `<article class="pl" data-reveal data-cat="${esc(p.category)}" data-q="${esc((p.name + ' ' + p.description + ' ' + p.author).toLowerCase())}">
      <div class="top-row"><span class="cat">${esc(CAT_LABEL[p.category] || p.category)}</span>${p.featured ? '<span class="star">Featured</span>' : ''}</div>
      <h3>${esc(p.name)}</h3><p>${esc(p.description)}</p>
      <div class="meta"><span>v${esc(p.version)}</span><span>by ${esc(p.author)}</span><span>${(p.size / 1024).toFixed(1)} KB</span></div>
      <div class="acts"><a class="btn btn-light" href="${esc(p.file)}" download="${esc(p.id)}.js"><svg><use href="#i-dl"/></svg>Download</a><button class="btn btn-line" data-code="${esc(p.id)}"><svg><use href="#i-code"/></svg>View code</button></div></article>`).join('');
  $('[data-plugins]').dataset.count = PLUGINS.length;
  $$('[data-code]').forEach(b => b.onclick = () => showCode(PLUGINS.find(p => p.id === b.dataset.code)));
  spotlight('.pl'); reveal($('#pl-grid')); filter();
}).catch(() => { $('#pl-none').style.display = 'block'; }).finally(() => $$('[data-count]').forEach(el => counters.observe(el)));
function filter() {
  const q = $('#pl-search').value.toLowerCase().trim(); let n = 0;
  $$('.pl').forEach(el => { const ok = (!catSel || el.dataset.cat === catSel) && (!q || el.dataset.q.includes(q)); el.classList.toggle('hide', !ok); if (ok) n++; });
  $('#pl-empty').style.display = n || !PLUGINS.length ? 'none' : 'block';
}
$('#pl-search').addEventListener('input', filter);
async function showCode(p) {
  if (!p) return; const d = $('#code-dlg'); $('#code-title').textContent = p.name + ' — ' + p.id + '.js'; $('#code-body').textContent = 'Loading…'; d.showModal();
  try { const r = await fetch(pluginFile(p.file)); if (!r.ok) throw 0; $('#code-body').textContent = await r.text(); } catch (e) { $('#code-body').textContent = 'Could not load the file.'; }
}
$('#code-x').onclick = () => $('#code-dlg').close();
$('#code-dlg').addEventListener('click', e => { if (e.target.id === 'code-dlg') e.target.close(); });

// ---------- FAQ: one open at a time ----------
$$('.faq details').forEach(d => d.addEventListener('toggle', () => { if (d.open) $$('.faq details').forEach(o => o !== d && (o.open = false)); }));

// ---------- spotlight + tilt + keys ----------
function spotlight(sel) { $$(sel).forEach(el => el.addEventListener('pointermove', e => { const r = el.getBoundingClientRect(); el.style.setProperty('--x', e.clientX - r.left + 'px'); el.style.setProperty('--y', e.clientY - r.top + 'px'); })); }
spotlight('.tile');
if (!coarse && !still) $$('.tilt').forEach(el => {
  el.addEventListener('pointermove', e => { const r = el.getBoundingClientRect(); el.style.setProperty('--ty', ((e.clientX - r.left) / r.width - .5) * 14 + 'deg'); el.style.setProperty('--tx', -((e.clientY - r.top) / r.height - .5) * 14 + 'deg'); });
  el.addEventListener('pointerleave', () => { el.style.setProperty('--tx', '0deg'); el.style.setProperty('--ty', '0deg'); });
});
if (!still) { const ks = $$('#keys kbd'); let on = false;
  new IntersectionObserver(([e]) => on = e.isIntersecting).observe($('#keys'));
  setInterval(() => { if (!on || document.hidden) return; ks.forEach((k, i) => { setTimeout(() => k.classList.add('press'), i * 140); setTimeout(() => k.classList.remove('press'), 700 + i * 60); }); }, 2600); }

// ---------- hero: spotlight, 3D logo, demo unfold (paused off-screen) ----------
if (!still) {
  const hero = $('#hero'), tilt = $('#l3tilt'), demo = $('#demo');
  let tx = 8, ty = -14, cx = 8, cy = -14, gx = 30, gy = 20, t0 = performance.now(), pointed = false, heroOn = true, running = false;
  hero.addEventListener('pointermove', e => {
    const r = hero.getBoundingClientRect(); hero.style.setProperty('--mx', (e.clientX - r.left) / r.width * 100 + '%'); hero.style.setProperty('--my', (e.clientY - r.top) / r.height * 100 + '%');
    const l = tilt.getBoundingClientRect(), lx = (e.clientX - (l.left + l.width / 2)) / innerWidth, ly = (e.clientY - (l.top + l.height / 2)) / innerHeight;
    ty = Math.max(-35, Math.min(35, lx * 70)); tx = Math.max(-30, Math.min(30, -ly * 60)); gx = 50 + lx * 120; gy = 50 + ly * 120; pointed = true;
  });
  hero.addEventListener('pointerleave', () => pointed = false);
  const kick = () => { if (!running && heroOn && !document.hidden) { running = true; requestAnimationFrame(loop); } };
  function loop(now) {
    if (!heroOn || document.hidden) { running = false; return; }
    if (!pointed) { const k = (now - t0) / 1000; ty = Math.sin(k * .6) * 18 - 6; tx = Math.cos(k * .45) * 8 + 4; gx = 35 + Math.sin(k * .6) * 25; gy = 25; }
    cx += (tx - cx) * .08; cy += (ty - cy) * .08;
    tilt.style.setProperty('--rx', cx.toFixed(2) + 'deg'); tilt.style.setProperty('--ry', cy.toFixed(2) + 'deg');
    tilt.style.setProperty('--gx', gx + '%'); tilt.style.setProperty('--gy', gy + '%');
    requestAnimationFrame(loop);
  }
  new IntersectionObserver(([e]) => { heroOn = e.isIntersecting; demoOn = heroOn; hero.classList.toggle('paused', !heroOn); kick(); }).observe(hero);
  document.addEventListener('visibilitychange', kick); kick();
  const unfold = () => { const r = demo.getBoundingClientRect(), p = Math.min(1, Math.max(0, (innerHeight - r.top) / (innerHeight * .8)));
    demo.style.setProperty('--sx', (20 * (1 - p)).toFixed(2) + 'deg'); demo.style.setProperty('--ss', (.93 + .07 * p).toFixed(3)); };
  addEventListener('scroll', unfold, {passive: true}); addEventListener('resize', unfold); unfold();
}

// ---------- home mock: the app's new home, with the same soft answers ----------
if ($('#home')) {
  // A press: a short flash on the control and a gold wave from the point touched.
  const press = e => {
    if (still) return;
    const b = e.currentTarget, r = b.getBoundingClientRect(), d = Math.hypot(r.width, r.height) * 2;
    const flash = document.createElement('span'); flash.className = 'ah-flash';
    const wave = document.createElement('span'); wave.className = 'ah-ripple';
    wave.style.width = wave.style.height = d + 'px';
    wave.style.left = (e.clientX - r.left - d / 2) + 'px'; wave.style.top = (e.clientY - r.top - d / 2) + 'px';
    b.append(flash, wave); setTimeout(() => { flash.remove(); wave.remove(); }, 500);
  };
  $$('#home button').forEach(b => b.addEventListener('pointerdown', press));
  // The + opens four profiles around it; any click elsewhere folds them back.
  const radial = $('.ah-radial'), plus = $('.ah-plus');
  const fold = open => { radial.classList.toggle('open', open); plus.setAttribute('aria-expanded', String(open)); };
  plus.addEventListener('click', () => fold(!radial.classList.contains('open')));
  document.addEventListener('click', e => { if (!radial.contains(e.target)) fold(false); });
  // Filters work like the app's: the other cards step back.
  $$('.ah-filters button').forEach(b => b.addEventListener('click', () => {
    $$('.ah-filters button').forEach(x => x.classList.toggle('on', x === b));
    $$('.ah-card').forEach(c => c.classList.toggle('hide', b.dataset.f !== 'all' && c.dataset.kind !== b.dataset.f));
  }));
}

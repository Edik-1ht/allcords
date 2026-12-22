// Support page: write to the team, read the answer, write back. The browser keeps the codes
// of the requests it sent, so the person finds them here without an account. The team calls
// them tickets: tools/cloudflare/tickets.js on the server, "Tickets" in the founder panel.
(() => {
  'use strict';
  const $ = s => document.querySelector(s);
  const root = $('#tk');
  const TOPICS = { bug: 'Bug in the app', install: 'Install or update', account: 'Account or sign-in', share: 'Screen share or sound', plugins: 'Plugins', other: 'Something else' };
  const ERRORS = {
    subject: 'Add a short subject, at least 3 characters.',
    text: 'Write what happens, even in a few words.',
    secret: 'This looks like a Discord token. Remove it: a token opens the account, and we never need it. If you shared it somewhere, change your Discord password.',
    limit: 'There are already several requests from your connection. Add a message to an open one, or ask in the Telegram group.',
    slow: 'That is a lot of messages in one hour. We have the others: try again a little later.',
    closed: 'This request has just been closed. Contact support again if the problem is still there.',
    unknown: 'No request has this code. Check its 12 characters.',
    size: 'This message is too long.',
    offline: 'No connection. Check your internet, then try again.',
    server: 'The site could not answer. Try again in a minute.',
  };

  // ---------- header (same behaviour as the home page) ----------
  const top = $('#top');
  const onScroll = () => top.classList.toggle('scrolled', scrollY > 8);
  addEventListener('scroll', onScroll, { passive: true }); onScroll();
  $('#menu').onclick = () => $('#menu').setAttribute('aria-expanded', document.body.classList.toggle('open'));

  // ---------- codes kept in this browser ----------
  const KEY = 'allcords-support';
  let memory = [], stored = true;
  const codes = () => {
    try { const list = JSON.parse(localStorage.getItem(KEY) || '[]'); return Array.isArray(list) ? list : []; } catch (e) { stored = false; return memory; }
  };
  const store = list => {
    memory = [...new Set(list)].slice(0, 20);
    try { localStorage.setItem(KEY, JSON.stringify(memory)); } catch (e) { stored = false; }
  };
  const tidy = code => (String(code).toUpperCase().replace(/[^A-Z0-9]/g, '').match(/.{1,4}/g) || []).join('-');

  async function call(action, data) {
    let r, answer;
    try {
      r = await fetch('/api/tickets/' + action, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
    } catch (e) { throw Object.assign(new Error(ERRORS.offline), { code: 'offline' }); }
    try { answer = await r.json(); } catch (e) { answer = {}; }
    if (r.ok) return answer;
    throw Object.assign(new Error(ERRORS[answer.error] || ERRORS.server), { code: answer.error || 'server' });
  }

  // ---------- small helpers ----------
  const el = (tag, className, text) => { const e = document.createElement(tag); if (className) e.className = className; if (text !== undefined) e.textContent = text; return e; };
  const full = t => new Date(t).toLocaleString('en', { dateStyle: 'medium', timeStyle: 'short' });
  const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
  const ago = t => {
    const s = Math.min(0, (t - Date.now()) / 1000);
    if (s > -60) return 'just now';
    if (s > -3600) return relative.format(Math.round(s / 60), 'minute');
    if (s > -86400) return relative.format(Math.round(s / 3600), 'hour');
    if (s > -604800) return relative.format(Math.round(s / 86400), 'day');
    return new Date(t).toLocaleDateString('en', { dateStyle: 'medium' });
  };
  const state = t => !t.open ? ['closed', 'Closed'] : t.waiting ? ['waiting', 'Waiting for the team'] : ['answered', 'Answered'];
  // The message goes right under the field it is about, else above the button.
  const fail = (box, e, field) => {
    box.textContent = e ? e.message : ''; box.hidden = !e;
    if (!field) { const send = box.parentElement.closest('form').querySelector('.tk-send'); if (send) send.before(box); return; }
    if (!e) { field.removeAttribute('aria-invalid'); return; }
    field.setAttribute('aria-invalid', 'true');
    if (field.parentElement.classList.contains('tk-field')) field.after(box);
    field.focus();
  };
  // Only https links written by the team become links: a visitor's text stays text.
  const written = (text, links) => {
    const p = el('p', 'text');
    if (!links) { p.textContent = text; return p; }
    let at = 0;
    for (const m of text.matchAll(/https:\/\/[^\s<>"']+[^\s<>"'.,;:!?)\]]/g)) {
      const a = el('a', '', m[0]); a.href = m[0]; a.target = '_blank'; a.rel = 'noopener noreferrer';
      p.append(text.slice(at, m.index), a); at = m.index + m[0].length;
    }
    p.append(text.slice(at));
    return p;
  };

  // ---------- views ----------
  let current = null; // code of the request on screen
  let known = 0;      // its messages already on screen: only the new ones are added

  function form(focus) {
    current = null;
    root.dataset.view = 'new';
    document.title = 'Support — Allcords';
    mark();
    if (focus) { scrollTo({ top: 0 }); $('#subject').focus({ preventScroll: true }); }
  }

  function draw({ ticket, messages }, code) {
    const list = $('#t-msgs'), other = code !== current;
    if (other) { known = 0; list.replaceChildren(); $('#t-sent').hidden = true; $('#answer').value = ''; fail($('#reply-error')); }
    current = code;
    root.dataset.view = 'talk';
    document.title = `#${ticket.id} ${ticket.subject} — Allcords`;
    $('#t-id').textContent = '#' + ticket.id;
    $('#t-topic').textContent = TOPICS[ticket.topic] || TOPICS.other;
    $('#t-date').textContent = 'Opened ' + full(ticket.created);
    $('#t-subject').textContent = ticket.subject;
    $('#t-code').textContent = code;
    const [kind, label] = state(ticket);
    $('#t-state').className = 'tk-state ' + kind; $('#t-state').textContent = label;
    messages.slice(known).forEach(m => {
      const li = el('li', m.team ? 'team' : 'me'), who = el('div', 'who');
      if (m.team) { const logo = el('img'); logo.src = '/img/logo-64.png'; logo.alt = ''; who.append(logo); }
      const time = el('time'); time.dateTime = new Date(m.at).toISOString(); time.title = full(m.at);
      who.append(el('b', '', m.team ? 'Allcords team' : 'You'), time);
      li.append(who, written(m.text, m.team));
      if (!other) li.classList.add('fresh');
      list.append(li);
    });
    known = messages.length;
    list.querySelectorAll('time').forEach(t => t.textContent = ago(new Date(t.dateTime).getTime()));
    $('#t-closed').hidden = ticket.open;
    $('#reply').hidden = !ticket.open;
    if (!ticket.open || messages[messages.length - 1].team) $('#t-sent').hidden = true;
    mark();
  }

  // Beside it: this browser's requests, then the others of the same connection.
  let lists = { mine: [], near: [] };
  const mark = () => document.querySelectorAll('#mine-list button').forEach(b => {
    const on = b.dataset.code === current;
    b.classList.toggle('on', on);
    if (on) b.setAttribute('aria-current', 'true'); else b.removeAttribute('aria-current');
  });
  function side() {
    const row = (t, title, unread) => {
      const li = el('li'), b = el('button', unread ? 'unread' : ''), small = el('small'), [kind, label] = state(t);
      b.type = 'button';
      small.append(el('span', kind, label), ' · ' + ago(t.updated));
      b.append(el('b', '', title), small); li.append(b);
      return [li, b];
    };
    $('#mine-list').replaceChildren(...lists.mine.map(t => {
      const [li, b] = row(t, `#${t.id} ${t.subject}`, t.unread && t.code !== current);
      b.dataset.code = t.code; b.onclick = () => show(t.code, true);
      return li;
    }));
    $('#near-list').replaceChildren(...lists.near.map(t => {
      const [li, b] = row(t, 'Request #' + t.id);
      b.onclick = () => { $('#code').placeholder = `Code of request #${t.id}`; $('#code').focus(); };
      return li;
    }));
    $('#mine').hidden = !lists.mine.length;
    $('#near').hidden = !lists.near.length;
    mark();
  }
  async function refresh() {
    const found = await call('list', { codes: codes() });
    if (found.gone.length) store(codes().filter(c => !found.gone.includes(tidy(c))));
    lists = found; side();
    return found;
  }

  async function show(code, moved) {
    const data = await call('read', { code });
    draw(data, code);
    const t = lists.mine.find(x => x.code === code);
    if (t) { Object.assign(t, data.ticket); side(); }
    if (moved) { scrollTo({ top: 0 }); $('#t-subject').focus({ preventScroll: true }); }
  }

  // ---------- actions ----------
  const busy = async (form, run) => {
    const b = form.querySelector('[type=submit]');
    if (b.disabled) return;
    b.disabled = true;
    try { await run(); } finally { b.disabled = false; }
  };

  $('#new').addEventListener('submit', e => {
    e.preventDefault();
    const f = e.target, error = $('#new-error'), field = { subject: f.subject, text: f.elements.text };
    fail(error, null, field.subject); fail(error, null, field.text);
    busy(f, async () => {
      try {
        const data = Object.fromEntries(new FormData(f));
        // A field no person can see: a robot that fills in everything stops here.
        if (data.website) return;
        for (const k of ['subject', 'text']) if (data[k].trim().length < (k === 'subject' ? 3 : 2)) throw Object.assign(new Error(ERRORS[k]), { code: k });
        const made = await call('new', data);
        store([made.code, ...codes()]);
        f.elements.subject.value = f.elements.text.value = '';
        draw(made, made.code);
        $('#t-sent').textContent = stored ? 'Sent to support. Come back to this page: the answer will be here.'
          : 'Sent to support. This browser keeps nothing: copy the link below now, it is the only way back to your request.';
        $('#t-sent').hidden = false;
        scrollTo({ top: 0 }); $('#t-subject').focus({ preventScroll: true });
        refresh().catch(() => {});
      } catch (err) { fail(error, err, field[err.code]); }
    });
  });

  $('#reply').addEventListener('submit', e => {
    e.preventDefault();
    const box = $('#answer'), error = $('#reply-error'), code = current;
    fail(error, null, box);
    busy(e.target, async () => {
      try {
        if (box.value.trim().length < 2) throw new Error(ERRORS.text);
        const data = await call('reply', { code, text: box.value });
        box.value = '';
        if (code === current) draw(data, code);
        refresh().catch(() => {});
      } catch (err) {
        if (err.code === 'closed') show(code).catch(() => {});
        fail(error, err, box);
      }
    });
  });
  $('#answer').addEventListener('keydown', e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $('#reply').requestSubmit(); } });

  $('#find').addEventListener('submit', e => {
    e.preventDefault();
    const box = $('#code'), error = $('#find-error'), code = tidy(box.value);
    fail(error, null, box);
    busy(e.target, async () => {
      try {
        if (code.length !== 14) throw new Error(ERRORS.unknown);
        await show(code, true);
        store([code, ...codes()]);
        box.value = '';
        refresh().catch(() => {});
      } catch (err) { fail(error, err, box); }
    });
  });

  $('#copy').addEventListener('click', async () => {
    const label = $('#copy span'), link = `${location.origin}/support#${current}`;
    try { await navigator.clipboard.writeText(link); label.textContent = 'Copied'; }
    catch (e) { $('#t-code').textContent = link; getSelection().selectAllChildren($('#t-code')); label.textContent = 'Press Ctrl + C'; }
    setTimeout(() => label.textContent = 'Copy the link', 2000);
  });
  document.querySelectorAll('[data-new]').forEach(b => b.addEventListener('click', () => form(true)));

  // ---------- start: a link with a code, else the request that has news, else the form ----------
  // The code leaves the address bar at once: it would stay in the history otherwise.
  function fromLink() {
    const code = tidy(location.hash.slice(1));
    if (code.length !== 14) return '';
    history.replaceState(null, '', location.pathname);
    return code;
  }
  async function start() {
    const link = fromLink();
    if (link || codes().length) root.dataset.view = 'wait';
    if (link) {
      try { await show(link); store([link, ...codes()]); refresh().catch(() => {}); return; }
      catch (e) { form(); fail($('#find-error'), e); }
    }
    try {
      const { mine } = await refresh();
      const next = mine.find(t => t.unread) || mine.find(t => t.open);
      if (next && !link) return await show(next.code);
    } catch (e) { fail($('#new-error'), codes().length ? e : null); }
    form();
  }
  addEventListener('hashchange', () => { if (tidy(location.hash.slice(1)).length === 14) start(); });

  // An answer appears by itself while the page is on screen.
  let last = Date.now();
  const look = () => {
    if (document.hidden || root.dataset.view === 'wait' || !(current || lists.mine.length)) return;
    last = Date.now();
    (current ? show(current) : refresh()).catch(() => {});
  };
  setInterval(look, 30000);
  document.addEventListener('visibilitychange', () => { if (Date.now() - last > 5000) look(); });
  start();
})();

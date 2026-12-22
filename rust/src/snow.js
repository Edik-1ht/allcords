// Allcords: during the Christmas season (1 December to 6 January), snow falls gently
// over Discord. A transparent canvas above the page that never takes clicks; it
// stops while the account is hidden and when the system asks for less motion.
(() => {
  if (window.top !== window || location.hostname !== 'discord.com' || window.__allcordsSnow) return;
  const now = new Date();
  if (!(now.getMonth() === 11 || (now.getMonth() === 0 && now.getDate() <= 6))) return;
  if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
  window.__allcordsSnow = true;

  // Flakes are drawn in a few brightness groups: one path and one fill per group,
  // instead of one per flake. The canvas uses at most 1.25 pixels per CSS pixel:
  // soft flakes need no more, and the page composites a much smaller layer.
  const GROUPS = [0.3, 0.45, 0.6, 0.8];
  const TAU = Math.PI * 2;
  const start = () => {
    const canvas = document.createElement('canvas');
    canvas.setAttribute('aria-hidden', 'true');
    canvas.style.cssText = 'position:fixed;inset:0;width:100vw;height:100vh;pointer-events:none;z-index:2147483646;contain:strict';
    document.documentElement.appendChild(canvas);
    const ctx = canvas.getContext('2d', { alpha: true });
    let width = 0, height = 0, ratio = 1, flakes = [];

    // Flakes are reused when they leave the screen, so the page never collects garbage for them.
    const respawn = (f, anywhere = false) => {
      const near = Math.random() < 0.1;
      f.x = Math.random() * width;
      f.y = anywhere ? Math.random() * height : -10;
      f.r = near ? 2.6 + Math.random() * 1.6 : 0.8 + Math.random() * 1.5;
      f.speed = near ? 38 + Math.random() * 22 : 14 + Math.random() * 26;
      f.sway = 4 + Math.random() * 10;
      f.phase = Math.random() * TAU;
      f.rate = 0.4 + Math.random() * 0.8;
      f.group = near ? 0 : 1 + Math.floor(Math.random() * 3);
      f.near = near;
      f.cx = f.x;
      return f;
    };
    const flake = (anywhere) => respawn({}, anywhere);
    const resize = () => {
      ratio = Math.min(window.devicePixelRatio || 1, 1.25);
      width = window.innerWidth;
      height = window.innerHeight;
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
      const count = Math.max(20, Math.min(120, Math.round(width * height / 15000)));
      while (flakes.length < count) flakes.push(flake(true));
      flakes.length = count;
    };
    resize();
    window.addEventListener('resize', resize);

    let last = performance.now(), frame = 0;
    const draw = (time) => {
      frame = 0;
      // 30 images par seconde : l'oeil ne voit pas la difference sur des flocons
      // qui tombent, et un ecran a 75 ou 144 Hz ne fait plus le double de travail.
      if (time - last < 31) { schedule(); return; }
      const dt = Math.min(0.05, (time - last) / 1000);
      last = time;
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      ctx.clearRect(0, 0, width, height);
      for (const f of flakes) {
        f.y += f.speed * dt;
        f.phase += f.rate * dt;
        if (f.y > height + 10) respawn(f);
        f.cx = f.x + Math.sin(f.phase) * f.sway;
      }
      // One path and one fill per brightness group; nothing is allocated per frame.
      ctx.fillStyle = '#fff';
      ctx.globalAlpha = 0.08;
      ctx.beginPath();
      for (const f of flakes) {
        if (!f.near) continue;
        ctx.moveTo(f.cx + f.r * 1.8, f.y);
        ctx.arc(f.cx, f.y, f.r * 1.8, 0, TAU);
      }
      ctx.fill();
      for (let g = 0; g < GROUPS.length; g++) {
        ctx.globalAlpha = g === 0 ? 0.22 : GROUPS[g];
        ctx.beginPath();
        for (const f of flakes) {
          if (f.group !== g) continue;
          ctx.moveTo(f.cx + f.r, f.y);
          ctx.arc(f.cx, f.y, f.r, 0, TAU);
        }
        ctx.fill();
      }
      ctx.globalAlpha = 1;
      schedule();
    };
    const schedule = () => {
      if (!frame && !document.hidden) frame = requestAnimationFrame(draw);
    };
    document.addEventListener('visibilitychange', () => {
      last = performance.now();
      schedule();
    });
    schedule();
  };
  if (document.documentElement) start();
  else document.addEventListener('DOMContentLoaded', start, { once: true });
})();

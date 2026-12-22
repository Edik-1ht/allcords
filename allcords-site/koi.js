/* Golden Koi — fond animé. Port en canvas de la scène Python d'origine.
   Deux carpes tournent sur un anneau, dessinées en caractères ASCII.
   Le fond se met en pause hors écran, en arrière-plan et si la personne
   a demandé moins d'animations. */
(function () {
  'use strict';
  var host = document.getElementById('koi');
  if (!host || !host.getContext) return;

  var W = 1080, H = 1119, CX = W / 2, CY = H / 2;
  var LOOP = 15, TAU = Math.PI * 2, RADIUS = 286;
  var RAMP = '.:-=+*%#@';
  var PALETTES = [
    [[45, 20, 10], [152, 74, 29], [236, 156, 67], [255, 230, 170]],
    [[34, 31, 26], [117, 108, 89], [220, 211, 188], [255, 249, 230]]
  ];
  var PROFILE = [[0, 0], [8, 21], [25, 36], [57, 49], [105, 56], [157, 55],
                 [211, 47], [267, 37], [318, 26], [367, 15], [399, 9], [428, 10]];

  function clamp(v) { return v < 0 ? 0 : v > 1 ? 1 : v; }
  function smooth(v) { v = clamp(v); return v * v * (3 - 2 * v); }
  function mix(a, b, w) {
    return [Math.round(a[0] + (b[0] - a[0]) * w),
            Math.round(a[1] + (b[1] - a[1]) * w),
            Math.round(a[2] + (b[2] - a[2]) * w)];
  }
  function ink(pal, v) {
    var lvl = clamp(v) * 3, i = Math.min(2, Math.floor(lvl));
    return mix(pal[i], pal[i + 1], lvl - i);
  }
  function rgb(c) { return 'rgb(' + c[0] + ',' + c[1] + ',' + c[2] + ')'; }

  function halfWidth(s) {
    for (var i = 0; i < PROFILE.length - 1; i++) {
      var a = PROFILE[i], b = PROFILE[i + 1];
      if (s <= b[0]) return a[1] + (b[1] - a[1]) * smooth((s - a[0]) / (b[0] - a[0]));
    }
    return PROFILE[PROFILE.length - 1][1];
  }

  function flecks(s, n, variant) {
    var cloud = Math.sin(0.034 * s + 0.075 * n + variant)
      + 0.69 * Math.cos(0.063 * s - 0.057 * n + 1.2)
      + 0.38 * Math.sin(0.113 * s + 0.13 * n);
    return smooth((cloud - 0.12) / 0.86);
  }

  // Générateur déterministe : le grain de la peau doit être le même à chaque visite.
  function rand(seed) {
    return function () {
      seed |= 0; seed = seed + 0x6D2B79F5 | 0;
      var t = Math.imul(seed ^ seed >>> 15, 1 | seed);
      t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
      return ((t ^ t >>> 14) >>> 0) / 4294967296;
    };
  }

  function anatomy() {
    var rng = rand(186), skin = [], fins = [], face = [], s, n, side, ray, j;

    for (s = 3; s < 429; s += 6) {
      var width = halfWidth(s), start = -Math.floor(width / 6) * 6;
      for (n = start; n <= Math.floor(width); n += 6) {
        if (Math.hypot(s - 34, Math.abs(n) - 33) < 7) continue;
        var v = n / width, depth = Math.sqrt(Math.max(0, 1 - v * v));
        var light = 0.25 + 0.49 * depth + 0.14 * v;
        if (s >= 69) {
          var row = Math.round(n / 8);
          var scale = Math.cos((s + (((row % 2) + 2) % 2) * 5 - 5 * Math.pow(n / 25, 2)) * TAU / 11);
          light += 0.12 * Math.pow(Math.max(0, scale), 3) * depth;
          light -= 0.05 * Math.abs(Math.sin(n * TAU / 16));
        }
        var noise = rng();
        light += (noise - 0.5) * 0.10;
        if (s < 70) light += 0.08 * Math.exp(-Math.pow((s - 33) / 31, 2) - Math.pow(n / 24, 2));
        if (Math.abs(v) > 0.88) light += 0.07;
        skin.push([s, n, RAMP[Math.min(8, Math.floor(clamp(light + 0.10 * noise) * 9))], light]);
      }
    }

    // Nageoires pectorales et pelviennes : des rayons courbes partent de chaque racine.
    var roots = [[74, 105, 90], [234, 69, 55]];
    for (var r = 0; r < roots.length; r++) {
      var root = roots[r][0], length = roots[r][1], span = roots[r][2];
      for (side = -1; side <= 1; side += 2) {
        for (ray = 0; ray < 14; ray++) {
          var cross = ray / 13;
          for (j = 1; j < 22; j++) {
            var q = j / 22;
            s = root + q * length * (0.56 + 0.44 * cross);
            n = side * (halfWidth(root) * 0.66 + span * q * Math.sin(0.33 + cross * 2.0) - 15 * q * q);
            fins.push([s, n, '.:+*'[(ray + Math.floor(j / 3)) % 4],
                       (0.43 + 0.18 * (ray % 3 === 0)) * (1 - 0.52 * q), q * side]);
          }
        }
      }
    }

    // Deux lobes caudaux souples, fourche effilée et rayons rayonnants.
    for (side = -1; side <= 1; side += 2) {
      for (ray = 0; ray < 17; ray++) {
        var c2 = ray / 16;
        for (j = 1; j < 29; j++) {
          var q2 = j / 28, len = 78 + 49 * Math.sin(c2 * Math.PI * 0.81);
          s = 416 + q2 * len;
          n = side * (3 + Math.pow(q2, 0.85) * (9 + 59 * c2) + 11 * Math.sin(Math.PI * q2) * c2);
          fins.push([s, n, '.:+*'[(ray + Math.floor(j / 3)) % 4],
                     (0.56 + 0.12 * (ray % 4 === 0)) * (1 - 0.62 * q2), q2 * side]);
        }
      }
    }

    // Crête dorsale étroite et éclats clairs sur les opercules.
    for (s = 116; s < 329; s += 6) {
      face.push([s, 4 + 7 * Math.sin((s - 116) / 213 * Math.PI), s % 5 ? '+' : '*', 0.79]);
    }
    for (side = -1; side <= 1; side += 2) {
      for (j = 0; j < 10; j++) {
        var v1 = j / 9;
        face.push([68 + 14 * Math.sin(v1 * Math.PI), side * (20 + v1 * 24), ':', 0.51]);
      }
      for (j = 0; j < 9; j++) {
        var q3 = j / 8;
        face.push([11 - q3 * 35, side * (13 + 20 * q3 + 7 * q3 * q3), j > 4 ? '.' : ':', 0.66 - 0.41 * q3]);
      }
    }
    return [skin, fins, face];
  }

  var PARTS = anatomy(), SKIN = PARTS[0], FINS = PARTS[1], DETAILS = PARTS[2];

  // Chaque caractère est dessiné une fois dans un atlas, puis recopié par drawImage.
  function Atlas() {
    this.canvas = document.createElement('canvas');
    this.canvas.width = 2048; this.canvas.height = 64;
    this.ctx = this.canvas.getContext('2d');
    this.font = 'bold 10px consolas, "Courier New", monospace';
    this.ctx.font = this.font;
    this.cw = Math.ceil(this.ctx.measureText('@').width) + 2;
    this.ch = 14;
    this.x = 0; this.y = 0;
    this.slots = {};
  }
  Atlas.prototype.get = function (char, color) {
    var key = char + '|' + color;
    var slot = this.slots[key];
    if (slot) return slot;
    if (this.x + this.cw > this.canvas.width) {
      this.x = 0; this.y += this.ch;
      if (this.y + this.ch > this.canvas.height) {   // l'atlas grandit par paliers
        var old = document.createElement('canvas');
        old.width = this.canvas.width; old.height = this.canvas.height;
        old.getContext('2d').drawImage(this.canvas, 0, 0);
        this.canvas.height = this.canvas.height * 2;
        this.ctx = this.canvas.getContext('2d');
        this.ctx.drawImage(old, 0, 0);
      }
    }
    this.ctx.font = this.font;
    this.ctx.textAlign = 'center';
    this.ctx.textBaseline = 'middle';
    this.ctx.fillStyle = color;
    this.ctx.fillText(char, this.x + this.cw / 2, this.y + this.ch / 2);
    slot = { x: this.x, y: this.y, w: this.cw, h: this.ch };
    this.slots[key] = slot;
    this.x += this.cw;
    return slot;
  };

  var atlas = new Atlas();

  function Koi(variant) {
    this.variant = variant;
    var self = this;
    this.skin = SKIN.map(function (p) {
      return [p[0], p[1], self.glyph(p[2], p[3], flecks(p[0], p[1], variant))];
    });
    this.fins = FINS.map(function (p) {
      return [p[0], p[1], self.glyph(p[2], p[3], 0.25), p[4]];
    });
    this.details = DETAILS.map(function (p) {
      return [p[0], p[1], self.glyph(p[2], p[3], 0.05)];
    });
    this.eye = this.raw('o', variant === 0 ? [191, 135, 69] : [191, 181, 151]);
    this.glint = this.raw('.', [255, 229, 178]);
  }
  Koi.prototype.raw = function (char, color) { return atlas.get(char, rgb(color)); };
  Koi.prototype.glyph = function (char, value, patch) {
    var v = Math.round(clamp(value) * 20), p = Math.round(clamp(patch) * 7);
    var color = ink(PALETTES[this.variant], v / 20);
    color = this.variant === 1
      ? mix(color, ink(PALETTES[0], v / 20), p / 7 * 0.68)
      : mix(color, [106, 37, 13], p / 7 * 0.48);
    return atlas.get(char, rgb(color));
  };
  Koi.prototype.orbit = function (phase) {
    return [phase - 1.13 + this.variant * Math.PI, RADIUS + 13 * Math.sin(2 * phase + 0.5)];
  };
  Koi.prototype.pose = function (phase, s, heading, radius) {
    var bend = heading - s / (RADIUS + 15), q = clamp(s / 540);
    var sway = (0.7 + 33 * Math.pow(q, 1.8)) * Math.sin(6 * phase - s * 0.024 + this.variant * 0.7);
    var radial = radius + sway;
    return [CX + radial * Math.cos(bend), CY + radial * Math.sin(bend)];
  };
  Koi.prototype.draw = function (ctx, phase) {
    var ob = this.orbit(phase), heading = ob[0], radius = ob[1];
    var spine = new Float32Array(574 * 4), p = this.pose(phase, -26, heading, radius);
    var x = p[0], y = p[1], i, s;
    for (s = -26; s < 547; s++) {
      var q = this.pose(phase, s + 1, heading, radius);
      var len = Math.hypot(q[0] - x, q[1] - y) || 1, k = (s + 26) * 4;
      spine[k] = x; spine[k + 1] = y;
      spine[k + 2] = -(q[1] - y) / len; spine[k + 3] = (q[0] - x) / len;
      x = q[0]; y = q[1];
    }
    var img = atlas.canvas;
    function place(s, n, g) {
      var k = (Math.round(s) + 26) * 4;
      var px = spine[k] + n * spine[k + 2], py = spine[k + 1] + n * spine[k + 3];
      ctx.drawImage(img, g.x, g.y, g.w, g.h,
                    Math.round(px - g.w / 2), Math.round(py - g.h / 2), g.w, g.h);
    }
    var flutter = 6 * phase + this.variant, f;
    for (i = 0; i < this.fins.length; i++) {
      f = this.fins[i];
      place(f[0], f[1] + 7 * f[3] * Math.sin(flutter - f[0] * 0.023), f[2]);
    }
    for (i = 0; i < this.skin.length; i++) { f = this.skin[i]; place(f[0], f[1], f[2]); }
    for (i = 0; i < this.details.length; i++) { f = this.details[i]; place(f[0], f[1], f[2]); }
    place(34, -33, this.eye); place(34, 33, this.eye);
    place(29, -34, this.glint); place(29, 34, this.glint);
  };
  Koi.prototype.water = function (ctx, phase, glow) {
    var ob = this.orbit(phase), heading = ob[0], radius = ob[1];
    var pal = PALETTES[this.variant];
    for (var j = 0; j < 98; j++) {
      var q = j / 98, noise = Math.sin(j * 64.7 + this.variant * 10);
      var bend = heading - 1.73 - q * 0.84, spread = (19 + q * 51) * noise;
      var r = radius + spread + 13 * Math.sin(3 * phase - q * 7 + j * 0.23);
      var level = (0.08 + 0.19 * Math.pow(1 - q, 2)) * (0.73 + 0.27 * Math.sin(5 * phase + j));
      ctx.fillStyle = rgb(mix([4, 9, 12], pal[2], level));
      ctx.beginPath();
      ctx.arc(CX + r * Math.cos(bend), CY + r * Math.sin(bend), j % 13 ? 1 : 2, 0, TAU);
      ctx.fill();
    }
    if (!glow) return;
    var tint = this.variant === 0 ? [255, 150, 40] : [220, 205, 170], spots = [[53, .85], [111, 1], [174, .74], [234, .42]];
    ctx.globalCompositeOperation = 'lighter';
    for (var k = 0; k < spots.length; k++) {
      var pt = this.pose(phase, spots[k][0], heading, radius), g = spots[k][1];
      var grad = ctx.createRadialGradient(pt[0], pt[1], 0, pt[0], pt[1], 150);
      grad.addColorStop(0, 'rgba(' + tint[0] + ',' + tint[1] + ',' + tint[2] + ',' + (0.085 * g) + ')');
      grad.addColorStop(1, 'rgba(' + tint[0] + ',' + tint[1] + ',' + tint[2] + ',0)');
      ctx.fillStyle = grad;
      ctx.fillRect(pt[0] - 150, pt[1] - 150, 300, 300);
    }
    ctx.globalCompositeOperation = 'source-over';
  };

  var scene = document.createElement('canvas');
  scene.width = W; scene.height = H;
  var sctx = scene.getContext('2d', { alpha: false });
  var fish = [new Koi(0), new Koi(1)];
  var motes = [], mrng = rand(356);
  for (var m = 0; m < 180; m++) {
    motes.push([mrng() * W, 82 + mrng() * (H - 167), mrng() * TAU, mrng()]);
  }
  var water = (function () {
    var g = sctx.createRadialGradient(CX, CY * 0.98, 0, CX, CY * 0.98, 560);
    g.addColorStop(0, 'rgb(6,15,21)');
    g.addColorStop(1, 'rgb(2,5,8)');
    return g;
  })();

  function render(seconds, glow) {
    var phase = (seconds % LOOP) * TAU / LOOP, i;
    sctx.fillStyle = water;
    sctx.fillRect(0, 0, W, H);
    for (i = 0; i < motes.length; i++) {
      var p = motes[i];
      var x = p[0] + 12 * Math.sin(phase + p[2]), y = p[1] + 16 * Math.cos(phase + p[2] * 2);
      var b = 0.11 + 0.28 * p[3] * (0.7 + 0.3 * Math.sin(3 * phase + p[2]));
      sctx.fillStyle = rgb(mix([4, 9, 14], [105, 118, 110], b));
      sctx.beginPath(); sctx.arc(x, y, p[3] > 0.98 ? 2 : 1, 0, TAU); sctx.fill();
    }
    for (i = 0; i < fish.length; i++) fish[i].water(sctx, phase, glow);
    for (i = 0; i < fish.length; i++) fish[i].draw(sctx, phase);
  }

  // ---- affichage ----
  var ctx = host.getContext('2d', { alpha: false });
  var vw = 0, vh = 0, dpr = 1;

  function resize() {
    dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    vw = host.clientWidth; vh = host.clientHeight;
    host.width = Math.max(1, Math.round(vw * dpr));
    host.height = Math.max(1, Math.round(vh * dpr));
  }

  // Les médaillons de la page (l'accueil de l'app) reprennent la même scène :
  // elle est déjà dessinée à chaque image, la recopier ne coûte presque rien.
  var medals = Array.prototype.map.call(document.querySelectorAll('canvas.koi-medal'), function (c) {
    return { canvas: c, ctx: c.getContext('2d', { alpha: false }) };
  });
  var CROP = 940;
  function paintMedals() {
    for (var i = 0; i < medals.length; i++) {
      var m = medals[i], size = m.canvas.clientWidth;
      if (!size) continue;
      var px = Math.round(size * dpr);
      if (m.canvas.width !== px) { m.canvas.width = px; m.canvas.height = px; }
      m.ctx.drawImage(scene, CX - CROP / 2, CY - CROP / 2, CROP, CROP, 0, 0, px, px);
    }
  }

  function paint() {
    paintMedals();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = '#0a0a0a';
    ctx.fillRect(0, 0, vw, vh);
    // Le bassin reste entier et centré : en « cover » le poisson devient une texture.
    var k = Math.min(vw / W, vh / H) * 1.12;
    ctx.drawImage(scene, (vw - W * k) / 2, (vh - H * k) / 2, W * k, H * k);
  }

  // Fenêtre étroite, machine modeste ou animations réduites : une image fixe suffit.
  function quiet() {
    return matchMedia('(prefers-reduced-motion: reduce)').matches
      || (navigator.hardwareConcurrency || 4) <= 2
      || innerWidth < 700;
  }
  var still = quiet();
  var visible = true, running = false, frame = -1, t0 = 0;

  function loop(now) {
    if (!running) return;
    if (!t0) t0 = now;
    var index = Math.floor((now - t0) / 1000 * 30);   // 30 images par seconde suffisent
    if (index !== frame) { frame = index; render(index / 30, true); paint(); }
    requestAnimationFrame(loop);
  }

  function update() {
    var want = visible && !document.hidden && !still;
    if (want === running) return;
    running = want;
    if (running) { t0 = 0; requestAnimationFrame(loop); }
  }

  resize();
  render(0, !still);
  paint();

  addEventListener('resize', function () {
    var was = still;
    still = quiet();
    resize();
    if (still && !was) render(frame < 0 ? 0 : frame / 30, true);
    paint();
    update();
  }, { passive: true });
  document.addEventListener('visibilitychange', update);
  if (window.IntersectionObserver) {
    new IntersectionObserver(function (es) {
      visible = es[0].isIntersecting; update();
    }, { threshold: 0 }).observe(host);
  }
  update();
})();

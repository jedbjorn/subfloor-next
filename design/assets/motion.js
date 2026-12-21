/* Subfloor Next — "Daylight", round two
 * motion.js: the live mark (drag to turn), the reveal with its correction, the idle hero.
 * Needs mark3d.js. Everything pauses off screen and honours prefers-reduced-motion.
 */
(function (root) {
  'use strict';
  var M = root.SubfloorMark;
  var E = M.ease, span = M.span, G = M.GRID;
  var reduced = root.matchMedia && root.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var NS = 'http://www.w3.org/2000/svg';

  function el(name, attrs, parent) {
    var n = document.createElementNS(NS, name);
    for (var k in attrs) n.setAttribute(k, attrs[k]);
    if (parent) parent.appendChild(n);
    return n;
  }

  // One rAF loop per instance, running only while the host is on screen and the tab is visible.
  function ticker(host, frame) {
    var visible = true, wanted = false, raf = 0, last = 0;
    function loop(now) {
      raf = 0;
      if (!wanted || !visible || document.hidden) return;
      var dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (frame(dt, now) === false) { wanted = false; return; }
      raf = requestAnimationFrame(loop);
    }
    function kick() {
      if (raf || !wanted || !visible || document.hidden) return;
      last = performance.now();
      raf = requestAnimationFrame(loop);
    }
    function start() { wanted = true; kick(); }
    function stop() { wanted = false; if (raf) cancelAnimationFrame(raf); raf = 0; }
    if ('IntersectionObserver' in root) {
      new IntersectionObserver(function (entries) {
        visible = entries[entries.length - 1].isIntersecting;
        kick();
      }, { threshold: 0.01 }).observe(host);
    }
    document.addEventListener('visibilitychange', kick);
    return { start: start, stop: stop };
  }

  /* ---- Live mark: drag to turn -------------------------------------------------------
   * opts: palette, yaw, pitch, idle ('none' | 'sway'), viewBox, onChange(yaw, pitch)
   */
  function turntable(host, opts) {
    opts = opts || {};
    var svg = el('svg', { viewBox: opts.viewBox || '-40 -40 80 80', fill: 'none', role: 'img', 'aria-label': 'Subfloor mark, drag to turn' });
    svg.style.width = '100%'; svg.style.height = '100%'; svg.style.display = 'block';
    svg.style.touchAction = 'none'; svg.style.cursor = 'grab';
    host.appendChild(svg);
    host.tabIndex = host.tabIndex >= 0 ? host.tabIndex : 0;

    var home = { yaw: opts.yaw == null ? 45 : opts.yaw, pitch: opts.pitch == null ? 30 : opts.pitch };
    var st = { yaw: home.yaw, pitch: home.pitch, vy: 0, vp: 0, drag: false, homing: 0, t: 0, held: 0 };
    var slabs = M.defaultSlabs();
    var vbSize = parseFloat((opts.viewBox || '-40 -40 80 80').split(/\s+/)[2]);
    var idle = reduced ? 'none' : (opts.idle || 'none');
    // intro: the slabs arrive once, with the correction, before the mark can be turned
    var intro = !reduced && opts.intro ? { t: 0, variant: opts.intro === true ? 'medium' : opts.intro, end: LAND + ACTS[opts.intro === true ? 'medium' : opts.intro].dur + 0.3 } : null;

    function draw() {
      var yaw = st.yaw, pitch = st.pitch, glow = 1;
      if (intro) {
        var sc = arrive(slabs, intro.t, intro.variant);
        yaw = home.yaw - 52 * (1 - sc.cam); pitch = home.pitch - 17 * (1 - sc.cam);
      } else if (idle === 'sway' && !st.drag) {
        // slow breathing: the stack opens and closes by under a module, the light swells with it
        var b = Math.sin(st.t * 0.55);
        for (var i = 0; i < 3; i++) slabs[i].z = (i - 1) * (G.pitch + 1.1 * b);
        glow = 0.92 + 0.08 * b;
      }
      var k = host.clientWidth / vbSize || 6;
      M.paint(svg, { yaw: yaw, pitch: pitch, slabs: slabs, palette: opts.palette, glow: intro ? 1 : glow, stroke: opts.stroke || Math.max(0.16, Math.min(0.5, 1.9 / k)), dense: opts.dense, id: opts.id });
      if (opts.onChange) opts.onChange(st.yaw, st.pitch);
    }

    var tick = ticker(host, function (dt) {
      if (intro) {
        intro.t += dt;
        if (intro.t >= intro.end) { intro = null; slabs = M.defaultSlabs(); st.t = 0; }
        draw();
        return true;
      }
      st.t += dt;
      var moving = false;
      if (st.homing > 0) {
        // critically damped return to the standard view
        var k = 1 - Math.exp(-dt * 7);
        var dy = ((home.yaw - st.yaw + 540) % 360) - 180;
        st.yaw += dy * k; st.pitch += (home.pitch - st.pitch) * k;
        st.homing = (Math.abs(dy) + Math.abs(home.pitch - st.pitch) > 0.05) ? 1 : 0;
        if (!st.homing) { st.yaw = home.yaw; st.pitch = home.pitch; }
        moving = true;
      } else if (!st.drag) {
        if (Math.abs(st.vy) > 0.5 || Math.abs(st.vp) > 0.5) {
          st.yaw += st.vy * dt; st.pitch += st.vp * dt;
          var f = Math.exp(-dt * 3.2);
          st.vy *= f; st.vp *= f;
          moving = true;
        } else if (idle === 'sway') {
          st.held += dt;
          // after a pause, drift back toward home, then sway a few degrees either side of it
          if (st.held > 1.2) {
            var target = home.yaw + 7 * Math.sin(st.t * 0.32);
            var kk = 1 - Math.exp(-dt * 1.4);
            st.yaw += ((((target - st.yaw + 540) % 360) - 180)) * kk;
            st.pitch += (home.pitch + 2.5 * Math.sin(st.t * 0.23 + 1) - st.pitch) * kk;
          }
          moving = true;
        }
      } else moving = true;
      st.pitch = Math.max(-80, Math.min(86, st.pitch));
      draw();
      return moving || idle === 'sway';
    });

    var px = 0, py = 0, pt = 0;
    svg.addEventListener('pointerdown', function (e) {
      if (intro) { intro = null; slabs = M.defaultSlabs(); }
      st.drag = true; st.homing = 0; st.vy = st.vp = 0; st.held = 0;
      px = e.clientX; py = e.clientY; pt = performance.now();
      svg.setPointerCapture(e.pointerId); svg.style.cursor = 'grabbing';
      tick.start();
    });
    svg.addEventListener('pointermove', function (e) {
      if (!st.drag) return;
      var now = performance.now(), dt = Math.max(1, now - pt) / 1000;
      var dx = e.clientX - px, dy = e.clientY - py;
      var sens = 180 / Math.max(160, host.clientWidth);   // one width of travel = half a turn
      st.yaw -= dx * sens; st.pitch += dy * sens;
      st.vy = st.vy * 0.5 + (-dx * sens / dt) * 0.5;
      st.vp = st.vp * 0.5 + (dy * sens / dt) * 0.5;
      px = e.clientX; py = e.clientY; pt = now;
    });
    function up(e) {
      if (!st.drag) return;
      st.drag = false; svg.style.cursor = 'grab'; st.held = 0;
      if (performance.now() - pt > 90) { st.vy = st.vp = 0; }
      if (reduced) { st.vy = st.vp = 0; }
      tick.start();
    }
    svg.addEventListener('pointerup', up);
    svg.addEventListener('pointercancel', up);
    host.addEventListener('keydown', function (e) {
      var d = { ArrowLeft: [8, 0], ArrowRight: [-8, 0], ArrowUp: [0, 6], ArrowDown: [0, -6] }[e.key];
      if (e.key === 'Home' || e.key === 'Escape') { api.reset(); e.preventDefault(); return; }
      if (!d) return;
      st.homing = 0; st.yaw += d[0]; st.pitch = Math.max(-80, Math.min(86, st.pitch + d[1])); st.held = 0;
      draw(); e.preventDefault();
    });

    var api = {
      reset: function () { st.vy = st.vp = 0; if (reduced) { st.yaw = home.yaw; st.pitch = home.pitch; draw(); } else { st.homing = 1; tick.start(); } },
      set: function (yaw, pitch) { st.homing = 0; st.vy = st.vp = 0; st.yaw = yaw; st.pitch = pitch; draw(); },
      view: function (yaw, pitch) { home = { yaw: yaw, pitch: pitch }; api.reset(); },
      state: st
    };
    api.seekIntro = function (t) { tick.stop(); intro = { t: t, variant: opts.intro === true ? 'medium' : (opts.intro || 'medium'), end: 1e9 }; slabs = M.defaultSlabs(); draw(); };
    api.skipIntro = function () { if (intro) { intro = null; slabs = M.defaultSlabs(); draw(); } };
    draw();
    if (idle === 'sway' || intro) tick.start();
    return api;
  }

  /* ---- The arrival, with a correction -----------------------------------------------------
   * The lit slab rises, the subfloor comes down and settles. The floor slab comes down last and
   * lands out of register. It notices, gathers itself, and puts itself right. Only then does the
   * light come up through the stack.
   *
   * The floor slab is animated as a body, with the usual principles: it stretches as it falls and
   * squashes when it lands (volume kept), it holds a beat before it acts, it crouches before it
   * moves (anticipation), it goes past square and comes back (overshoot, follow-through), and the
   * slabs under it give a little when it lands (secondary action). No face, no limbs: the character
   * is only in the timing.
   *
   * Three amounts of it: 'subtle' (a nudge), 'medium' (a hop), 'full' (a double take and a jump).
   * Times below are seconds after the floor slab touches down.
   */
  var EZ = {
    lin: function (t) { return t; },
    out: function (t) { return 1 - Math.pow(1 - t, 3); },
    'in': function (t) { return t * t * t; },
    io: function (t) { return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; },
    out2: function (t) { return 1 - (1 - t) * (1 - t); },
    in2: function (t) { return t * t; },
    io2: function (t) { return t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2; }
  };
  // keys: [time, value, ease into this key]. Before the first key: its value. After the last: its value.
  function tr(keys, t) {
    if (t <= keys[0][0]) return keys[0][1];
    for (var i = 1; i < keys.length; i++) {
      if (t <= keys[i][0]) {
        var a = keys[i - 1], b = keys[i], u = (t - a[0]) / (b[0] - a[0]);
        return a[1] + (b[1] - a[1]) * EZ[b[2] || 'io'](u);
      }
    }
    return keys[keys.length - 1][1];
  }
  var FALL = 0.62;   // how long the floor slab is in the air before it lands
  var ACTS = {
    subtle: {
      dur: 1.25, light: 0.98,
      z:   [[-FALL, 26], [0, 0, 'in2'], [0.52, 0], [0.68, 1.3, 'out2'], [0.86, 0, 'in2']],
      st:  [[-FALL, 1.18], [-0.06, 1.22], [0.07, 0.74, 'out'], [0.2, 1.07], [0.32, 1], [0.42, 1], [0.52, 0.88], [0.66, 1.08, 'out'], [0.86, 0.9, 'in2'], [1.0, 1.04], [1.12, 1]],
      rot: [[-FALL, 15], [0, 8, 'lin'], [0.3, 8], [0.37, 9.4], [0.44, 7.2], [0.52, 9], [0.86, -1.6], [1.02, 0.5], [1.16, 0]],
      dx:  [[-FALL, 3.6], [0, 3, 'lin'], [0.44, 3], [0.52, 3.4], [0.86, -0.4], [1.04, 0.1], [1.16, 0]],
      dy:  [[-FALL, -1.2], [0, -1, 'lin'], [0.52, -1], [0.86, 0.1], [1.04, 0]],
      lr:  [[0, 0]], ln: [[0, 0]],
      give: 0.04
    },
    medium: {
      dur: 1.75, light: 1.38,
      z:   [[-FALL, 26], [0, 0, 'in2'], [0.9, 0], [1.06, 7.5, 'out2'], [1.24, 0, 'in2']],
      st:  [[-FALL, 1.26], [-0.06, 1.32], [0.07, 0.6, 'out'], [0.21, 1.14], [0.34, 1], [0.72, 1], [0.9, 0.66], [0.98, 1.36, 'out'], [1.12, 1.12], [1.22, 1.2], [1.3, 0.62, 'out'], [1.45, 1.1], [1.58, 1]],
      rot: [[-FALL, 22], [0, 13, 'lin'], [0.5, 13], [0.57, 15.4], [0.64, 11.2], [0.71, 13.6], [0.9, 16.5], [1.24, -3.6], [1.4, 1.3], [1.54, -0.4], [1.66, 0]],
      dx:  [[-FALL, 5.6], [0, 4.8, 'lin'], [0.72, 4.8], [0.9, 5.6], [1.24, -0.6], [1.42, 0.15], [1.6, 0]],
      dy:  [[-FALL, -1.8], [0, -1.5, 'lin'], [0.9, -1.5], [1.24, 0.2], [1.42, 0]],
      // the look: it tips toward the stack it missed
      lr:  [[0.26, 0], [0.38, -6, 'out'], [0.56, -6], [0.74, 0]],
      ln:  [[0.26, 0], [0.38, 3, 'out'], [0.56, 3], [0.74, 0]],
      give: 0.1
    },
    full: {
      dur: 2.75, light: 2.32,
      z:   [[-FALL, 30], [0, 0, 'in2'], [1.46, 0], [1.68, 12, 'out2'], [1.92, 0, 'in2'], [2.3, 0], [2.46, 0.5], [2.66, 0]],
      st:  [[-FALL, 1.3], [-0.06, 1.42], [0.07, 0.5, 'out'], [0.22, 1.2], [0.36, 0.96], [0.46, 1], [0.7, 1], [0.8, 0.9], [1.0, 0.9], [1.08, 1], [1.26, 1], [1.46, 0.56], [1.55, 1.5, 'out'], [1.72, 1.12], [1.88, 1.26], [1.98, 0.5, 'out'], [2.14, 1.18], [2.26, 0.96], [2.36, 1], [2.5, 1.09], [2.68, 1]],
      rot: [[-FALL, 31], [0, 17, 'lin'], [1.0, 17], [1.06, 20], [1.12, 14.4], [1.18, 19.2], [1.24, 15.4], [1.3, 17.4], [1.46, 21], [1.92, -6.2], [2.08, 2.4], [2.22, -0.9], [2.36, 0]],
      dx:  [[-FALL, 8], [0, 7, 'lin'], [1.28, 7], [1.46, 8], [1.92, -1.2], [2.1, 0.3], [2.3, 0]],
      dy:  [[-FALL, -3.4], [0, -3, 'lin'], [1.46, -3], [1.92, 0.4], [2.1, 0]],
      // the double take: a look, away again, then a long second look
      lr:  [[0.3, 0], [0.42, -6, 'out'], [0.5, -6], [0.6, 2.5], [0.68, 2.5], [0.8, -11, 'out'], [1.0, -11], [1.12, 0], [1.6, 0], [1.72, 5], [1.92, 0]],
      ln:  [[0.3, 0], [0.42, 3, 'out'], [0.5, 3], [0.6, -1], [0.68, -1], [0.8, 6, 'out'], [1.0, 6], [1.12, 0]],
      give: 0.2
    }
  };
  var LAND = 1.42;   // when the floor slab touches down, seconds into the arrival

  /* Put the three slabs where they are at second t. Returns what else the scene needs:
   * cam (0..1, the turn into the standard view), pulse (0..1, the light coming up), done (bool). */
  function arrive(slabs, t, variant) {
    var A = ACTS[variant] || ACTS.medium, u = t - LAND, th = G.thick;
    // slab 0: the lit one, rises to the datum
    slabs[0].z = -G.pitch - 7 * (1 - E.outCubic(span(t, 0.12, 0.72)));
    slabs[0].alpha = E.outCubic(span(t, 0.12, 0.5));
    // slab 1: comes down, squashes a little, settles
    var a1 = span(t, 0.48, 1.0);
    var s1 = tr([[0.48, 1.12], [0.98, 1.16], [1.08, 0.78, 'out'], [1.22, 1.06], [1.34, 1]], t);
    slabs[1].alpha = E.outCubic(span(t, 0.48, 0.8));
    // slab 2: the performance
    var st = tr(A.st, u);
    slabs[2].alpha = E.outCubic(span(u, -FALL, -FALL + 0.3));
    slabs[2].rot = tr(A.rot, u); slabs[2].dx = tr(A.dx, u); slabs[2].dy = tr(A.dy, u);
    slabs[2].lr = tr(A.lr, u); slabs[2].ln = tr(A.ln, u);
    // the slabs underneath give when the floor slab lands, the nearer one more
    var hit = A.z[A.z.length - 1][0] > 0.5 ? (variant === 'full' ? 1.92 : A.z[A.z.length - 1][0]) : 0;
    function give(delay, k) {
      var v = u - hit - delay;
      return 1 - A.give * k * tr([[0, 0], [0.09, 1, 'out'], [0.24, -0.35], [0.36, 0]], v);
    }
    var g1 = hit ? give(0.02, 1) : 1, g0 = hit ? give(0.07, 0.5) : 1;
    s1 *= g1;
    // squash and stretch keep the volume, and a slab is squashed onto its underside, not its middle
    function body(s, home, lift, k) {
      var w = Math.pow(k, -0.42);
      s.st = k; s.sx = w; s.sy = w; s.z = home + lift + (k - 1) * th / 2;
    }
    body(slabs[0], slabs[0].z, 0, g0);
    body(slabs[1], 0, 20 * (1 - E['in2' in E ? 'in2' : 'inCubic'](a1)), s1);
    body(slabs[2], G.pitch, tr(A.z, u), st);
    // the light: the lit slab glows from the start, the rest comes up only when the stack is square
    var lit = span(u, A.light, A.light + 0.5);
    var flare = tr([[0, 0], [0.14, 1, 'out'], [0.5, 0, 'io']], u - A.light);
    slabs[0].glow = E.outCubic(span(t, 0.3, 1.0));
    slabs[1].glow = E.outCubic(span(lit, 0, 0.5)) * (1 + 0.7 * flare);
    slabs[2].glow = 1;
    return { cam: E.outQuint(span(t, 0.1, 1.5)), pulse: flare, lit: lit, done: u >= A.dur, end: LAND + A.dur };
  }
  E.in2 = EZ.in2;

  /* ---- Reveal ------------------------------------------------------------------------------
   * Plays once and rests on the lockup. The datum line draws, the slabs arrive (see above),
   * the name comes in when the stack is square.
   * opts: variant ('subtle' | 'medium' | 'full'), wordmark (url), wordW, wordH (lockup units),
   *       autoplay (bool), palette, onEnd
   */
  function reveal(host, opts) {
    opts = opts || {};
    var variant = opts.variant || 'medium';
    var withWord = !!opts.wordmark;
    var mw = 48, gap = 12, cap = 20, top = 1;
    var ww = withWord ? opts.wordW : 0, wh = withWord ? opts.wordH : 0;
    var W = withWord ? mw + gap + ww : mw;
    var padX = opts.padX == null ? 26 : opts.padX, padY = opts.padY == null ? 22 : opts.padY;
    var svg = el('svg', { viewBox: (-padX) + ' ' + (-padY) + ' ' + (W + 2 * padX) + ' ' + (52 + 2 * padY), fill: 'none', role: 'img', 'aria-label': 'Subfloor Next' });
    svg.style.width = '100%'; svg.style.height = '100%'; svg.style.display = 'block'; svg.style.overflow = 'visible';
    host.appendChild(svg);
    var gid = 'rv' + Math.round(Math.random() * 1e6);
    var defs = el('defs', {}, svg);
    var lg = el('linearGradient', { id: gid, gradientUnits: 'userSpaceOnUse', x1: -padX, y1: 0, x2: W + padX, y2: 0 }, defs);
    [[0, 0], [0.12, 1], [0.88, 1], [1, 0]].forEach(function (s) {
      el('stop', { offset: s[0], 'stop-color': (opts.sunset || '#f47b37'), 'stop-opacity': s[1] }, lg);
    });
    // datum: mid-height of the lowest slab's edge at its side corners (y = 26 + 14)
    var line = el('rect', { x: -padX, y: 40 - 0.3, width: W + 2 * padX, height: 0.6, fill: 'url(#' + gid + ')' }, svg);
    var mark = el('g', { transform: 'translate(24 26)' }, svg);
    var word = null;
    if (withWord) {
      word = el('image', { href: opts.wordmark, x: mw + gap, y: 26 - cap / 2 - top, width: ww, height: wh }, svg);
    }
    var slabs = M.defaultSlabs();
    var time = 0;
    var vbW = W + 2 * padX, vbH = 52 + 2 * padY;
    var END = LAND + ACTS[variant].dur, TOTAL = END + 0.9;
    // keep edge lines near 2 px whatever the stage size
    function lineW() {
      var k = Math.min(svg.clientWidth / vbW, svg.clientHeight / vbH) || 3;
      return Math.max(0.16, Math.min(0.5, 1.9 / k));
    }

    function frame(t) {
      t = Math.max(0, Math.min(TOTAL, t));
      var sc = arrive(slabs, t, variant);
      var yaw = 45 - 52 * (1 - sc.cam), pitch = 30 - 17 * (1 - sc.cam);
      M.paint(mark, { yaw: yaw, pitch: pitch, slabs: slabs, palette: opts.palette, id: gid + 'm', stroke: lineW() });
      var l = E.outQuint(span(t, 0.0, 0.6));
      line.setAttribute('transform', 'translate(' + (24 * (1 - l)) + ' 0) scale(' + l + ' 1)');
      // the line rests dim, and comes up once with the light
      line.setAttribute('opacity', (l > 0 ? 1 : 0) * (0.34 + 0.66 * Math.max(1 - span(t, 0.9, 1.5), sc.pulse)));
      if (word) {
        var w = E.outCubic(span(t, END - 0.35, END + 0.4));
        word.setAttribute('opacity', w);
        word.setAttribute('transform', 'translate(' + (-5 * (1 - w)) + ' 0)');
      }
    }

    var tick = ticker(host, function (dt) {
      time += dt;
      if (time >= TOTAL) { frame(TOTAL); if (opts.onEnd) opts.onEnd(); return false; }
      frame(time);
      return true;
    });

    var api = {
      seek: function (t) { tick.stop(); time = t; frame(t); },
      rest: function () { tick.stop(); time = TOTAL; frame(TOTAL); },
      play: function () { if (reduced) { frame(TOTAL); return; } tick.start(); },
      replay: function () { time = 0; api.play(); },
      land: LAND, end: END, duration: TOTAL
    };
    if (reduced) frame(TOTAL); else { frame(0); if (opts.autoplay !== false) api.play(); }
    return api;
  }

  root.SubfloorMotion = { turntable: turntable, reveal: reveal, arrive: arrive, ACTS: ACTS, LAND: LAND, FALL: FALL, reduced: reduced };
})(window);

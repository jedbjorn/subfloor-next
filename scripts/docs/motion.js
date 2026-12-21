/* Subfloor Next website: the live mark on the home page.
 * The slabs arrive once (the floor slab lands out of register, notices, hops into place), then the
 * stack idles and can be turned by drag or arrow keys. Needs mark3d.js. Pauses off screen and in
 * hidden tabs; with prefers-reduced-motion it is drawn at rest and only moves when turned.
 */
(function (root) {
  'use strict';
  var M = root.SubfloorMark;
  var E = M.ease, span = M.span, G = M.GRID;
  var reduced = root.matchMedia && root.matchMedia('(prefers-reduced-motion: reduce)').matches;
  var NS = 'http://www.w3.org/2000/svg';

  // One rAF loop, running only while the host is on screen and the tab is visible.
  function ticker(host, frame) {
    var visible = true, wanted = false, raf = 0, last = 0;
    function loop(now) {
      raf = 0;
      if (!wanted || !visible || document.hidden) return;
      var dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (frame(dt) === false) { wanted = false; return; }
      raf = requestAnimationFrame(loop);
    }
    function kick() {
      if (raf || !wanted || !visible || document.hidden) return;
      last = performance.now();
      raf = requestAnimationFrame(loop);
    }
    if ('IntersectionObserver' in root) {
      new IntersectionObserver(function (entries) {
        visible = entries[entries.length - 1].isIntersecting;
        kick();
      }, { threshold: 0.01 }).observe(host);
    }
    document.addEventListener('visibilitychange', kick);
    return {
      start: function () { wanted = true; kick(); },
      stop: function () { wanted = false; if (raf) cancelAnimationFrame(raf); raf = 0; }
    };
  }

  /* ---- The arrival, with a correction ---------------------------------------------------------
   * The lit slab rises, the subfloor comes down and settles. The floor slab comes down last and lands
   * out of register. It holds a beat, tips toward the stack it missed, crouches, hops past square,
   * lands with a small squash and settles. Only then does the light come up through the stack.
   * Times are seconds after the floor slab touches down.
   */
  var EZ = {
    lin: function (t) { return t; },
    out: function (t) { return 1 - Math.pow(1 - t, 3); },
    io: function (t) { return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; },
    out2: function (t) { return 1 - (1 - t) * (1 - t); },
    in2: function (t) { return t * t; }
  };
  // keys: [time, value, ease into this key]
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
  var FALL = 0.62;   // time the floor slab is in the air
  var LAND = 1.42;   // when it touches down, seconds into the arrival
  var HOP = {
    dur: 1.75, light: 1.38,
    z:   [[-FALL, 26], [0, 0, 'in2'], [0.9, 0], [1.06, 7.5, 'out2'], [1.24, 0, 'in2']],
    st:  [[-FALL, 1.26], [-0.06, 1.32], [0.07, 0.6, 'out'], [0.21, 1.14], [0.34, 1], [0.72, 1], [0.9, 0.66], [0.98, 1.36, 'out'], [1.12, 1.12], [1.22, 1.2], [1.3, 0.62, 'out'], [1.45, 1.1], [1.58, 1]],
    rot: [[-FALL, 22], [0, 13, 'lin'], [0.5, 13], [0.57, 15.4], [0.64, 11.2], [0.71, 13.6], [0.9, 16.5], [1.24, -3.6], [1.4, 1.3], [1.54, -0.4], [1.66, 0]],
    dx:  [[-FALL, 5.6], [0, 4.8, 'lin'], [0.72, 4.8], [0.9, 5.6], [1.24, -0.6], [1.42, 0.15], [1.6, 0]],
    dy:  [[-FALL, -1.8], [0, -1.5, 'lin'], [0.9, -1.5], [1.24, 0.2], [1.42, 0]],
    lr:  [[0.26, 0], [0.38, -6, 'out'], [0.56, -6], [0.74, 0]],
    ln:  [[0.26, 0], [0.38, 3, 'out'], [0.56, 3], [0.74, 0]],
    give: 0.1
  };
  var END = LAND + HOP.dur + 0.3;

  // Put the three slabs where they are at second t; returns the camera turn (0..1).
  function arrive(slabs, t) {
    var A = HOP, u = t - LAND, th = G.thick;
    slabs[0].z = -G.pitch - 7 * (1 - E.outCubic(span(t, 0.12, 0.72)));
    slabs[0].alpha = E.outCubic(span(t, 0.12, 0.5));
    var a1 = span(t, 0.48, 1.0);
    var s1 = tr([[0.48, 1.12], [0.98, 1.16], [1.08, 0.78, 'out'], [1.22, 1.06], [1.34, 1]], t);
    slabs[1].alpha = E.outCubic(span(t, 0.48, 0.8));
    var st = tr(A.st, u);
    slabs[2].alpha = E.outCubic(span(u, -FALL, -FALL + 0.3));
    slabs[2].rot = tr(A.rot, u); slabs[2].dx = tr(A.dx, u); slabs[2].dy = tr(A.dy, u);
    slabs[2].lr = tr(A.lr, u); slabs[2].ln = tr(A.ln, u);
    // the slabs underneath give a little when the floor slab lands from its hop
    var hit = A.z[A.z.length - 1][0];
    function give(delay, k) {
      return 1 - A.give * k * tr([[0, 0], [0.09, 1, 'out'], [0.24, -0.35], [0.36, 0]], u - hit - delay);
    }
    s1 *= give(0.02, 1);
    // squash and stretch keep the volume; a slab squashes onto its underside
    function body(s, home, lift, k) {
      var w = Math.pow(k, -0.42);
      s.st = k; s.sx = w; s.sy = w; s.z = home + lift + (k - 1) * th / 2;
    }
    body(slabs[0], slabs[0].z, 0, give(0.07, 0.5));
    body(slabs[1], 0, 20 * (1 - EZ.in2(a1)), s1);
    body(slabs[2], G.pitch, tr(A.z, u), st);
    var lit = span(u, A.light, A.light + 0.5);
    var flare = tr([[0, 0], [0.14, 1, 'out'], [0.5, 0, 'io']], u - A.light);
    slabs[0].glow = E.outCubic(span(t, 0.3, 1.0));
    slabs[1].glow = E.outCubic(span(lit, 0, 0.5)) * (1 + 0.7 * flare);
    slabs[2].glow = 1;
    return E.outQuint(span(t, 0.1, 1.5));
  }

  /* ---- Live mark --------------------------------------------------------------------------------
   * opts: palette () => 'dark' | 'light', intro (bool), idle ('sway' | 'none')
   */
  function turntable(host, opts) {
    opts = opts || {};
    var svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('viewBox', '-40 -40 80 80');
    svg.setAttribute('fill', 'none');
    svg.setAttribute('aria-hidden', 'true');
    host.appendChild(svg);

    var home = { yaw: 45, pitch: 30 };
    var st = { yaw: home.yaw, pitch: home.pitch, vy: 0, vp: 0, drag: false, homing: 0, t: 0, held: 0 };
    var slabs = M.defaultSlabs();
    var idle = reduced ? 'none' : (opts.idle || 'none');
    var intro = !reduced && opts.intro ? { t: 0 } : null;

    function draw() {
      var yaw = st.yaw, pitch = st.pitch, glow = 1;
      if (intro) {
        var cam = arrive(slabs, intro.t);
        yaw = home.yaw - 52 * (1 - cam); pitch = home.pitch - 17 * (1 - cam);
      } else if (idle === 'sway' && !st.drag) {
        // slow breathing: the stack opens and closes by under a module, the light swells with it
        var b = Math.sin(st.t * 0.55);
        for (var i = 0; i < 3; i++) slabs[i].z = (i - 1) * (G.pitch + 1.1 * b);
        glow = 0.92 + 0.08 * b;
      }
      var k = host.clientWidth / 80 || 6;
      M.paint(svg, { yaw: yaw, pitch: pitch, slabs: slabs, palette: opts.palette ? opts.palette() : 'dark', glow: glow,
        stroke: Math.max(0.16, Math.min(0.5, 1.9 / k)), id: 'hero' });
    }
    function settle() { intro = null; slabs = M.defaultSlabs(); st.t = 0; if (opts.onRest) opts.onRest(); }

    var tick = ticker(host, function (dt) {
      if (intro) {
        intro.t += dt;
        if (intro.t >= END) settle();
        draw();
        return true;
      }
      st.t += dt;
      var moving = false;
      if (st.homing) {
        var kh = 1 - Math.exp(-dt * 7);
        var dyaw = ((home.yaw - st.yaw + 540) % 360) - 180;
        st.yaw += dyaw * kh; st.pitch += (home.pitch - st.pitch) * kh;
        st.homing = (Math.abs(dyaw) + Math.abs(home.pitch - st.pitch) > 0.05) ? 1 : 0;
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
          // after a pause, drift back toward home and sway a few degrees either side of it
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
      return moving;
    });

    var px = 0, py = 0, pt = 0;
    svg.addEventListener('pointerdown', function (e) {
      if (intro) settle();
      st.drag = true; st.homing = 0; st.vy = st.vp = 0; st.held = 0;
      px = e.clientX; py = e.clientY; pt = performance.now();
      svg.setPointerCapture(e.pointerId); host.classList.add('is-dragging');
      tick.start();
    });
    svg.addEventListener('pointermove', function (e) {
      if (!st.drag) return;
      var now = performance.now(), dt = Math.max(1, now - pt) / 1000;
      var dx = e.clientX - px, dy = e.clientY - py;
      var sens = 180 / Math.max(160, host.clientWidth);   // one width of travel is half a turn
      st.yaw -= dx * sens; st.pitch += dy * sens;
      st.vy = st.vy * 0.5 + (-dx * sens / dt) * 0.5;
      st.vp = st.vp * 0.5 + (dy * sens / dt) * 0.5;
      px = e.clientX; py = e.clientY; pt = now;
      if (reduced) draw();
    });
    function up() {
      if (!st.drag) return;
      st.drag = false; host.classList.remove('is-dragging'); st.held = 0;
      if (reduced || performance.now() - pt > 90) st.vy = st.vp = 0;
      tick.start();
    }
    svg.addEventListener('pointerup', up);
    svg.addEventListener('pointercancel', up);
    host.addEventListener('keydown', function (e) {
      if (e.key === 'Home' || e.key === 'Escape') {
        st.vy = st.vp = 0;
        if (reduced) { st.yaw = home.yaw; st.pitch = home.pitch; draw(); } else { st.homing = 1; tick.start(); }
        e.preventDefault();
        return;
      }
      var d = { ArrowLeft: [8, 0], ArrowRight: [-8, 0], ArrowUp: [0, 6], ArrowDown: [0, -6] }[e.key];
      if (!d) return;
      if (intro) settle();
      st.homing = 0; st.yaw += d[0]; st.pitch = Math.max(-80, Math.min(86, st.pitch + d[1])); st.held = 0;
      draw(); tick.start(); e.preventDefault();
    });

    draw();
    if (idle === 'sway' || intro) tick.start();
    return {
      repaint: draw,
      // for the screenshot tool: freeze the arrival at second t, or skip to rest
      seek: function (t) { tick.stop(); intro = { t: t }; slabs = M.defaultSlabs(); draw(); },
      rest: function () { tick.stop(); settle(); draw(); },
      duration: END
    };
  }

  root.SubfloorMotion = { turntable: turntable, reduced: reduced };
})(window);

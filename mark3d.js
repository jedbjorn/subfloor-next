/* Subfloor Next website: the three-slab mark as real geometry.
 * Shared by the home page (live) and scripts/docs/artwork.mjs (README banner, Open Graph card).
 *
 * Orthographic camera, turntable rotation (yaw about the vertical axis, pitch = elevation).
 * Three glass slabs, each a convex box, stacked on the vertical axis. Because the slabs
 * are separated by horizontal planes, exact occlusion is: slabs in order along the
 * vertical axis as seen by the camera, and within a slab, faces turned away from the
 * camera first, faces turned toward it last.
 *
 * Grid (standard view: yaw 45, pitch 30, a 2:1 projection), module m = 4 units:
 *   slab 12m wide x 6m tall on screen (48 x 24), edge 1m (4), air 2m (8), pitch 3m (12).
 * Edge lines are meant to stay near 2 px: pass `stroke` in units (0.5 up to about 320 px, 0.22 for display sizes).
 * One light, fixed to the camera: from the upper left, in front of the picture plane.
 * The warm source sits under the stack: the lowest slab carries it on its edge and
 * underside, the slabs above only on their lower arris.
 *
 * Glass, round two: a face is clear where you look down through it and reflective toward its far
 * edge, so each top face carries an opacity gradient (dense far, clear near) instead of one flat
 * alpha. The floor slab stays the lightest of the three by reflection, not by being painted white.
 *
 * A slab can also be moved as a body: scaled (sx, sy, st), leaned (lr, ln: degrees toward screen
 * right / toward the viewer), turned (rot), shifted (dx, dy), lifted (z). The reveal uses this.
 *
 * No dependencies. Loads in a browser (window.SubfloorMark) or with require().
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.SubfloorMark = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var DEG = Math.PI / 180;
  var COS30 = Math.cos(30 * DEG);

  // ---- geometry constants (model units) -------------------------------------------
  var GRID = {
    module: 4,
    halfDiag: 24,             // half-width of the rhombus on screen at the standard view
    side: 24 * Math.SQRT2,    // side of the square slab
    thick: 4 / COS30,         // 4 on screen at pitch 30
    pitch: 12 / COS30         // 12 on screen at pitch 30
  };
  var STANDARD = { yaw: 45, pitch: 30 };

  // ---- colour ---------------------------------------------------------------------
  function hex(c) {
    c = c.replace('#', '');
    if (c.length === 3) c = c[0] + c[0] + c[1] + c[1] + c[2] + c[2];
    return [parseInt(c.slice(0, 2), 16), parseInt(c.slice(2, 4), 16), parseInt(c.slice(4, 6), 16)];
  }
  function toHex(rgb) {
    return '#' + rgb.map(function (v) {
      v = Math.max(0, Math.min(255, Math.round(v)));
      return (v < 16 ? '0' : '') + v.toString(16);
    }).join('');
  }
  function mix(a, b, t) {
    return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
  }
  // k = 1 keeps the colour, k < 1 moves toward `lo`, k > 1 toward `hi`.
  function shade(c, k, lo, hi) {
    if (k >= 1) return mix(c, hi, Math.min(1, k - 1));
    return mix(c, lo, Math.min(1, 1 - k));
  }

  // ---- palettes -------------------------------------------------------------------
  // `dark` is for near-black surfaces, `light` for white and paper.
  var PALETTES = {
    dark: {
      slabs: [
        { face: '#3b78e2', face2: '#2f69d8', rim: '#f47b37', rimLo: '#ff9a52', under: '#f47b37', warm: 1.0 },   // structure
        { face: '#7db2ff', face2: '#5e9cfa', rim: '#74acff', rimLo: '#5c97f5', under: '#f47b37', warm: 1 },     // subfloor
        { face: '#c6ddff', face2: '#8fbfff', rim: '#a9ceff', rimLo: '#7fb0fb', under: '#f47b37', warm: 0 }      // floor
      ],
      lo: '#1a4cb4', hi: '#f2f7ff', warmLo: '#5a1f06', warmHi: '#ffc793', line: '#ffffff', sunset: '#f47b37',
      // [far edge, near edge] opacity of each top face
      faceAlpha: [[0.97, 0.92], [0.96, 0.84], [0.97, 0.86]], glint: 0.2,
      rimAlpha: [0.98, 0.94, 0.88], backAlpha: 0.04, lineAlpha: 0.66, backLine: 0.30
    },
    light: {
      slabs: [
        { face: '#2a63cf', face2: '#1f56c2', rim: '#e56420', rimLo: '#f58a3c', under: '#e56420', warm: 1.0 },
        { face: '#4c8af0', face2: '#3172e2', rim: '#2f6fde', rimLo: '#2259c4', under: '#e56420', warm: 1 },
        { face: '#8fbcff', face2: '#5d98f4', rim: '#5b97f2', rimLo: '#3f7fe4', under: '#e56420', warm: 0 }
      ],
      lo: '#0b1f52', hi: '#ffffff', warmLo: '#6b2406', warmHi: '#ffbf8a', line: '#ffffff', sunset: '#e56420',
      faceAlpha: [[0.97, 0.90], [0.94, 0.72], [0.90, 0.52]], glint: 0.22,
      rimAlpha: [0.98, 0.96, 0.94], backAlpha: 0.05, lineAlpha: 0.86, backLine: 0.34,
      // on white the silhouette cannot be a white line: the far edges of a top face take a deep blue hairline
      edge: '#123a8c', edgeAlpha: 0.30
    }
  };

  // ---- light ----------------------------------------------------------------------
  // View space: x right, y up, z toward the viewer.
  function norm(v) {
    var l = Math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    return [v[0] / l, v[1] / l, v[2] / l];
  }
  var LIGHT = norm([-0.5, 0.75, 0.45]);
  var HALF = norm([LIGHT[0], LIGHT[1], LIGHT[2] + 1]);

  // ---- default stack --------------------------------------------------------------
  function defaultSlabs() {
    var s = [];
    for (var i = 0; i < 3; i++) {
      s.push({ z: (i - 1) * GRID.pitch, half: GRID.side / 2, t: GRID.thick, dx: 0, dy: 0, rot: 0, alpha: 1, glow: 1, sx: 1, sy: 1, st: 1, lr: 0, ln: 0 });
    }
    return s;
  }

  // ---- camera ---------------------------------------------------------------------
  function camera(yawDeg, pitchDeg) {
    var cy = Math.cos(yawDeg * DEG), sy = Math.sin(yawDeg * DEG);
    var cp = Math.cos(pitchDeg * DEG), sp = Math.sin(pitchDeg * DEG);
    return {
      // world point -> [screenX, screenY (down), depth (toward viewer)]
      project: function (x, y, z) {
        var x1 = x * cy - y * sy, y1 = x * sy + y * cy;
        return [x1, -z * cp + y1 * sp, y1 * cp + z * sp];
      },
      // world normal -> view-space normal [x right, y up, z toward viewer]
      normal: function (nx, ny, nz) {
        var x1 = nx * cy - ny * sy, y1 = nx * sy + ny * cy;
        return [x1, nz * cp - y1 * sp, y1 * cp + nz * sp];
      },
      above: sp >= 0,
      right: [cy, -sy], near: [sy, cy]   // world directions of screen-right and toward-the-viewer
    };
  }

  function r2(v) { return Math.round(v * 100) / 100; }
  function pts(p) { return p.map(function (q) { return r2(q[0]) + ',' + r2(q[1]); }).join(' '); }

  var uid = 0;

  /* Build the list of faces to paint, in paint order.
   * opts: yaw, pitch, slabs (array), palette ('dark' | 'light' | object), glow (0..1 master warm level),
   *       solid (bool: opaque slabs, for the simplified renders), lines (bool)
   */
  function faces(opts) {
    opts = opts || {};
    var yaw = opts.yaw == null ? STANDARD.yaw : opts.yaw;
    var pitch = opts.pitch == null ? STANDARD.pitch : opts.pitch;
    var pal = typeof opts.palette === 'object' ? opts.palette : PALETTES[opts.palette || 'dark'];
    var slabs = opts.slabs || defaultSlabs();
    var cam = camera(yaw, pitch);
    var glowAll = opts.glow == null ? 1 : opts.glow;
    var lo = hex(pal.lo), hi = hex(pal.hi), warmLo = hex(pal.warmLo), warmHi = hex(pal.warmHi || pal.hi);
    var out = [];

    var order = slabs.map(function (s, i) { return i; });
    order.sort(function (a, b) { return cam.above ? slabs[a].z - slabs[b].z : slabs[b].z - slabs[a].z; });

    order.forEach(function (i) {
      var s = slabs[i], m = pal.slabs[Math.min(i, pal.slabs.length - 1)];
      var a = s.alpha == null ? 1 : s.alpha;
      if (a <= 0.001) return;
      var glow = glowAll * (s.glow == null ? 1 : s.glow);
      var hx = s.half * (s.sx == null ? 1 : s.sx), hy = s.half * (s.sy == null ? 1 : s.sy);
      var ht = s.t * (s.st == null ? 1 : s.st) / 2;
      var cr = Math.cos((s.rot || 0) * DEG), sr = Math.sin((s.rot || 0) * DEG);
      // lean: rotate about a horizontal axis so the side toward `u` goes down
      function lean(v, u, deg) {
        if (!deg) return v;
        var c = Math.cos(deg * DEG), sn = Math.sin(deg * DEG), kx = -u[1], ky = u[0];
        var kv = kx * v[0] + ky * v[1];
        return [v[0] * c + (ky * v[2]) * sn + kx * kv * (1 - c),
                v[1] * c + (-kx * v[2]) * sn + ky * kv * (1 - c),
                v[2] * c + (kx * v[1] - ky * v[0]) * sn];
      }
      function turn(x, y, z) {
        var v = [x * cr - y * sr, x * sr + y * cr, z];
        return lean(lean(v, cam.near, s.ln || 0), cam.right, s.lr || 0);
      }
      function place(x, y, z) {
        var v = turn(x, y, z);
        return cam.project(v[0] + (s.dx || 0), v[1] + (s.dy || 0), v[2] + s.z);
      }
      function nrm(x, y, z) { var v = turn(x, y, z); return cam.normal(v[0], v[1], v[2]); }
      var sq = [[-1, -1], [1, -1], [1, 1], [-1, 1]];
      var top = sq.map(function (c) { return place(c[0] * hx, c[1] * hy, ht); });
      var bot = sq.map(function (c) { return place(c[0] * hx, c[1] * hy, -ht); });
      var sideN = [[0, -1], [1, 0], [0, 1], [-1, 0]];

      var list = [];
      // horizontal faces
      list.push({ kind: 'top', n: nrm(0, 0, 1), p: top, slab: i });
      list.push({ kind: 'under', n: nrm(0, 0, -1), p: bot.slice().reverse(), slab: i });
      for (var k = 0; k < 4; k++) {
        var k2 = (k + 1) % 4;
        list.push({
          kind: 'side', n: nrm(sideN[k][0], sideN[k][1], 0), slab: i,
          p: [top[k], top[k2], bot[k2], bot[k]]
        });
      }
      // faces turned away first
      list.sort(function (f, g) { return f.n[2] - g.n[2]; });

      list.forEach(function (f) {
        var front = f.n[2] > 1e-6;
        if (Math.abs(f.n[2]) <= 1e-6) return; // edge-on
        var lam = Math.max(0, f.n[0] * LIGHT[0] + f.n[1] * LIGHT[1] + f.n[2] * LIGHT[2]);
        var sp = Math.pow(Math.max(0, f.n[0] * HALF[0] + f.n[1] * HALF[1] + f.n[2] * HALF[2]), 26);
        var item = { slab: i, kind: f.kind, front: front, points: f.p, alpha: a };
        var warm = m.warm * glow;

        if (f.kind === 'top') {
          var kt = 0.94 + 0.08 * lam + 0.5 * sp;
          var fa = pal.faceAlpha[i];
          item.fill = toHex(shade(hex(m.face), kt, lo, hi));                 // far edge: reflects the room
          item.fill2 = toHex(shade(hex(m.face2 || m.face), kt, lo, hi));     // near edge: you see through it
          item.sheen = front;
          var d = opts.dense || 0;
          item.fa1 = opts.solid ? 1 : (front ? Math.min(1, fa[0] + d * (1 - fa[0])) : pal.backAlpha);
          item.fa2 = opts.solid ? 1 : (front ? Math.min(1, fa[1] + d * (1 - fa[1]) + 0.2 * sp) : pal.backAlpha);
          item.fillAlpha = 1;
          if (front && opts.glint !== false && pal.glint) {
            // the room's light, reflected: a band parallel to the lit far edge, widest on the floor slab
            var q = f.p, e = [0, 1, 2, 3].map(function (j) { return q[j][0] + q[j][1] * 0.6; });
            var j0 = e.indexOf(Math.min.apply(null, e));            // the corner nearest the light
            var A = q[j0], B = q[(j0 + 1) % 4], C = q[(j0 + 2) % 4], D = q[(j0 + 3) % 4];
            var lerp = function (P, Q, t) { return [P[0] + (Q[0] - P[0]) * t, P[1] + (Q[1] - P[1]) * t]; };
            var u0 = 0.14, u1 = 0.30;
            item.glint = [lerp(A, D, u0), lerp(B, C, u0), lerp(B, C, u1), lerp(A, D, u1)];
            item.glintAlpha = pal.glint * [0.35, 0.6, 1][i];
          }
          item.stroke = front && pal.edge ? pal.edge : pal.line;
          item.strokeAlpha = front ? (pal.edge ? pal.edgeAlpha : pal.lineAlpha) : pal.lineAlpha * pal.backLine;
        } else if (f.kind === 'under') {
          // the underside carries the warm source; it is only painted when it faces the camera,
          // so blue and sunset meet at an edge and never mix through a face
          // only the lowest slab is the lamp; the slabs above keep their blue and
          // are simply brighter underneath, where the light reaches them
          var lamp = i === 0 ? Math.min(1, glow) : 0;
          item.outer = true;
          var cu = mix(shade(hex(m.face), 1.12, lo, hi), hex(m.under), lamp);
          item.fill = toHex(shade(cu, 1.0 + 0.25 * sp, warmLo, i === 0 ? warmHi : hi));
          item.fillAlpha = opts.solid ? 1 : (front ? 0.9 + 0.06 * lamp : 0);
          item.stroke = pal.line;
          item.strokeAlpha = front ? pal.lineAlpha : pal.lineAlpha * pal.backLine;
        } else {
          // edge of the glass: dense, takes the key light; the lowest slab is edge-lit warm
          var isWarm = i === 0;
          var k1 = 0.66 + 0.60 * lam + 0.6 * sp;
          var base = hex(m.rim), baseLo = hex(m.rimLo);
          if (isWarm) {
            // glow fades the warm edge back to the slab's own blue
            base = mix(hex(m.face), base, Math.min(1, glow));
            baseLo = mix(hex(m.face), baseLo, Math.min(1, glow));
          }
          // a lit warm edge goes to a lighter orange, never to white
          var cTop = shade(base, k1, isWarm ? warmLo : lo, isWarm ? mix(warmHi, base, 1 - Math.min(1, glow)) : hi);
          var cBot = shade(baseLo, k1 + (isWarm ? 0.12 : 0), isWarm ? warmLo : lo, isWarm ? mix(warmHi, baseLo, 1 - Math.min(1, glow)) : hi);
          item.fill = toHex(cTop);
          item.fill2 = toHex(cBot);           // lower edge colour, for the vertical gradient
          item.fillAlpha = opts.solid ? 1 : (front ? (pal.rimAlpha.length ? pal.rimAlpha[i] : pal.rimAlpha) : pal.backAlpha);
          item.stroke = pal.line;
          item.strokeAlpha = front ? pal.lineAlpha * 0.8 : pal.lineAlpha * pal.backLine;
          // lower arris picks up the warm source
          item.arris = [f.p[3], f.p[2]];
          item.arrisColor = pal.sunset;
          item.arrisAlpha = (front ? 1 : 0.3) * Math.min(1, warm) * (isWarm ? 0 : 1);
          item.arrisW = 1 + 0.9 * Math.max(0, warm - 1);
        }
        out.push(item);
      });
    });
    return out;
  }

  /* Serialise to SVG markup (inner content, no <svg> wrapper). */
  function markup(opts) {
    opts = opts || {};
    var list = faces(opts);
    var sw = opts.stroke == null ? 0.5 : opts.stroke;
    var id = 'sfm' + (opts.id != null ? opts.id : (uid++));
    var defs = '', body = '';
    list.forEach(function (f, n) {
      var fill = f.fill;
      var gx1, gy1, gx2, gy2, grad = false, p = f.points;
      if (f.kind === 'side' && f.fill2 && f.fill2 !== f.fill) {
        gx1 = (p[0][0] + p[1][0]) / 2; gy1 = (p[0][1] + p[1][1]) / 2;
        gx2 = (p[3][0] + p[2][0]) / 2; gy2 = (p[3][1] + p[2][1]) / 2;
        grad = true;
      } else if (f.kind === 'top' && f.sheen && f.fill2 !== f.fill) {
        var ys = p.map(function (q) { return q[1]; });
        gx1 = 0; gx2 = 0; gy1 = Math.min.apply(null, ys); gy2 = Math.max.apply(null, ys);
        grad = true;
      }
      var top = f.kind === 'top' && f.fa1 != null;
      if (grad && Math.abs(gx1 - gx2) + Math.abs(gy1 - gy2) > 0.01) {
        defs += '<linearGradient id="' + id + 'g' + n + '" gradientUnits="userSpaceOnUse" x1="' + r2(gx1) + '" y1="' + r2(gy1) +
          '" x2="' + r2(gx2) + '" y2="' + r2(gy2) + '"><stop offset="0" stop-color="' + f.fill + '"' + (top && f.fa1 < 1 ? ' stop-opacity="' + r2(f.fa1) + '"' : '') +
          '/><stop offset="1" stop-color="' + f.fill2 + '"' + (top && f.fa2 < 1 ? ' stop-opacity="' + r2(f.fa2) + '"' : '') + '/></linearGradient>';
        fill = 'url(#' + id + 'g' + n + ')';
      } else if (f.kind === 'top' && f.fill2) {
        fill = f.fill2;
        if (top) f.fillAlpha = f.fa2;
      }
      var fa = r2(f.fillAlpha * f.alpha), sa = r2(f.strokeAlpha * f.alpha);
      body += '<polygon points="' + pts(f.points) + '" fill="' + fill + '"' + (fa < 1 ? ' fill-opacity="' + fa + '"' : '') +
        (opts.lines === false || sw <= 0 ? '' : ' stroke="' + f.stroke + '" stroke-opacity="' + sa + '" stroke-width="' + sw + '" stroke-linejoin="round"') + '/>';
      if (f.glint) {
        var gp = f.glint, gid = id + 'r' + n;
        defs += '<linearGradient id="' + gid + '" gradientUnits="userSpaceOnUse" x1="' + r2(gp[0][0]) + '" y1="' + r2(gp[0][1]) + '" x2="' + r2(gp[1][0]) + '" y2="' + r2(gp[1][1]) +
          '"><stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset="0.35" stop-color="#fff" stop-opacity="' + r2(f.glintAlpha) + '"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>';
        body += '<polygon points="' + pts(gp) + '" fill="url(#' + gid + ')"' + (f.alpha < 1 ? ' fill-opacity="' + r2(f.alpha) + '"' : '') + '/>';
      }
      if (f.arris && f.arrisAlpha > 0.01 && opts.lines !== false) {
        var aw = sw * 1.1 * (f.arrisW || 1);
        body += '<line x1="' + r2(f.arris[0][0]) + '" y1="' + r2(f.arris[0][1]) + '" x2="' + r2(f.arris[1][0]) + '" y2="' + r2(f.arris[1][1]) +
          '" stroke="' + f.arrisColor + '" stroke-opacity="' + r2(f.arrisAlpha * f.alpha) + '" stroke-width="' + r2(aw) + '" stroke-linecap="round"/>';
      }
    });
    return (defs ? '<defs>' + defs + '</defs>' : '') + body;
  }

  /* Full standalone SVG string. viewBox is fixed so every view shares one frame. */
  function svg(opts) {
    opts = opts || {};
    var vb = opts.viewBox || '-36 -36 72 72';
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="' + vb + '"' +
      (opts.size ? ' width="' + opts.size + '" height="' + opts.size + '"' : '') +
      ' fill="none" role="img" aria-label="Subfloor">' + markup(opts) + '</svg>';
  }

  /* Paint into an existing <svg> element. */
  function paint(el, opts) {
    el.innerHTML = markup(opts);
  }

  // ---- easing ---------------------------------------------------------------------
  var ease = {
    outCubic: function (t) { return 1 - Math.pow(1 - t, 3); },
    inOutCubic: function (t) { return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; },
    outQuint: function (t) { return 1 - Math.pow(1 - t, 5); },
    inCubic: function (t) { return t * t * t; },
    // settles past the target once and comes back: a slab landing on its bearing
    settle: function (t) {
      var c1 = 1.25, c3 = c1 + 1;
      return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);
    }
  };
  function clamp01(t) { return t < 0 ? 0 : t > 1 ? 1 : t; }
  function span(t, a, b) { return clamp01((t - a) / (b - a)); }

  return {
    GRID: GRID, STANDARD: STANDARD, PALETTES: PALETTES, LIGHT: LIGHT,
    defaultSlabs: defaultSlabs, camera: camera, faces: faces, markup: markup, svg: svg, paint: paint,
    ease: ease, clamp01: clamp01, span: span, hex: hex, toHex: toHex, mix: mix
  };
});

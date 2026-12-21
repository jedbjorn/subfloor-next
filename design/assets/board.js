/* Board-only script: draws the diagrams, wires the live pieces, computes the colour tables. */
(function () {
  'use strict';
  var M = SubfloorMark, Mo = SubfloorMotion, G = M.GRID;
  var $ = function (id) { return document.getElementById(id); };
  var MONO = "font-family=\"'JetBrains Mono', monospace\"";

  /* ---- construction diagram -------------------------------------------------------------- */
  (function () {
    var svg = $('construction'); if (!svg) return;
    var x0 = -62, y0 = -47, w = 124, h = 94;
    svg.setAttribute('viewBox', [x0, y0, w, h].join(' '));
    var s = '<defs><clipPath id="cgc"><rect x="' + x0 + '" y="' + y0 + '" width="' + w + '" height="' + h + '"/></clipPath></defs>';
    // the module grid: two families at 2:1, one module (4) apart
    s += '<g clip-path="url(#cgc)" stroke="#2a2a31" stroke-width="0.18">';
    for (var k = -30; k <= 30; k++) {
      var c = 4 * k + 2;   // vertices of the slabs sit on y = ±x/2 + 4k + 2 (top face centre is at y = -14)
      s += '<path d="M' + x0 + ' ' + (x0 / 2 + c) + 'L' + (x0 + w) + ' ' + ((x0 + w) / 2 + c) + '"/>';
      s += '<path d="M' + x0 + ' ' + (-x0 / 2 + c) + 'L' + (x0 + w) + ' ' + (-(x0 + w) / 2 + c) + '"/>';
    }
    s += '</g>';
    // datum
    s += '<path d="M' + x0 + ' 14H' + (x0 + w) + '" stroke="#f47b37" stroke-width="0.3" stroke-dasharray="1.2 1.2"/>';
    s += '<g>' + M.markup({ id: 'cg', stroke: 0.4 }) + '</g>';
    var dim = '#9c9ca9', t = function (x, y, txt, anchor, col) {
      return '<text x="' + x + '" y="' + y + '" font-size="2.8" ' + MONO + ' fill="' + (col || dim) + '" text-anchor="' + (anchor || 'start') + '" letter-spacing="0.08">' + txt + '</text>';
    };
    var ln = function (d, col) { return '<path d="' + d + '" stroke="' + (col || dim) + '" stroke-width="0.25" fill="none"/>'; };
    // width: 12 m
    s += ln('M-24 31V35M24 31V35M-24 33H24') + t(0, 38.4, '12 m', 'middle');
    // right: edge, air, pitch
    s += ln('M27 -14H31M27 -10H31M27 -2H31M29 -14V-2');
    s += t(33, -11.1, 'edge 1 m') + t(33, -5.1, 'air 2 m');
    s += ln('M47 -14H51M47 -2H51M49 -14V-2M31 -14H47M31 -2H47', '#5a5a66') + t(53, -7.1, 'pitch', 'start') + t(53, -3.6, '3 m', 'start');
    // left: rhombus height 6 m
    s += ln('M-31 -26H-27M-31 -2H-27M-29 -26V-2') + t(-31.5, -13.1, '6 m', 'end');
    s += ln('M-27 -26H-2M-27 -2H-2', '#3a3a45');
    // slope
    s += ln('M-24 -14H-10', '#5a5a66') + '<path d="M-14 -14A10 10 0 0 0 -15.06 -18.47" stroke="' + dim + '" stroke-width="0.25" fill="none"/>';
    s += t(-58, -18, '2 : 1') + t(-58, -14.5, '26.57°') + ln('M-45.5 -15.4H-25.5', '#5a5a66');
    // light
    s += '<path d="M-56 -42L-44.6 -33.4" stroke="#ebebf0" stroke-width="0.35"/><path d="M-44 -33L-46.9 -33.6L-45.4 -35.7Z" fill="#ebebf0"/>' + t(-56, -43.6, 'light', 'start', '#ebebf0');
    s += t(x0 + w - 2, 12.6, 'datum', 'end', '#f58a4d');
    s += t(x0 + 2, y0 + h - 2.4, 'yaw 45° · elevation 30° · module m = 1/12 width', 'start', '#828290');
    svg.innerHTML = s;
  })();

  /* ---- clear space ----------------------------------------------------------------------- */
  (function () {
    var svg = $('clearspace'); if (!svg) return;
    var W = (window.SF_DIMS ? SF_DIMS.lockupNextHorizontal[0] : 230.075), H = 52, p = 12;
    svg.setAttribute('viewBox', [-30, -24, W + 60, H + 56].join(' '));
    var s = '';
    s += '<rect x="' + (-p) + '" y="' + (-p) + '" width="' + (W + 2 * p) + '" height="' + (H + 2 * p) + '" fill="rgba(110,168,254,0.05)" stroke="#6ea8fe" stroke-width="0.3" stroke-dasharray="1.6 1.6"/>';
    s += '<rect x="0" y="0" width="' + W + '" height="' + H + '" fill="#131316" stroke="#2a2a31" stroke-width="0.25"/>';
    s += '<image href="svg/lockup-next-horizontal.svg" x="0" y="0" width="' + W + '" height="' + H + '"/>';
    var d = '#6ea8fe';
    var dimH = function (x1, x2, y) { return '<path d="M' + x1 + ' ' + (y - 1.6) + 'V' + (y + 1.6) + 'M' + x2 + ' ' + (y - 1.6) + 'V' + (y + 1.6) + 'M' + x1 + ' ' + y + 'H' + x2 + '" stroke="' + d + '" stroke-width="0.3"/>'; };
    var dimV = function (y1, y2, x) { return '<path d="M' + (x - 1.6) + ' ' + y1 + 'H' + (x + 1.6) + 'M' + (x - 1.6) + ' ' + y2 + 'H' + (x + 1.6) + 'M' + x + ' ' + y1 + 'V' + y2 + '" stroke="' + d + '" stroke-width="0.3"/>'; };
    var tx = function (x, y, txt, a) { return '<text x="' + x + '" y="' + y + '" font-size="4.6" ' + MONO + ' fill="#8ab9ff" text-anchor="' + (a || 'middle') + '">' + txt + '</text>'; };
    s += dimH(W, W + p, H / 2) + tx(W + p / 2, H / 2 - 3.2, 'x');
    s += dimV(-p, 0, W / 2) + tx(W / 2 + 3.6, -p / 2 + 1.2, 'x', 'start');
    s += dimV(H, H + p, W / 2) + tx(W / 2 + 3.6, H + p / 2 + 1.2, 'x', 'start');
    // x is the pitch: shown on the mark
    s += dimV(12, 24, -6) + tx(-8.6, 19.2, 'x', 'end');
    s += '<path d="M-4.4 12H0M-4.4 24H0" stroke="' + d + '" stroke-width="0.2" stroke-dasharray="0.8 0.8"/>';
    s += '<text x="' + (-p) + '" y="' + (H + p + 10.5) + '" font-size="4.4" ' + MONO + ' fill="#828290">x = one pitch = 3 m</text>';
    svg.innerHTML = s;
  })();

  /* ---- live mark ------------------------------------------------------------------------- */
  var turnApi = null;
  (function () {
    var host = $('turn'); if (!host) return;
    var out = $('readout');
    turnApi = Mo.turntable(host, {
      id: 'turn', viewBox: '-40 -40 80 80',
      onChange: function (yaw, pitch) {
        var y = ((Math.round(yaw) % 360) + 360) % 360;
        out.textContent = 'yaw ' + y + '° · pitch ' + Math.round(pitch) + '°';
      }
    });
    Array.prototype.forEach.call(document.querySelectorAll('[data-view]'), function (b) {
      b.addEventListener('click', function () {
        var v = b.getAttribute('data-view').split(',').map(Number);
        turnApi.view(v[0], v[1]);
        Array.prototype.forEach.call(document.querySelectorAll('[data-view]'), function (o) { o.classList.toggle('pill--primary', o === b); });
      });
    });
    host.addEventListener('pointerdown', function () {
      Array.prototype.forEach.call(document.querySelectorAll('[data-view]'), function (o) { o.classList.remove('pill--primary'); });
    });
    [['v-plan', 45, 86], ['v-elev', 45, 4], ['v-under', 30, -28]].forEach(function (v) {
      var el = $(v[0]); el.setAttribute('viewBox', '-36 -36 72 72'); el.setAttribute('fill', 'none');
      M.paint(el, { yaw: v[1], pitch: v[2], id: v[0] });
    });
  })();

  /* ---- reveal: the full lockup, and the three takes side by side ------------------------------ */
  var revealApi = null, takes = {};
  (function () {
    var host = $('reveal'); if (!host) return;
    var d = window.SF_DIMS ? SF_DIMS.wordmarkNext : [170.075, 21.35];
    var pick = host.getAttribute('data-variant') || 'medium';
    revealApi = Mo.reveal(host, { variant: pick, wordmark: 'svg/wordmark-next.svg', wordW: d[0], wordH: d[1], padX: 34, padY: 30 });
    $('replay').addEventListener('click', function () { revealApi.replay(); });
    ['subtle', 'medium', 'full'].forEach(function (v) {
      var h = $('rv-' + v); if (!h) return;
      takes[v] = Mo.reveal(h, { variant: v, padX: 16, padY: 12 });
    });
    Array.prototype.forEach.call(document.querySelectorAll('[data-replay]'), function (b) {
      b.addEventListener('click', function () { var t = takes[b.getAttribute('data-replay')]; if (t) t.replay(); });
    });
  })();

  /* ---- the beats: eight frames of the medium take ------------------------------------------- */
  (function () {
    var host = $('strip'); if (!host) return;
    var beats = [[-0.2, 'falls, stretched'], [0.06, 'lands off, squashed'], [0.3, 'rests, out of line'], [0.46, 'looks at the stack'], [0.9, 'crouches'], [1.07, 'hops'], [1.3, 'lands square'], [1.6, 'the light comes up']];
    var h = '';
    beats.forEach(function (b, i) {
      var slabs = M.defaultSlabs(), sc = Mo.arrive(slabs, Mo.LAND + b[0], 'medium');
      h += '<figure>' + M.svg({ viewBox: '-36 -42 72 74', slabs: slabs, yaw: 45 - 52 * (1 - sc.cam), pitch: 30 - 17 * (1 - sc.cam), id: 'st' + i, stroke: 0.4 }) +
        '<figcaption><b>' + (b[0] < 0 ? '−' : '+') + Math.abs(b[0]).toFixed(2) + ' s</b>' + b[1] + '</figcaption></figure>';
    });
    host.innerHTML = h;
  })();

  /* ---- status: the sets, the names, the candidates -------------------------------------------- */
  var I = window.SubfloorIcons;
  (function () {
    if (!I) return;
    var glyphs = ['done', 'working', 'waiting', 'review', 'returned', 'failed', 'offline', 'locked', 'connected'];
    var COLS = { '': glyphs.concat(['warning', 'you', 'blocked']), a: glyphs.concat(['you', 'warning', 'blocked']) };
    function at(markup, z) {
      return markup.replace('class="st ', 'style="--st:' + z + 'px" class="st ').replace('class="sig ', 'style="--sg:' + (z + 2) + 'px;pointer-events:none" tabindex="-1" class="sig ');
    }
    Array.prototype.forEach.call(document.querySelectorAll('[data-set]'), function (host) {
      var map = host.getAttribute('data-set'), cols = COLS[map];
      var h = '<table class="sizes-t"><tr><th></th>' + cols.map(function () { return '<th></th>'; }).join('') + '<th colspan="2">counts</th></tr>';
      [[20, ''], [16, ''], [14, ''], [20, 'grey'], [16, 'grey'], [14, 'grey']].forEach(function (r) {
        h += '<tr class="' + r[1] + '"><td>' + r[0] + (r[1] ? ' grey' : ' px') + '</td>';
        cols.forEach(function (n) { h += '<td>' + at(I.statusMarkup(n, { map: map }), r[0]) + '</td>'; });
        h += '<td>' + at(I.statusMarkup('blocked', { map: map, count: 1 }), r[0] + 2) + '</td><td>' + at(I.statusMarkup('you', { map: map, count: 2 }), r[0] + 2) + '</td></tr>';
      });
      host.innerHTML = h + '</table>';
    });

    /* The proof: each status drawn at 14 px on a 14 px canvas, then shown six times larger with hard pixels.
       Grey comes from a filter, so what is compared is shape and weight, not hue. */
    Array.prototype.forEach.call(document.querySelectorAll('[data-proof]'), function (host) {
      var m = host.closest('[data-map]'), map = m ? m.getAttribute('data-map') : '';
      var cs = getComputedStyle(host), v = function (n) { return cs.getPropertyValue('--' + n).trim(); };
      var tone = { settled: v('settled'), quiet: v('dim'), info: v('blue-text'), warn: v('amber'), stop: v('danger'), news: v('ok') };
      var fill = { warn: [v('amber-fill'), v('on-amber')], stop: [v('danger-fill'), v('on-danger')] };
      host.getAttribute('data-proof').split(',').forEach(function (name) {
        var st = I.status(name, map), inner, attrs = '';
        if (st.level === 'attention') inner = I.SIGNS[st.icon]({ fill: fill[st.tone][0], on: fill[st.tone][1], rim: '' });
        else { inner = I.GLYPHS[st.icon]; attrs = ' fill="none" stroke="' + tone[st.tone] + '" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"'; }
        var src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="14" height="14"' + attrs + '>' + inner + '</svg>');
        var fig = document.createElement('figure'), cv = document.createElement('canvas'), img = new Image();
        cv.width = 14; cv.height = 14;
        img.onload = function () { cv.getContext('2d').drawImage(img, 0, 0, 14, 14); };
        img.src = src;
        fig.appendChild(cv);
        fig.insertAdjacentHTML('beforeend', '<figcaption>' + st.label + '</figcaption>');
        host.appendChild(fig);
      });
    });

    var names = $('names');
    if (names) {
      var order = ['done', 'stopped', 'working', 'waiting', 'review', 'returned', 'failed', 'offline', 'warning', 'locked', 'unlocked', 'connected', 'you', 'blocked', 'count'];
      names.innerHTML = order.map(function (n) {
        if (n === 'count') return '<div class="nm nm-2">' + I.statusMarkup('blocked', { count: 1, label: '1 blocked' }) + I.statusMarkup('you', { count: 2, label: '2 need you' }) + '<b>count</b><small>a sign with a number</small></div>';
        var st = I.STATUS[n];
        return '<div class="nm">' + I.statusMarkup(n) + '<b>' + n + '</b><small>' + st.label + '</small></div>';
      }).join('');
    }
    var COL = { amber: 'var(--amber-fill)', warn: 'var(--amber)', red: 'var(--danger-fill)', dim: 'var(--dim)' };
    function one(name, z, tone) {
      var sign = name.indexOf('sign') === 0, zz = sign ? z + 2 : z;
      return '<span style="display:inline-grid;width:' + zz + 'px;height:' + zz + 'px;color:' + COL[tone] + ';--on-sign:' + (tone === 'red' ? 'var(--on-danger)' : 'var(--on-amber)') + '">' + I.svg(name).replace('<svg', '<svg style="width:100%;height:100%"') + '</span>';
    }
    function card(c, row) {
      return '<div class="cand' + (c[3] ? ' on' : '') + '">' + (c[3] ? '<span class="tick">In the set</span>' : '') + '<div class="sz">' + row + '</div><div class="sz g">' + row + '</div><b>' + c[1] + '</b><small>' + c[2] + '</small></div>';
    }
    // beside: a sign every candidate is drawn next to, [name, tone]
    function cands(id, tone, list, beside) {
      var host = $(id); if (!host) return;
      host.innerHTML = list.map(function (c) {
        return card(c, [20, 16, 14].map(function (z) {
          return beside ? '<span class="pr">' + one(c[0], z, tone) + one(beside[0], z, beside[1]) + '</span>' : one(c[0], z, tone);
        }).join(''));
      }).join('');
    }
    cands('cand-you', 'amber', [
      ['sign-you', 'A triangle with !', 'Three corners against the stop sign\'s eight. Drawn wider than the stop sign, with its point a little higher, so the two weigh the same.', 1],
      ['sign-you-disc', 'A disc with !', 'Mapping A. At list size the disc and the stop sign are two round shapes of one width.'],
      ['sign-you-nested', 'A triangle in a disc', 'Two containers. The mark inside is 6 px at list size and fills in.'],
      ['sign-you-person', 'A disc with a person', 'Says "you" outright, but it looks like an account button.']
    ]);
    cands('cand-blocked', 'red', [
      ['sign-blocked', 'A stop sign', 'Eight sides, flat on top, darker than the triangle in grey. Unchanged.', 1],
      ['sign-blocked-square', 'A square', 'The clearest silhouette, but it reads as an app icon or a stop button.'],
      ['sign-blocked-circle', 'A disc', 'Round, like a notification dot. It needs its colour to say stop.'],
      ['arrow-bar', 'The bare arrow', 'The redline as drawn. A plain glyph for the most serious state: too quiet.']
    ]);
    cands('cand-warning', 'warn', [
      ['asterisk', 'An asterisk', '"With an asterisk": it works, but read the note. Six open arms, no outline and no "!", so it is neither the sign nor its mark.', 1],
      ['diamond', 'A hollow diamond', 'The caution road sign. But it is a third outline with a mark in it: a quiet sign, and from above a triangle.'],
      ['squiggle', 'A squiggle', 'An editor\'s warning underline. Slight at 14 px, and it means little without the text above it.'],
      ['bang', 'A bare !', 'The needs-you mark without its triangle: two statuses that differ only by a container.']
    ], ['sign-you', 'amber']);
    cands('cand-waiting', 'dim', [
      ['hourglass', 'An hourglass', 'Unmistakable, and no ring, so it cannot be taken for a sign.', 1],
      ['dots', 'Three dots', 'Quietest, but it is the "more" menu everywhere else.'],
      ['clock', 'A clock', 'A ring with something in it: too close to level 3.']
    ]);
    (function () {
      var host = $('cand-count'); if (!host) return;
      var z = 'style="--sg:22px;pointer-events:none" tabindex="-1" class="sig ';
      var red = I.statusMarkup('blocked', { count: 1 }).replace('class="sig ', z);
      host.innerHTML = [
        ['', 'A number in the triangle', 'The outline is still the kind, and both counts are made the same way: a sign with a number in it.', 1,
          I.statusMarkup('you', { count: 2 }).replace('class="sig ', z)],
        ['', 'The triangle, number beside', 'Holds any number, but it is two objects where the red count is one, and half as wide again.', 0,
          '<span class="beside">' + I.statusMarkup('you').replace('class="sig ', z) + '2</span>'],
        ['', 'A round count', 'The first redline. Beside the red count, in grey, it is the stop sign again: the reason the disc went.', 0,
          I.statusMarkup('you', { count: 2, map: 'a' }).replace('class="sig ', z)]
      ].map(function (c) { return card(c, red + c[4]); }).join('');
    })();
    I.sync(document);
    if (I.sides) I.sides(document);
  })();

  /* ---- easing curves, drawn from their numbers ------------------------------------------------ */
  Array.prototype.forEach.call(document.querySelectorAll('[data-curve]'), function (el) {
    var c = el.getAttribute('data-curve').split(',').map(Number), w = 40, h = 20, x0 = 7, y0 = 27;
    el.setAttribute('viewBox', '0 0 54 34'); el.setAttribute('fill', 'none');
    el.innerHTML = '<path d="M' + x0 + ' ' + y0 + 'H' + (x0 + w) + 'M' + x0 + ' ' + (y0 - h) + 'H' + (x0 + w) + '" stroke="#2a2a31" stroke-width="1"/>' +
      '<path d="M' + x0 + ' ' + y0 + 'C' + (x0 + c[0] * w) + ' ' + (y0 - c[1] * h) + ' ' + (x0 + c[2] * w) + ' ' + (y0 - c[3] * h) + ' ' + (x0 + w) + ' ' + (y0 - h) + '" stroke="#f47b37" stroke-width="1.5" stroke-linecap="round"/>';
  });

  /* ---- NEXT at size ------------------------------------------------------------------------ */
  (function () {
    var host = $('nx'); if (!host) return;
    host.innerHTML = [20, 24, 28, 32, 48].map(function (z) {
      var big = z >= 48;
      return '<div class="r"><span class="code">' + z + ' px</span>' +
        '<div><img src="svg/' + (big ? 'lockup-next-horizontal' : 'lockup-compact-next') + '.svg" style="height:' + z + 'px" alt="Subfloor Next"></div>' +
        '<div class="lt"><img src="svg/' + (big ? 'lockup-next-horizontal-on-light' : 'lockup-compact-next-on-light') + '.svg" style="height:' + z + 'px" alt="Subfloor Next"></div></div>';
    }).join('');
  })();

  /* ---- the correction, in the product ------------------------------------------------------- */
  (function () {
    function replay(el) { if (!el) return; el.classList.remove('sf-correct'); void el.offsetWidth; el.classList.add('sf-correct'); }
    Array.prototype.forEach.call(document.querySelectorAll('[data-correct]'), function (b) {
      var el = $(b.getAttribute('data-correct') === 'unit' ? 'cx-row' : 'cx-msg');
      b.addEventListener('click', function () { replay(el); });
      if ('IntersectionObserver' in window && el) {
        var seen = false;
        new IntersectionObserver(function (e) { if (!seen && e[0].isIntersecting) { seen = true; replay(el); } }, { threshold: 0.6 }).observe(el);
      }
    });
    var see = $('news-see'), reset = $('news-reset');
    if (see) {
      see.addEventListener('click', function () { var n = document.querySelector('#news-demo .st--news'); if (n) n.classList.add('is-seen'); });
      reset.addEventListener('click', function () { var n = document.querySelector('#news-demo .st--news'); if (n) n.classList.remove('is-seen'); });
    }
  })();

  /* ---- rejected sketches ------------------------------------------------------------------ */
  (function () {
    function stack(fn) { return M.defaultSlabs().map(function (s, i) { fn(s, i); return s; }); }
    var v = {
      'rj-a': stack(function () {}),
      'rj-b': stack(function (s, i) { s.dx = (i - 1) * -7; s.dy = (i - 1) * -7; }),
      'rj-c': stack(function (s, i) { s.half = G.side / 2 * [1, 0.8, 0.6][i]; }),
      'rj-d': stack(function (s, i) { s.rot = (i - 1) * 15; })
    };
    Object.keys(v).forEach(function (id) {
      var el = $(id); if (!el) return;
      el.setAttribute('viewBox', '-34 -34 68 68'); el.setAttribute('fill', 'none');
      M.paint(el, { slabs: v[id], id: id });
    });
  })();

  /* ---- colour tokens ---------------------------------------------------------------------- */
  var TOKENS = [
    ['Surface', [['canvas', 'Under the floor: drawers, rails'], ['bg', 'Home surface'], ['panel', 'Cards, messages'], ['raised', 'Selected, floating'], ['hover', 'A row under the pointer'], ['line', 'Hairlines']]],
    ['Ink', [['ink', 'Text'], ['dim', 'Secondary, labels'], ['faint', 'Meta, codes at rest']]],
    ['Blue', [['blue-hi', 'Floor slab'], ['blue', 'Accent: pills, active tab'], ['blue-lo', 'Structure slab, pill edge']]],
    ['Sunset', [['sunset', 'The light: datum, lit edge, live'], ['sunset-lo', 'Shade of the lit edge']]],
    ['Status', [['settled', 'Done: the grey check'], ['blue-text', 'In motion: review, sent back'], ['amber-fill', 'Needs you: the sign'], ['amber', 'Warning: the glyph'], ['danger-fill', 'Blocked, failed'], ['ok', 'News only (proposal)']]]
  ];
  function parse(c) {
    c = c.trim();
    if (c[0] === '#') { var h = M.hex(c); return [h[0], h[1], h[2], 1]; }
    var m = c.match(/rgba?\(([^)]+)\)/);
    if (m) { var p = m[1].split(/[,\s/]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; }
    return [0, 0, 0, 1];
  }
  function over(fg, bg) { var a = fg[3]; return [fg[0] * a + bg[0] * (1 - a), fg[1] * a + bg[1] * (1 - a), fg[2] * a + bg[2] * (1 - a), 1]; }
  function lum(c) {
    var f = function (v) { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  }
  function ratio(a, b) { var l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); }
  function hue(c) {
    var r = c[0] / 255, g = c[1] / 255, b = c[2] / 255, mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn, h = 0;
    if (d) { if (mx === r) h = ((g - b) / d) % 6; else if (mx === g) h = (b - r) / d + 2; else h = (r - g) / d + 4; }
    h = Math.round(h * 60); return h < 0 ? h + 360 : h;
  }
  function css(c) { return 'rgb(' + c.slice(0, 3).map(Math.round).join(',') + ')'; }

  ['th-dark', 'th-light'].forEach(function (id) {
    var host = $(id); if (!host) return;
    var cs = getComputedStyle(host), html = '';
    TOKENS.forEach(function (g) {
      html += '<div class="grp"><span class="label">' + g[0] + '</span><div class="sws">';
      g[1].forEach(function (tk) {
        var v = cs.getPropertyValue('--' + tk[0]).trim();
        html += '<div class="sw"><i style="background:var(--' + tk[0] + ')"></i><b>' + tk[0] + '</b><code>' + v + '</code><span>' + tk[1] + '</span></div>';
      });
      html += '</div></div>';
    });
    host.insertAdjacentHTML('beforeend', html);
  });

  var PAIRS = [
    ['Text', 'ink', 'bg', 'on the home surface'], ['Text', 'ink', 'panel', 'on a card'],
    ['Secondary', 'dim', 'bg', ''], ['Secondary', 'dim', 'panel', 'on a card'],
    ['Meta', 'faint', 'bg', ''], ['Meta', 'faint', 'panel', 'on a card'], ['Meta', 'faint', 'raised', 'on a raised surface'],
    ['Meta', 'dim', 'hover', 'under the pointer: it takes --dim'], ['Meta', 'dim', ['blue:13', 'panel'], 'on the selected row: it takes --dim'],
    ['Link, role code', 'blue-text', 'bg', ''],
    ['Primary pill', 'on-blue', 'blue', 'text on blue'],
    ['NEXT', 'sunset-text', 'bg', 'sunset as text'],
    ['Datum, lit edge', 'sunset', 'bg', 'line', 3],
    ['Grey check', 'settled', 'panel', 'glyph', 3],
    ['In review', 'blue-text', 'panel', 'glyph', 3],
    ['Needs you, the sign', 'amber-fill', 'panel', 'solid shape', 3, 'amber-rim'],
    ['Needs you, its mark', 'on-amber', 'amber-fill', 'cut-out', 3],
    ['Needs you, the label', 'amber', ['amber-fill:13', 'raised'], 'text'],
    ['Warning', 'amber', 'panel', 'glyph', 3],
    ['Blocked, the sign', 'danger-fill', 'panel', 'solid shape', 3],
    ['Blocked, its mark', 'on-danger', 'danger-fill', 'cut-out', 3],
    ['Blocked, the label', 'danger', ['danger-fill:13', 'raised'], 'text']
  ];
  ['cr-dark', 'cr-light'].forEach(function (id) {
    var host = $(id); if (!host) return;
    var cs = getComputedStyle(host), get = function (n) { return parse(cs.getPropertyValue('--' + n)); };
    var html = '<table class="cr"><tr><th></th><th>' + (id === 'cr-dark' ? 'Dark' : 'Light') + '</th><th style="text-align:right">Ratio</th><th></th></tr>';
    PAIRS.forEach(function (p) {
      var fg = get(p[1]), bg;
      if (Array.isArray(p[2])) {
        // 'token:13' means 13% of that colour mixed into the second (the slide-out's tinted surface)
        var top = p[2][0].split(':'), tc = get(top[0]);
        if (top[1]) tc = [tc[0], tc[1], tc[2], top[1] / 100];
        bg = over(tc, get(p[2][1]));
      } else bg = get(p[2]);
      // a sign with a rim is judged by its rim against the surface
      if (p[5] && cs.getPropertyValue('--' + p[5]).trim() !== 'transparent') fg = get(p[5]);
      var r = ratio(fg, bg), need = p[4] || 4.5;
      var grade = r >= 7 ? 'AAA' : r >= 4.5 ? 'AA' : r >= 3 ? (need === 3 ? 'OK' : 'LARGE') : 'LOW';
      html += '<tr><td><span class="chipc" style="background:' + css(bg) + ';color:' + css(fg) + '">' + (need === 3 ? '●' : 'Aa') + '</span></td>' +
        '<td>' + p[0] + '<span class="u">' + (p[3] || '') + (need === 3 ? ' · needs 3' : '') + '</span></td>' +
        '<td class="n">' + r.toFixed(2) + ' : 1</td><td class="g' + (grade === 'LARGE' || grade === 'LOW' ? ' lg' : '') + '">' + grade + '</td></tr>';
    });
    host.innerHTML = html + '</table>';
  });

  (function () {
    var cs = getComputedStyle(document.documentElement);
    var s = parse(cs.getPropertyValue('--sunset')), a = parse(cs.getPropertyValue('--amber-fill'));
    if ($('hue-sunset')) $('hue-sunset').textContent = cs.getPropertyValue('--sunset').trim() + ' · hue ' + hue(s) + '°';
    if ($('hue-amber')) $('hue-amber').textContent = cs.getPropertyValue('--amber-fill').trim() + ' · hue ' + hue(a) + '°';
  })();

  /* ---- for the screenshot tool: put the reveal at a given second -------------------------- */
  window.__seek = function (t) { if (revealApi) revealApi.seek(t); };
  window.__rest = function () { if (revealApi) revealApi.rest(); for (var k in takes) takes[k].rest(); };
  window.__take = function (v, t) { if (takes[v]) takes[v].seek(t); };
  window.__takes = function (t) { for (var k in takes) takes[k].seek(t); };
  window.__view = function (yaw, pitch) { if (turnApi) turnApi.set(yaw, pitch); };
})();

/* Subfloor Next — "Daylight", round two
 * icons.js: the status icons and signs, and the small script that makes a sign slide its label out.
 *
 * One grid: 24 x 24, 2 px round stroke, round joins, live area 3..21 (the same grid and weight as
 * Lucide, which the app already uses, so the two sit side by side).
 * Two forms:
 *   glyph: an open line drawing, no container. Grey when settled, coloured when in motion.
 *          A warning is a glyph: amber, its own drawing where there is one (offline), else the asterisk.
 *   sign:  a solid shape with the mark cut out of it. The shape says what kind of thing it is:
 *          triangle = waiting on you, stop sign = blocked.
 *
 * In a page, write <i data-st="done"></i> or <i data-ic="check"></i>; hydrate() swaps in the SVG.
 * Works from file://, no dependencies. Also loads in Node for the static exports.
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else { root.SubfloorIcons = factory(); if (root.document) root.SubfloorIcons.boot(); }
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  // ---- glyphs: stroke only, currentColor ---------------------------------------------------
  var GLYPHS = {
    // done, verified, passed
    check: '<path d="M5 12.5l4.5 4.5L19 7"/>',
    // waiting, queued: two bearings and the sand between
    hourglass: '<path d="M7 3.5h10M7 20.5h10"/><path d="M8 3.5V7l8 10v3.5M16 3.5V7L8 17v3.5"/>',
    // in review
    clipboard: '<path d="M9 5H7a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="9" y="3" width="6" height="4" rx="1"/><path d="M9 12h6M9 16h3.5"/>',
    // sent back by a reviewer
    'return': '<path d="M20 5v6a4 4 0 0 1-4 4H5"/><path d="M9 11l-4 4 4 4"/>',
    // a check failed; in grey, work that was stopped on purpose
    x: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
    // vault
    lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>',
    unlock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 7.6-1.8"/>',
    // tailnet: two halves of a link, joined
    link: '<path d="M10 7H8a5 5 0 0 0 0 10h2M14 7h2a5 5 0 0 1 0 10h-2M8.5 12h7"/>',
    // offline: the same link, parted and struck
    'link-off': '<path d="M9 7H8a5 5 0 0 0-1.5 9.8M15 17h1a5 5 0 0 0 1.5-9.8"/><path d="M5 20L19 4"/>',
    // a warning with no drawing of its own: "with an asterisk". Six arms, no outline, no "!"
    asterisk: '<path d="M12 4.5v15M5.5 8.25l13 7.5M18.5 8.25l-13 7.5"/>',
    // send, on the round pill
    'arrow-up': '<path d="M12 19V5M6 11l6-6 6 6"/>',
    // stop a run, on the stop pill: the one solid control glyph, a square in the words' own colour.
    // Never red, and never the stop sign: that is a status (blocked)
    stop: '<rect x="4" y="4" width="16" height="16" rx="3" fill="currentColor" stroke="none"/>',
    // overlay controls
    'chevron-left': '<path d="M14.5 5.5L8 12l6.5 6.5"/>',
    'chevron-right': '<path d="M9.5 5.5L16 12l-6.5 6.5"/>',
    // the picker's closed state
    'chevron-down': '<path d="M5.5 9.5L12 16l6.5-6.5"/>',
    expand: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
    close: '<path d="M6 6l12 12M18 6L6 18"/>',
    file: '<path d="M13 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9z"/><path d="M13 3v6h6"/>',
    image: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 16l5-5 4 4 3-3 6 6"/><circle cx="15.5" cy="8.5" r="1.2"/>',
    // candidates not taken, kept for the comparison on the board
    dots: '<path d="M5.5 12h.01M12 12h.01M18.5 12h.01" stroke-width="3"/>',
    clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
    'arrow-bar': '<path d="M3.5 12h11M10.5 7.5L15 12l-4.5 4.5M19.5 5.5v13"/>',
    bang: '<path d="M12 4.5v9.5"/><path d="M12 19h.01" stroke-width="2.6"/>',
    diamond: '<path d="M12 3.2l8.8 8.8-8.8 8.8-8.8-8.8z"/><path d="M12 12h.01" stroke-width="3"/>',
    squiggle: '<path d="M3 15.5l3-7 3 7 3-7 3 7 3-7 3 7"/>'
  };

  // ---- signs: a solid shape (currentColor) with the mark cut out (--on-sign) -----------------
  // `cut` is drawn in the colour of what is behind the sign's meaning: dark on a bright sign.
  var CUTS = {
    // the "!" of needs you: set low, where the triangle is wide, and cut heavier than a glyph so it holds at 14 px
    bangTri: '<path d="M12 8.3v5" stroke-width="2.5"/><path d="M12 17.5h.01" stroke-width="3"/>',
    bang: '<path d="M12 6.6v6.2"/><path d="M12 17.1h.01" stroke-width="2.9"/>',
    stop: '<path d="M6.4 12h7.2M10.6 8.3l3.7 3.7-3.7 3.7M17.7 7.8v8.4"/>',
    person: '<circle cx="12" cy="9.3" r="2.5"/><path d="M7 17.6a5 5 0 0 1 10 0"/>',
    triangle: '<path d="M12 5.6l6.4 11H5.6z" stroke-width="1.7"/><path d="M12 10.2v2.8" stroke-width="1.6"/><path d="M12 15.1h.01" stroke-width="1.9"/>'
  };
  // A closed polygon with every corner rounded to radius r (points clockwise on screen).
  function roundPoly(pts, r) {
    var n = pts.length, d = '', f = function (v) { return Math.round(v * 100) / 100; };
    for (var i = 0; i < n; i++) {
      var p0 = pts[(i + n - 1) % n], p1 = pts[i], p2 = pts[(i + 1) % n];
      var ax = p0[0] - p1[0], ay = p0[1] - p1[1], bx = p2[0] - p1[0], by = p2[1] - p1[1];
      var la = Math.sqrt(ax * ax + ay * ay), lb = Math.sqrt(bx * bx + by * by);
      var ang = Math.acos((ax * bx + ay * by) / (la * lb)), t = r / Math.tan(ang / 2);
      var s1 = [p1[0] + ax / la * t, p1[1] + ay / la * t], s2 = [p1[0] + bx / lb * t, p1[1] + by / lb * t];
      d += (i ? 'L' : 'M') + f(s1[0]) + ' ' + f(s1[1]) + 'A' + r + ' ' + r + ' 0 0 1 ' + f(s2[0]) + ' ' + f(s2[1]);
    }
    return d + 'Z';
  }
  var SHAPES = {
    // needs you: an equilateral triangle, 23.1 wide where the stop sign is 21, so the two weigh the same.
    // Its point stands 0.2 above the stop sign's top and its base 0.7 above the stop sign's foot.
    triangle: roundPoly([[12, -0.4], [24.8, 21.8], [-0.8, 21.8]], 1.7),
    // blocked: the road sign, an octagon, flat on top, 21 across
    stop: roundPoly([[7.8, 1.5], [16.2, 1.5], [22.5, 7.8], [22.5, 16.2], [16.2, 22.5], [7.8, 22.5], [1.5, 16.2], [1.5, 7.8]], 0.7),
    // not in the set: kept for the comparison on the board
    circle: 'M12 1.5a10.5 10.5 0 1 1 0 21a10.5 10.5 0 1 1 0-21Z',
    square: roundPoly([[2, 2], [22, 2], [22, 22], [2, 22]], 4.5)
  };
  function signInner(shape, cut, opts) {
    opts = opts || {};
    var on = opts.on || 'var(--on-sign, #131316)';
    var rim = opts.rim === undefined ? 'var(--sign-rim, transparent)' : opts.rim;
    return '<path d="' + SHAPES[shape] + '" fill="' + (opts.fill || 'currentColor') + '"/>' +
      (rim ? '<path d="' + SHAPES[shape] + '" fill="none" stroke="' + rim + '" stroke-width="1.3"/>' : '') +
      (cut ? '<g fill="none" stroke="' + on + '" stroke-width="' + (opts.cutWidth || 2.3) + '" stroke-linecap="round" stroke-linejoin="round">' + cut + '</g>' : '');
  }
  var SIGNS = {
    'sign-you': function (o) { return signInner('triangle', CUTS.bangTri, o); },
    'sign-blocked': function (o) { return signInner('stop', CUTS.stop, o); },
    // empty shapes, for a number: the header count
    'shape-triangle': function (o) { return signInner('triangle', '', o); },
    'shape-stop': function (o) { return signInner('stop', '', o); },
    // candidates not taken
    'sign-you-disc': function (o) { return signInner('circle', CUTS.bang, o); },
    'sign-you-person': function (o) { return signInner('circle', CUTS.person, o); },
    'sign-you-nested': function (o) { return signInner('circle', CUTS.triangle, o); },
    'sign-blocked-square': function (o) { return signInner('square', CUTS.stop, o); },
    'sign-blocked-circle': function (o) { return signInner('circle', CUTS.stop, o); },
    'shape-circle': function (o) { return signInner('circle', '', o); }
  };

  // the flat mark on its 32 grid, as three bands (the working indicator animates these)
  var MARK = '<path class="l3" d="M1 23.5L6 21L16 26L26 21L31 23.5L16 31Z"/><path class="l2" d="M1 16L6 13.5L16 18.5L26 13.5L31 16L16 23.5Z"/><path class="l1" d="M1 8.5L16 1L31 8.5L16 16Z"/>';

  function svg(name, opts) {
    opts = opts || {};
    var cls = 'ic ic-' + name + (opts.cls ? ' ' + opts.cls : '');
    var a = ' class="' + cls + '"' + (opts.size ? ' width="' + opts.size + '" height="' + opts.size + '"' : '') +
      (opts.label ? ' role="img" aria-label="' + opts.label + '"' : ' aria-hidden="true"');
    if (name === 'mark' || name === 'working') {
      return '<svg' + a.replace('class="', 'class="sf-mark ' + (name === 'working' ? 'sf-working ' : '')) + ' viewBox="0 0 32 32">' + MARK + '</svg>';
    }
    if (SIGNS[name]) return '<svg' + a + ' viewBox="0 0 24 24">' + SIGNS[name](opts) + '</svg>';
    if (!GLYPHS[name]) return '';
    return '<svg' + a + ' viewBox="0 0 24 24" fill="none" stroke="' + (opts.color || 'currentColor') + '" stroke-width="' + (opts.stroke || 2) + '" stroke-linecap="round" stroke-linejoin="round">' + GLYPHS[name] + '</svg>';
  }

  // ---- the status table ----------------------------------------------------------------------
  // level: settled (grey glyph) | motion (plain glyph, may be coloured) | attention (a sign)
  var STATUS = {
    done:      { level: 'settled',   icon: 'check',        tone: 'settled', label: 'Done' },
    locked:    { level: 'settled',   icon: 'lock',         tone: 'settled', label: 'Locked' },
    connected: { level: 'settled',   icon: 'link',         tone: 'settled', label: 'Connected' },
    // cancelled or skipped: the failed cross in settled grey. Nothing to do, and it did not finish
    stopped:   { level: 'settled',   icon: 'x',            tone: 'settled', label: 'Cancelled' },
    working:   { level: 'motion',    icon: 'working',      tone: 'live',    label: 'Working' },
    waiting:   { level: 'motion',    icon: 'hourglass',    tone: 'quiet',   label: 'Waiting' },
    review:    { level: 'motion',    icon: 'clipboard',    tone: 'info',    label: 'In review' },
    returned:  { level: 'motion',    icon: 'return',       tone: 'info',    label: 'Sent back' },
    failed:    { level: 'motion',    icon: 'x',            tone: 'stop',    label: 'Check failed' },
    unlocked:  { level: 'motion',    icon: 'unlock',       tone: 'quiet',   label: 'Unlocked' },
    offline:   { level: 'motion',    icon: 'link-off',     tone: 'warn',    label: 'Offline' },
    warning:   { level: 'motion',    icon: 'asterisk',     tone: 'warn',    label: 'Warning' },
    news:      { level: 'motion',    icon: 'check',        tone: 'news',    label: 'Done, not seen yet' },
    you:       { level: 'attention', icon: 'sign-you',     tone: 'warn',    label: 'Needs you',  shape: 'triangle' },
    blocked:   { level: 'attention', icon: 'sign-blocked', tone: 'stop',    label: 'Blocked',    shape: 'stop' }
  };
  // the first mapping, replaced: shown on the board only, to say what changed
  var MAP_A = {
    you:     { icon: 'sign-you-disc', shape: 'circle' },
    warning: { level: 'attention', icon: 'sign-you', shape: 'triangle' }
  };
  function status(name, map) {
    var s = STATUS[name]; if (!s) return null;
    var o = {}; for (var k in s) o[k] = s[k];
    if (map === 'a' && MAP_A[name]) for (var j in MAP_A[name]) o[j] = MAP_A[name][j];
    return o;
  }

  function esc(t) { return String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;'); }

  /* Markup for one status.
   *   settled / motion: <span class="st st--tone" title aria-label><svg/></span>
   *   attention:        <button class="sig sig--tone sig--shape"><svg/><span class="sig-l">label</span></button>
   * opts: label (overrides the default), count (a number drawn in the sign instead of its mark),
   *       dir ('l' | 'r': which way the label opens), map ('a': the replaced mapping, for the board)
   */
  function statusMarkup(name, opts) {
    opts = opts || {};
    var s = status(name, opts.map); if (!s) return '';
    var label = opts.label || s.label;
    if (s.level !== 'attention') {
      return '<span class="st st--' + s.tone + (opts.cls ? ' ' + opts.cls : '') + '" role="img" aria-label="' + esc(label) + '" title="' + esc(label) + '">' + svg(s.icon) + '</span>';
    }
    var hasCount = opts.count != null && opts.count !== '';
    var inner = hasCount
      ? svg('shape-' + s.shape) + '<b class="sig-n">' + esc(opts.count) + '</b>'
      : svg(s.icon);
    return '<button type="button" class="sig sig--' + s.tone + ' sig--' + s.shape + (hasCount ? ' sig--count' + (String(opts.count).length > 1 ? ' sig--n2' : '') : '') + (opts.dir ? ' sig--' + opts.dir : '') + (opts.cls ? ' ' + opts.cls : '') +
      '" aria-label="' + esc(hasCount && String(label).indexOf(String(opts.count)) !== 0 ? opts.count + ' ' + label : label) + '">' + inner + '<span class="sig-l" aria-hidden="true"><span>' + esc(label) + '</span></span></button>';
  }

  // ---- in the page ---------------------------------------------------------------------------
  function hydrate(scope) {
    if (typeof document === 'undefined') return;
    scope = scope || document;
    var list = scope.querySelectorAll('i[data-ic], i[data-st]'), i, el, html, m;
    for (i = 0; i < list.length; i++) {
      el = list[i];
      m = el.closest('[data-map]');
      if (el.hasAttribute('data-st')) {
        html = statusMarkup(el.getAttribute('data-st'), {
          label: el.getAttribute('data-label'), count: el.getAttribute('data-count'),
          dir: el.getAttribute('data-dir'), cls: el.className, map: m ? m.getAttribute('data-map') : ''
        });
      } else {
        html = svg(el.getAttribute('data-ic'), { cls: el.className, label: el.getAttribute('data-label') });
      }
      if (html) el.outerHTML = html;
    }
    sync(scope);
  }

  /* The slide-out. CSS does the movement, on hover (after 90 ms, so sweeping down a list does not
   * set every row off) and on keyboard focus. This only picks the side: the label opens away from
   * the nearest edge of its panel ([data-panel]), unless the markup fixed it with data-dir.
   * Escape closes the open one until the pointer leaves it.
   */
  function side(el) {
    if (el.classList.contains('sig--l') || el.classList.contains('sig--r')) return;
    var p = (el.closest('[data-panel]') || el.ownerDocument.body).getBoundingClientRect(), r = el.getBoundingClientRect();
    var roomRight = p.right - r.right, roomLeft = r.left - p.left;
    el.classList.toggle('sig--auto-l', roomRight < 200 && roomLeft > roomRight);
  }
  // Sides are settled before anyone points, so the first opening grows from the sign like every other.
  function sides(scope) {
    var list = (scope || document).querySelectorAll('.sig');
    for (var i = 0; i < list.length; i++) side(list[i]);
  }
  function wire(doc) {
    function sig(e) { return e.target && e.target.closest ? e.target.closest('.sig') : null; }
    doc.addEventListener('pointerover', function (e) { var el = sig(e); if (el) side(el); });
    doc.addEventListener('focusin', function (e) { var el = sig(e); if (el) side(el); });
    doc.addEventListener('pointerout', function (e) { var el = sig(e); if (el && !(e.relatedTarget && el.contains(e.relatedTarget))) el.classList.remove('is-shut'); });
    doc.addEventListener('focusout', function (e) { var el = sig(e); if (el) el.classList.remove('is-shut'); });
    doc.addEventListener('keydown', function (e) {
      if (e.key !== 'Escape') return;
      var open = doc.querySelectorAll('.sig:hover, .sig:focus-visible');
      for (var i = 0; i < open.length; i++) open[i].classList.add('is-shut');
    });
  }

  // one clock for every working mark on the page, so a list of them breathes together
  function sync(scope) {
    var list = (scope || document).querySelectorAll('.sf-working'), now = (typeof performance !== 'undefined' ? performance.now() : 0) / 1000;
    for (var i = 0; i < list.length; i++) if (!list[i].style.getPropertyValue('--sf-clock')) list[i].style.setProperty('--sf-clock', (-(now % 7.2)).toFixed(3) + 's');
  }

  function boot() {
    var go = function () {
      hydrate(document); sync(document); wire(document); sides(document);
      window.addEventListener('load', function () { sides(document); });
      window.addEventListener('resize', function () { sides(document); });
    };
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', go); else go();
  }

  return { GLYPHS: GLYPHS, SIGNS: SIGNS, SHAPES: SHAPES, CUTS: CUTS, MARK: MARK, STATUS: STATUS, MAP_A: MAP_A,
    svg: svg, status: status, statusMarkup: statusMarkup, signInner: signInner, hydrate: hydrate, wire: wire, side: side, sides: sides, sync: sync, boot: boot };
});

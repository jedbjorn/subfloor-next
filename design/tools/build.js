// Writes every standalone SVG in ../svg from the same geometry the live mark uses.
// Run: node tools/build.js
const fs = require('fs');
const path = require('path');
const B = require('./brandlib.js');
const { M, C, r } = B;
const OUT = path.join(__dirname, '..', 'svg');
fs.mkdirSync(OUT, { recursive: true });
const write = (name, s) => { fs.writeFileSync(path.join(OUT, name), s.trim() + '\n'); };
const svg = (w, h, inner, { vb, label = 'Subfloor' } = {}) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${vb || `0 0 ${r(w)} ${r(h)}`}" width="${r(w)}" height="${r(h)}" fill="none" role="img" aria-label="${label}">${inner}</svg>`;

// ---- marks ------------------------------------------------------------------------------
// 3D mark: 48 x 52 on the grid, drawn in a 64 x 64 frame (6-unit margin left and right).
const frame = '-32 -32 64 64';
write('mark-3d.svg', M.svg({ viewBox: frame, id: 'd' }));
write('mark-3d-on-light.svg', M.svg({ viewBox: frame, palette: 'light', id: 'l' }));
// display sizes (over about 320 px): the same mark with finer edge lines, so they stay near 2 px
write('mark-3d-display.svg', M.svg({ viewBox: frame, id: 'dd', stroke: 0.22 }));
write('mark-3d-display-on-light.svg', M.svg({ viewBox: frame, palette: 'light', id: 'ld', stroke: 0.3 }));
write('mark-flat.svg', B.flatMarkSvg(C.flatDark));
write('mark-flat-on-light.svg', B.flatMarkSvg(C.flatLight));
write('mark-one-colour.svg', B.flatMarkSvg(C.inkLight));
write('mark-one-colour-blue.svg', B.flatMarkSvg(C.blue));
write('mark-reversed.svg', B.flatMarkSvg('#ffffff'));

// ---- favicons ---------------------------------------------------------------------------
const geo16 = { a: 7, p: 3.5, g: 1, cx: 8, y0: 4.5 };
write('favicon-16.svg', B.flatMarkSvg(C.flatBoth, { geo: geo16, viewBox: '0 0 16 16', size: 16 }));
write('favicon-32.svg', B.flatMarkSvg(C.flatBoth, { size: 32 }));

// ---- app icons --------------------------------------------------------------------------
function appIcon({ maskable }) {
  const S = 512, s = maskable ? 5.4 : 6.8, cx = 256, cy = maskable ? 256 : 250;
  const datum = cy + 14 * s;           // mid-height of the lowest slab's edge at its side corners
  const rx = maskable ? 0 : 116;
  const id = maskable ? 'am' : 'ai';
  const lineW = maskable ? 4 : 5;
  return svg(S, S,
    `<defs><clipPath id="${id}c"><rect width="${S}" height="${S}" rx="${rx}"/></clipPath>` +
    `<linearGradient id="${id}h" x1="0" y1="0" x2="${S}" y2="0" gradientUnits="userSpaceOnUse">` +
    `<stop offset="0" stop-color="${C.sunset}" stop-opacity="0.25"/><stop offset="0.2" stop-color="${C.sunset}"/><stop offset="0.8" stop-color="${C.sunset}"/><stop offset="1" stop-color="${C.sunset}" stop-opacity="0.25"/></linearGradient></defs>` +
    `<g clip-path="url(#${id}c)"><rect width="${S}" height="${S}" fill="#17171c"/>` +
    `<rect y="${r(datum)}" width="${S}" height="${r(S - datum)}" fill="#0d0d10"/>` +
    `<rect y="${r(datum - lineW / 2)}" width="${S}" height="${lineW}" fill="url(#${id}h)"/>` +
    B.mark3dAt(cx, cy, s, { id, dense: 0.5, stroke: 0.5 }) + `</g>`);
}
write('app-icon.svg', appIcon({ maskable: false }));
write('app-icon-maskable.svg', appIcon({ maskable: true }));

// ---- wordmark ---------------------------------------------------------------------------
// Units: cap height = 20. TOP is the f's rise above the cap line, DESC the round overshoot.
const CAP = 20, TOP = 1.0, DESC = 0.35;
const WH = TOP + CAP + DESC;                    // height of the wordmark box
function subfloor(fill, x = 0, baseline = TOP + CAP, cap = CAP) {
  return B.wordSubfloor({ capHeight: cap, x, baseline, fill });
}
// Wordmark alone, or with a generation marker. Returns markup positioned so the ink starts at x = 0.
// Round two: NEXT is always there, and it stands as tall as the wordmark's lowercase x (0.75 of the cap height).
// Under 48 px it is cut from a heavier weight (740) and spaced a little closer, so it holds at 20 px.
const XH = B.G.word.xHeight / B.G.word.capHeight;
const dims = {};
function wordGroup({ fill, warm, kind, cap = CAP, marker = XH, bold = false, track }) {
  const k = cap / CAP;
  const w = subfloor(fill, 0, (TOP + CAP) * k, cap);
  let markup = w.markup, right = w.inkR;
  if (kind) {
    let e;
    if (kind === 'next') e = B.wordNextMono({ capHeight: cap * marker, x: 0, baseline: (TOP + CAP) * k, fill: warm, bold, track: track == null ? (bold ? 0.08 : 0.1) : track });
    if (kind === 'two') e = B.wordTwoLight({ capHeight: cap, x: 0, baseline: (TOP + CAP) * k, fill: warm });
    if (kind === 'nextword') e = B.wordNextLight({ capHeight: cap, x: 0, baseline: (TOP + CAP) * k, fill: warm });
    const gap = (kind === 'next' ? 7.0 : 6.6) * k;
    const dx = w.inkR + gap - e.inkL;
    markup += `<g transform="translate(${r(dx)} 0)">${e.markup}</g>`;
    right = e.inkR + dx;
  }
  return { markup: `<g transform="translate(${r(-w.inkL)} 0)">${markup}</g>`, width: right - w.inkL, height: WH * k };
}
const wordSvg = (o, label, name) => { const g = wordGroup(o); if (name) dims[name] = [r(g.width), r(g.height)]; return svg(g.width, g.height, g.markup, { label }); };
write('wordmark.svg', wordSvg({ fill: C.ink }));
write('wordmark-on-light.svg', wordSvg({ fill: C.inkLight }));
write('wordmark-next.svg', wordSvg({ fill: C.ink, warm: C.sunset, kind: 'next' }, 'Subfloor Next', 'wordmarkNext'));
write('wordmark-next-compact.svg', wordSvg({ fill: C.ink, warm: C.sunset, kind: 'next', bold: true }, 'Subfloor Next'));
write('wordmark-next-compact-on-light.svg', wordSvg({ fill: C.inkLight, warm: C.sunsetLight, kind: 'next', bold: true }, 'Subfloor Next'));
write('wordmark-next-on-light.svg', wordSvg({ fill: C.inkLight, warm: C.sunsetLight, kind: 'next' }, 'Subfloor Next'));

// ---- lockups ----------------------------------------------------------------------------
// Horizontal: mark 48 x 52 on its grid, wordmark cap height 20, gap 12 (3 modules).
// The cap height is centred on the middle slab.
function horizontal({ fill, warm, palette, kind }) {
  const g = wordGroup({ fill, warm, kind });
  const gap = 12, mw = 48, mh = 52;
  const inner = B.mark3dAt(24, 26, 1, { palette, id: 'h' + (palette || 'd') + (kind || '') }) +
    `<g transform="translate(${mw + gap} ${26 - CAP / 2 - TOP})">${g.markup}</g>`;
  if (kind === 'next' && palette === 'dark') dims.lockupNextHorizontal = [r(mw + gap + g.width), mh];
  return svg(mw + gap + g.width, mh, inner, { label: kind ? 'Subfloor Next' : 'Subfloor' });
}
// There is no lockup without NEXT: the name is Subfloor NEXT at every size.
write('lockup-next-horizontal.svg', horizontal({ fill: C.ink, warm: C.sunset, palette: 'dark', kind: 'next' }));
write('lockup-next-horizontal-on-light.svg', horizontal({ fill: C.inkLight, warm: C.sunsetLight, palette: 'light', kind: 'next' }));

// Stacked: mark above, wordmark centred below at gap 10; the marker centred under the wordmark.
function stacked({ fill, warm, palette, kind }) {
  const g = wordGroup({ fill });
  const mw = 48, mh = 52, gap = 10;
  const W = Math.max(g.width, mw);
  let H = mh + gap + WH, extra = '';
  if (kind === 'next') {
    const cap = CAP * 0.56;
    const e = B.wordNextMono({ capHeight: cap, x: 0, baseline: 0, fill: warm, track: 0.3 });
    extra = `<g transform="translate(${r((W - (e.inkR - e.inkL)) / 2 - e.inkL)} ${r(mh + gap + WH + 8 + cap)})">${e.markup}</g>`;
    H += 8 + cap;
  }
  const inner = B.mark3dAt(W / 2, 26, 1, { palette, id: 's' + (palette || 'd') + (kind || '') }) +
    `<g transform="translate(${r((W - g.width) / 2)} ${mh + gap})">${g.markup}</g>` + extra;
  return svg(W, H, inner, { label: kind ? 'Subfloor Next' : 'Subfloor' });
}
write('lockup-next-stacked.svg', stacked({ fill: C.ink, warm: C.sunset, palette: 'dark', kind: 'next' }));
write('lockup-next-stacked-on-light.svg', stacked({ fill: C.inkLight, warm: C.sunsetLight, palette: 'light', kind: 'next' }));

// Compact, for app headers and every size under 48 px: flat mark on its 32 grid, wordmark cap height 14, gap 8.
// NEXT is cut from the heavier weight here. Legible from 20 px tall.
function compact({ fill, warm, colors, kind, r1 }) {
  const cap = r1 ? 13 : 14, k = cap / CAP, gap = r1 ? 7 : 8;
  const g = r1 ? wordGroup({ fill, warm, kind, cap, marker: 0.56, track: 0.14 }) : wordGroup({ fill, warm, kind, cap, bold: true });
  const inner = B.flatMarkInner(colors) + `<g transform="translate(${32 + gap} ${r(16 - cap / 2 - TOP * k)})">${g.markup}</g>`;
  if (kind === 'next' && !r1) dims.lockupCompactNext = [r(32 + gap + g.width), 32];
  return svg(32 + gap + g.width, 32, inner, { label: kind ? 'Subfloor Next' : 'Subfloor' });
}
write('lockup-compact-next.svg', compact({ fill: C.ink, warm: C.sunset, colors: C.flatDark, kind: 'next' }));
write('lockup-compact-next-on-light.svg', compact({ fill: C.inkLight, warm: C.sunsetLight, colors: C.flatLight, kind: 'next' }));
write('lockup-compact-next-r1.svg', compact({ fill: C.ink, warm: C.sunset, colors: C.flatDark, kind: 'next', r1: true }));
write('lockup-compact-one-colour.svg', compact({ fill: C.inkLight, warm: C.inkLight, colors: C.inkLight, kind: 'next' }));
write('lockup-compact-reversed.svg', compact({ fill: '#ffffff', warm: '#ffffff', colors: '#ffffff', kind: 'next' }));

// where the cut stems sit, in wordmark units (for the detail on the board)
{
  const w = subfloor('#000');
  const S = w.scale, off = -w.inkL;
  const pos = {};
  w.glyphs.forEach((g) => { if (g.name === 'b.cut' || g.name === 'l.cut') pos[g.name] = { stemL: r(g.pen + 131.8 * S + off), stemR: r(g.pen + 415.7 * S + off), capY: TOP, cutY: r(TOP + (415.7 - 131.8) * S / 2) }; });
  console.log(JSON.stringify(pos));
}
// ---- status icons ------------------------------------------------------------------------
// One file per status, colours baked in for dark surfaces; the pages use the inline versions (assets/icons.js).
// A sign (needs you, blocked) is a solid shape with its mark cut out. Everything else is a 2 px line glyph.
// count-*.svg are the same two signs with no mark: the header count sets its number over them in type.
{
  const I = require(path.join(__dirname, '..', 'assets', 'icons.js'));
  const ICONS = path.join(OUT, 'icons');
  fs.mkdirSync(ICONS, { recursive: true });
  const tone = { settled: '#7c7c8a', quiet: '#9c9ca9', info: '#8ab9ff', warn: '#f5d04e', stop: '#ff8790', news: '#62d19b' };
  const signs = { warn: ['#f5d04e', '#2b2000'], stop: ['#ff7782', '#3a0810'] };
  const wrap = (inner, attrs) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" ${attrs}>${inner}</svg>\n`;
  const made = [];
  const put = (name, s) => { fs.writeFileSync(path.join(ICONS, name + '.svg'), s); made.push(name + '.svg'); };
  Object.keys(I.STATUS).forEach((name) => {
    const st = I.STATUS[name];
    if (st.icon === 'working') return;
    if (st.level === 'attention') {
      const c = signs[st.tone];
      put(name, wrap(I.SIGNS[st.icon]({ fill: c[0], on: c[1], rim: '' }), 'fill="none" role="img" aria-label="' + st.label + '"'));
      put('count-' + name, wrap(I.SIGNS['shape-' + st.shape]({ fill: c[0], rim: '' }), 'fill="none" role="img" aria-label="' + st.label + ', count"'));
    } else {
      put(name, wrap(I.GLYPHS[st.icon], 'fill="none" stroke="' + tone[st.tone] + '" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label="' + st.label + '"'));
    }
  });
  put('working', `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32" role="img" aria-label="Working">${B.flatMarkInner(C.flatDark)}</svg>\n`);
  // nothing stale: a file here that no status asks for is removed
  fs.readdirSync(ICONS).forEach((f) => { if (made.indexOf(f) < 0) fs.unlinkSync(path.join(ICONS, f)); });
  console.log(made.length + ' icons');
}
fs.writeFileSync(path.join(__dirname, '..', 'assets', 'dims.js'), '/* written by tools/build.js: sizes of the lockups, in their own units */\nwindow.SF_DIMS = ' + JSON.stringify(dims) + ';\n');
console.log(JSON.stringify(dims));
console.log(fs.readdirSync(OUT).length + ' files');

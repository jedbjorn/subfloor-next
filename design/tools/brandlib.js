// Shared geometry for the static exports: flat mark, wordmark, lockups, icons.
const path = require('path');
const fs = require('fs');
const M = require(path.join(__dirname, '..', 'assets', 'mark3d.js'));
const G = JSON.parse(fs.readFileSync(path.join(__dirname, 'glyphs.json'), 'utf8'));

const r = (v) => Math.round(v * 1000) / 1000;
const r6 = (v) => Math.round(v * 1e6) / 1e6;

// ---- colours ------------------------------------------------------------------------
const C = {
  ink: '#ebebf0', inkLight: '#191d2b', dim: '#9c9ca9',
  bg: '#131316', well: '#0e0e11', panel: '#1a1a1f',
  blueHi: '#a9cdff', blue: '#6ea8fe', blueLo: '#3470dc',
  sunset: '#f47b37', sunsetLight: '#d2551a',
  flatDark: ['#a9cdff', '#6ea8fe', '#f47b37'],
  flatLight: ['#6ea2f6', '#2f6fde', '#e56420'],
  flatBoth: ['#8dbaff', '#4f8cf0', '#f47b37']
};

// ---- flat mark ----------------------------------------------------------------------
// a: half-width, half-height a/2 (2:1), p: pitch, g: air gap. Layer k is the rhombus at
// pitch k minus everything above the previous rhombus's lower edge plus the gap.
function flatPaths({ a = 15, p = 7.5, g = 2.5, cx = 16, y0 = 8.5 } = {}) {
  const h = a / 2, out = [];
  out.push(`M${r(cx - a)} ${r(y0)}L${r(cx)} ${r(y0 - h)}L${r(cx + a)} ${r(y0)}L${r(cx)} ${r(y0 + h)}Z`);
  for (let k = 1; k < 3; k++) {
    const yk = y0 + k * p, yp = y0 + (k - 1) * p, s = p - g;
    out.push(`M${r(cx - a)} ${r(yk)}L${r(cx - a + s)} ${r(yk - s / 2)}L${r(cx)} ${r(yp + h + g)}L${r(cx + a - s)} ${r(yk - s / 2)}L${r(cx + a)} ${r(yk)}L${r(cx)} ${r(yk + h)}Z`);
  }
  return out;
}
function flatMarkInner(colors, geo) {
  return flatPaths(geo).map((d, i) => `<path d="${d}" fill="${Array.isArray(colors) ? colors[i] : colors}"/>`).join('');
}
function flatMarkSvg(colors, { size, geo, viewBox = '0 0 32 32' } = {}) {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}"${size ? ` width="${size}" height="${size}"` : ''} fill="none" role="img" aria-label="Subfloor">${flatMarkInner(colors, geo)}</svg>\n`;
}

// ---- wordmark -----------------------------------------------------------------------
// Drawn from Inter 660: stems of b and l cut at the mark's 2:1 slope, spacing set by hand.
// Pair adjustments in thousandths of the cap height's em (font units / 2048 * 1000).
const WORD = [
  ['S', 0], ['u', -18], ['b.cut', -14], ['f', -28], ['l.cut', 0], ['o', -14], ['o', -26], ['r', -18]
];
function word(seq, set, { capHeight, x = 0, baseline = 0, fill, track = 0 }) {
  const font = G[set];
  const cap = font.capHeight || 1490;
  const s = capHeight / cap;
  let pen = 0, inkL = null, inkR = 0;
  const parts = [], stems = [];
  seq.forEach(([name, kern], i) => {
    const g = font.glyphs[name];
    pen += (kern || 0) / 1000 * font.upm + (i ? track * font.upm : 0);
    parts.push(`<path transform="translate(${r(x + pen * s)} ${r(baseline)}) scale(${r6(s)} ${r6(-s)})" d="${g.d}"/>`);
    stems.push({ name, x0: x + (pen + g.box[0]) * s, x1: x + (pen + g.box[2]) * s, pen: x + pen * s });
    if (inkL === null) inkL = x + (pen + g.box[0]) * s;
    inkR = x + (pen + g.box[2]) * s;
    pen += g.adv;
  });
  // inkL / inkR: left and right edge of the drawn shapes; width: the advance
  return { markup: `<g fill="${fill}">${parts.join('')}</g>`, width: pen * s, inkL, inkR, scale: s, glyphs: stems };
}
const wordSubfloor = (o) => word(WORD, 'word', o);
const wordNextMono = (o) => word([['N', 0], ['E', 0], ['X', 0], ['T', 0]], o.bold ? 'monoBold' : 'mono', Object.assign({ track: 0.14 }, o));
const wordTwoMono = (o) => word([['2', 0]], 'mono', o);
const wordNextLight = (o) => {
  const f = G.light; f.capHeight = 1490;
  return word([['N', 0], ['e', -10], ['x', -14], ['t', -10]], 'light', o);
};
const wordTwoLight = (o) => { G.light.capHeight = 1490; return word([['2', 0]], 'light', o); };

// ---- 3D mark inner markup at a position ------------------------------------------------
function mark3dAt(x, y, scale, opts = {}) {
  return `<g transform="translate(${r(x)} ${r(y)}) scale(${r(scale)})">${M.markup(Object.assign({ id: 'm' + Math.round(x) + '_' + Math.round(y) + '_' + Math.round(scale * 100) }, opts))}</g>`;
}

module.exports = { M, G, C, r, flatPaths, flatMarkInner, flatMarkSvg, word, wordSubfloor, wordNextMono, wordTwoMono, wordNextLight, wordTwoLight, mark3dAt, WORD };

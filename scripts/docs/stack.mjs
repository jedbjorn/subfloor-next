// The workspace mark, drawn as three glass plates on the same isometric grid.
// Generate one vector scene at build time. Its paths are also used in the README art.
const face = (width, height, radius = 14) => {
  const x = width - radius
  const y = height - radius / 2
  return `M${-x} ${-radius / 2} L${-radius} ${-y}
    Q0 ${-height} ${radius} ${-y} L${x} ${-radius / 2}
    Q${width} 0 ${x} ${radius / 2} L${radius} ${y}
    Q0 ${height} ${-radius} ${y} L${-x} ${radius / 2}
    Q${-width} 0 ${-x} ${-radius / 2}Z`
}
function sides(w, h, depth, r = 14) {
  const x = w - r, y = h - r / 2
  return `M${-w+r/2} 0 Q${-w+r/2} ${r/4} ${-x} ${r/2}
    L${-r} ${y} Q0 ${h} ${r} ${y} L${x} ${r/2}
    Q${w-r/2} ${r/4} ${w-r/2} 0 v${depth}
    q0 ${r/4} ${-r/2} ${r/2} L${r} ${depth+y}
    Q0 ${depth+h} ${-r} ${depth+y} L${-x} ${depth+r/2}
    q${-r/2} ${-r/4} ${-r/2} ${-r/2}Z`
}
const traces = [
  'M-585 -58l150 75 82 -41 225 112',
  'M-490 153l68 -34h95l177 -88',
  'M-500 206l204 -102 72 36 165 -82',
  'M-352 248l90 -45v-26l161 -80',
  'M-230 267l136 -68v-40l68 -34',
  'M-14 297l-69 -35 152 -76v-85',
  'M525 199L334 103l-56 28 -156 -78',
  'M403 232L222 142v-38l-64 -32',
  'M491 96L404 52l-60 30 -126 -63',
  'M387 -44l-74 37 -59 -30 -112 56',
  'M478 -149L283 -51l-110 -55 -78 39',
  'M-397 -178l122 61v36l127 64',
]
function floor() {
  const beacons = [[-353,-24],[-327,119],[-224,140],[-262,203],[69,186],[222,142],[344,82],[313,-7],[283,-51],[-275,-117],[277,131],[-94,199]]
  return `<g transform="translate(0 90)">
    <g mask="url(#sf-fade)">
      <rect x="-610" y="-480" width="1220" height="940" fill="url(#sf-grid)"/>
      <rect x="-610" y="-480" width="1220" height="940" fill="url(#sf-points)"/>
      <g fill="none" stroke="#528bff" stroke-width="1" stroke-opacity=".48">${traces.map(d => `<path d="${d}"/>`).join('')}</g>
      <g fill="none" stroke="#90d5ff" stroke-width="1.6" stroke-dasharray="2 4 22 610">
        ${traces.map((d,i) => `<path class="pulses" d="${d}" stroke-dashoffset="${i * 178 % 638}"/>`).join('')}
      </g>
    </g>
    <path d="${face(263,131,8)}" fill="#060b17" fill-opacity=".72" stroke="#72bdff" stroke-opacity=".55" transform="translate(0 30)"/>
    ${beacons.map(([x,y],i) => `<g transform="translate(${x} ${y})"><ellipse rx="15" ry="13" fill="url(#sf-spark)"/><circle r="${i%3 ? 2 : 3}" fill="#bdeaff"/></g>`).join('')}
    <ellipse rx="328" ry="197" cy="33" fill="url(#sf-glow)"/>
    <path d="${face(253,126)}" transform="translate(0 30)" stroke="#398afa" fill="#09285a" stroke-dasharray="3 5"/>
    <path d="${face(242,121)}" transform="translate(0 30)" fill="#040816" stroke="#4aa5ff" stroke-width="2"/>
    </g>`
}

function layer(index) {
  const top = index === 0
  const depth = 25
  const y = -119 + index * 101
  const lid = face(229,114.5)
  return `<g transform="translate(0 ${y})">
    <g class="slab slab-${index}">
      <ellipse rx="279" ry="144" cy="38" fill="url(#sf-glow)" opacity=".72"/>
      <path d="${lid}" stroke="#00aeff" stroke-width="7" fill="#1429d4" transform="translate(0 26)" filter="url(#sf-bloom)"/>
      <path d="${sides(229,114.5,depth)}" fill="url(#sf-side)" stroke="#87caff" stroke-width="1"/>
      <path d="${sides(229,114.5,12)}" fill="url(#sf-streak)" transform="translate(0 6)"/>
      <path d="${lid}" fill="none" stroke="#84e8ff" stroke-width="1.1" transform="translate(0 21)"/>
      <path d="${lid}" fill="none" stroke="#ceefff" stroke-opacity=".55" transform="translate(0 4)"/>
      <path d="${lid}" fill="url(#${top ? 'sf-glass' : 'sf-mid'})" stroke="url(#sf-rim)" stroke-width="2.5"/>
      <path d="${face(218,109)}" stroke="#d6f9ff" stroke-opacity=".46" stroke-width=".8" fill="url(#sf-lines)"/>
      <path d="${face(202,101)}" fill="none" stroke="#effcff" stroke-opacity=".38" stroke-width=".85" stroke-dasharray="1 3"/>
      ${top ? `<path d="${lid}" fill="url(#sf-sheen)"/>
      <g fill="none" stroke-linecap="round" stroke-linejoin="round">
        <path d="M-22 -36L-13 1L-78 1M9 22L67 -7" stroke="#1257f4" stroke-width="18" filter="url(#sf-bloom)"/>
        <path d="M-22 -36L-13 1L-78 1M9 22L67 -7" stroke="#fff" stroke-width="12"/>
      </g>` : `<path d="${face(170,85)}" fill="url(#sf-mid)" stroke="#77bdff" stroke-width="1.6"/>
      <path d="${face(158,79)}" fill="#0b37ca" stroke="#1b7eff" stroke-width="7" filter="url(#sf-bloom)"/>`}
      <g fill="#eafbff" transform="matrix(1 .5 0 1 -184 36)">${[0,8,16].map(x => `<rect x="${x}" y="0" width="3.2" height="4" rx="1"/>`).join('')}</g>
      <path d="M136 58l57 -28m-51 29l44 -22" stroke="#79caff" stroke-width="1.4" stroke-linecap="round"/>
      <ellipse cx="0" cy="118" rx="9" ry="36" fill="url(#sf-spark)" opacity=".65"/>
      <path d="M0 111v22" stroke="#e2faff" stroke-opacity=".74"/>
      <path d="M-190 19l90 45M27 101L152 38" stroke="#fff" stroke-width="1.4" stroke-linecap="round" opacity=".8"/>
    </g>
  </g>`
}

export function stackArt() {
  return `<svg class="stack" viewBox="-417 -327 834 665" aria-hidden="true" focusable="false" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <radialGradient id="sf-vignette"><stop offset=".25" stop-color="white"/><stop offset="1" stop-color="white" stop-opacity="0"/></radialGradient>
    <mask id="sf-fade"><ellipse cy="-58" rx="579" ry="420" fill="url(#sf-vignette)"/></mask>
    <pattern id="sf-grid" x="0" y="0" width="60" height="30" patternUnits="userSpaceOnUse">
      <path d="M0 0L60 30M60 0L0 30" stroke="#4481e2" stroke-opacity=".27" stroke-width=".8"/>
    </pattern>
    <pattern id="sf-points" x="0" y="0" width="120" height="60" patternUnits="userSpaceOnUse">
      <path d="M55 30h10m-5 -3v6" stroke="#86c5ff" stroke-width=".9" opacity=".65"/>
    </pattern>
    <pattern id="sf-lines" x="0" y="0" width="30" height="15" patternUnits="userSpaceOnUse">
      <path d="M0 0L30 15M30 0L0 15" stroke="#dcf7ff" stroke-opacity=".34" stroke-width=".55"/>
    </pattern>
    <linearGradient id="sf-glass" x1=".2" y1="0" x2=".8" y2="1">
      <stop stop-color="#93d5ff"/><stop offset=".25" stop-color="#459cff"/><stop offset=".6" stop-color="#1b5ffd"/><stop offset="1" stop-color="#3e9afa"/>
    </linearGradient>
    <linearGradient id="sf-mid" x2=".28" y2="1"><stop stop-color="#0e33c2"/><stop offset=".64" stop-color="#102664"/><stop offset="1" stop-color="#2062dd"/></linearGradient>
    <linearGradient id="sf-sheen" x1=".2" x2=".85" y1=".9" y2=".1">
      <stop stop-color="#66d3ff" stop-opacity=".12"/><stop offset=".44" stop-color="#fff" stop-opacity=".19"/><stop offset=".445" stop-color="#fff" stop-opacity=".01"/><stop offset=".53" stop-color="#fff" stop-opacity="0"/><stop offset=".9" stop-color="#65efff" stop-opacity=".25"/>
    </linearGradient>
    <linearGradient id="sf-side">
      <stop stop-color="#b5ecff"/><stop offset=".025" stop-color="#247dff"/><stop offset=".17" stop-color="#1830a5"/><stop offset=".32" stop-color="#195bfa"/><stop offset=".46" stop-color="#318dff"/><stop offset=".495" stop-color="#81d3ff"/><stop offset=".501" stop-color="#388af9"/><stop offset=".59" stop-color="#0a51e4"/><stop offset=".8" stop-color="#0a1e73"/><stop offset=".97" stop-color="#2356ed"/><stop offset="1" stop-color="#96dcff"/>
    </linearGradient>
    <linearGradient id="sf-streak">
      <stop stop-color="#84dbff" stop-opacity=".6"/><stop offset=".25" stop-color="#173edb" stop-opacity=".18"/><stop offset=".49" stop-color="#95edff" stop-opacity=".6"/><stop offset=".54" stop-color="#2abfff" stop-opacity=".5"/><stop offset=".94" stop-color="#191fe9" stop-opacity=".1"/><stop offset="1" stop-color="#adfbff" stop-opacity=".76"/>
    </linearGradient>
    <linearGradient id="sf-rim"><stop stop-color="#f8fdff"/><stop offset=".34" stop-color="#81e9ff"/><stop offset=".5" stop-color="#fff"/><stop offset=".78" stop-color="#69bcff"/><stop offset="1" stop-color="#d5fbff"/></linearGradient>
    <radialGradient id="sf-spark"><stop stop-color="#83e9ff"/><stop offset=".22" stop-color="#439fff" stop-opacity=".65"/><stop offset="1" stop-color="#1054ff" stop-opacity="0"/></radialGradient>
    <radialGradient id="sf-glow"><stop stop-color="#1aa2ff"/><stop offset=".54" stop-color="#1257fa" stop-opacity=".52"/><stop offset="1" stop-color="#0a43ff" stop-opacity="0"/></radialGradient>
    <filter id="sf-bloom" x="-35%" y="-35%" width="170%" height="170%"><feGaussianBlur stdDeviation="9"/></filter>
  </defs>
  ${floor()}
  <g fill="none" stroke="#398bff" stroke-width="1.1" stroke-dasharray="3 5" opacity=".8">
    <path d="M-262 120v-272L0 -283l262 131v272M0 -283v76M-262 -152L0 -21l262 -131"/>
  </g>
  <g stroke="#81caff" stroke-width="1.1" fill="#459af7">
    ${[[-262,120],[-262,-152],[0,-283],[262,-152],[262,120]].map(([x,y]) => `<g transform="translate(${x} ${y})"><path d="M-7 0H7M0 -7V7"/><circle r="2.6"/></g>`).join('')}
  </g>
  ${[2,1,0].map(layer).join('')}
  </svg>`
}
